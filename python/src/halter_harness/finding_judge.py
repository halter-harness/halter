"""Have Claude judge what the inspectors found, with the output of the hidden tests in hand.

The judge reads one try at a time: the task, the work, the hidden tests that failed and every
finding of every arm. It isn't told which arm a finding is from, nor whether Halter dropped it. It
also says of each failed try whether its fault could be found at all from the task's words.
"""

import hashlib
import json
import os
import threading
from collections import defaultdict
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

import anthropic
from pydantic import BaseModel, Field, ValidationError

from halter_harness.failed_tries import failing_tests
from halter_harness.finding_mark import without_mark
from halter_harness.inspected_tries import CHANGES_FILE, RECORD_FILE, ChosenTry
from halter_harness.inspections import Inspection

# The key's variable. The Anthropic library reads it by itself.
KEY_VARIABLE = "ANTHROPIC_API_KEY"
# As much of the work as the inspector is shown at most.
_MOST_CHANGED = 160_000
_MOST_TESTS = 40
# The reasoning counts too. One answer about six findings took about 30,000, and a question holds
# the findings of every arm.
_MOST_REPLY_TOKENS = 64_000
# Long enough for the longest reply. The library refuses to wait for one that long without a time.
_REPLY_TIME = anthropic.Timeout(2_400.0, connect=5.0)
# The cost cap is looked at before a question is asked, so what is asked at once can go over it.
_AT_ONCE = 4
# What the host says when no question will do better.
_REFUSED_BY_HOST = (
    anthropic.AuthenticationError,
    anthropic.NotFoundError,
    anthropic.PermissionDeniedError,
)
_INSTRUCTIONS = Path(__file__).with_name("finding_judge.md")


class JudgeStopped(Exception):
    """The judge can't go on, for the reason given. What it judged so far is kept."""


class JudgedFinding(BaseModel):
    """What the judge says of one finding."""

    number: int
    is_true: bool = Field(description="The work really breaks the words or the test it names.")
    is_the_failure: bool = Field(description="It is a cause of a hidden test's failure.")
    why: str


class Judged(BaseModel):
    """What the judge says of one try."""

    findings: list[JudgedFinding]
    could_be_found: bool = Field(
        description="The task's words or the project's own tests decide at least one failure."
    )
    why: str


@dataclass(frozen=True)
class Reply:
    """The judge's reply to one question, None when it gave none that can be used, and its cost.
    `error` names what went wrong when the host gave no reply at all or one that didn't end by
    itself."""

    judged: Judged | None
    cost_usd: float
    error: str | None = None


@dataclass(frozen=True)
class Asked:
    """One finding as it was put to the judge: which arm's, and whether it counted."""

    arm: str
    counted: bool
    finding: dict[str, Any]


@dataclass(frozen=True)
class Judging:
    """What came of judging: the one usable answer to each try's question, the tries that have none,
    what the answers cost so far, and why the judge stopped early, if it did."""

    answers: list[dict[str, Any]]
    not_judged: list[str]
    cost_usd: float
    stopped: str | None


Judge = Callable[[str], Reply]


def claude(
    model: str,
    input_usd: float,
    output_usd: float,
    told: Path = _INSTRUCTIONS,
    answer: type[Judged] = Judged,
) -> Judge:
    """A judge on the Claude model `model`, at these prices for a million tokens. It gets the
    instructions in the file `told` and replies in the form of `answer`. Raises JudgeStopped when
    there is no key, and when the host refuses the key or knows no such model."""
    if not os.environ.get(KEY_VARIABLE):
        raise JudgeStopped(f"{KEY_VARIABLE} is not set")
    client = anthropic.Anthropic(max_retries=5)
    instructions = told.read_text()

    def ask(question: str) -> Reply:
        # With no other model to fall back on, every verdict is one model's. A refused question
        # counts as not judged.
        try:
            reply = client.messages.create(
                model=model,
                max_tokens=_MOST_REPLY_TOKENS,
                timeout=_REPLY_TIME,
                system=instructions,
                output_config={
                    "effort": "high",
                    "format": {
                        "type": "json_schema",
                        "schema": anthropic.transform_schema(answer),
                    },
                },
                messages=[{"role": "user", "content": question}],
            )
        except _REFUSED_BY_HOST as error:
            raise JudgeStopped(f"the judge's host: {type(error).__name__}") from error
        except anthropic.APIError as error:
            # The library has asked again a few times by now. The next try may do better, also when
            # this question was too long.
            return Reply(None, 0.0, type(error).__name__)
        usage = reply.usage
        cost = (usage.input_tokens * input_usd + usage.output_tokens * output_usd) / 1e6
        if reply.stop_reason != "end_turn":
            return Reply(None, cost, reply.stop_reason)
        said = "".join(block.text for block in reply.content if block.type == "text")
        try:
            return Reply(answer.model_validate_json(said), cost)
        except ValidationError:
            return Reply(None, cost)

    return ask


def findings_by_try(inspections: Sequence[Inspection]) -> list[tuple[Inspection, list[Asked]]]:
    """Each try that has to be judged, by one of its inspections, with the findings of all of them.

    These are the failed tries, and the passed ones that an arm found something in. An inspection
    that was cut off, and one whose graded work is not the try's, are left out.
    """
    of_try: defaultdict[ChosenTry, list[Inspection]] = defaultdict(list)
    for one in inspections:
        if one.is_rebuilt and one.findings is not None:
            of_try[one.tried].append(one)
    asked = []
    for tried, ones in of_try.items():
        findings = [
            Asked(one.arm, counted, finding)
            for one in ones
            for counted, found in ((True, one.findings), (False, one.dropped))
            for finding in found or []
        ]
        # In the order of their own words, which says nothing of the arm or of what was dropped.
        findings.sort(key=lambda one: hashlib.sha256(_shown(one.finding).encode()).digest())
        if findings or not tried.passed:
            asked.append((ones[0], findings))
    return asked


def question(inspection: Inspection, findings: Sequence[Asked], tries: Path) -> str:
    """Everything the judge is told of one try."""
    folder = inspection.tried.folder(tries)
    changes = (folder / CHANGES_FILE).read_text(errors="replace")
    if len(changes) > _MOST_CHANGED:
        half = _MOST_CHANGED // 2
        cut = len(changes) - 2 * half
        changes = f"{changes[:half]}\n[{cut} characters left out]\n{changes[-half:]}"
    listed = "\n\n".join(f"{n}. {_shown(one.finding)}" for n, one in enumerate(findings, start=1))
    parts = [
        *_told(folder / RECORD_FILE),
        ("work", changes),
        ("hidden_tests", _hidden_tests(inspection)),
        ("findings", listed or "None."),
    ]
    return "\n\n".join(f"<{name}>\n{text}\n</{name}>" for name, text in parts)


def _told(record: Path) -> list[tuple[str, str]]:
    """What the agent of a record was told: the user's words, and the project's own instructions if
    it has any. An inspector may hold the work to both."""
    with record.open() as lines:
        read = (json.loads(line) for line in lines)
        instructions = next(read).get("project_instructions")
        task = next(line["text"] for line in read if line["type"] == "prompt_started")
    if instructions is None:
        return [("task", task)]
    return [("task", task), ("project_instructions", instructions["text"])]


def _hidden_tests(inspection: Inspection) -> str:
    if inspection.tried.passed:
        return "They all passed."
    failed = failing_tests(inspection.trial_folder)
    if isinstance(failed, str):
        return f"The work failed, and {failed}."
    if not failed:
        return "The work failed, and its report names no test that did."
    shown = [f"{name}\n{said}" for name, said in failed[:_MOST_TESTS]]
    left = len(failed) - len(shown)
    return "\n\n".join(["These failed:", *shown, *([f"{left} more failed."] if left else [])])


def _shown(finding: dict[str, Any]) -> str:
    """One finding, without a word on whether it counted. How sure the inspector was is left out
    too: only some instructions ask for it, so it would tell the arms apart."""
    broken = (
        f"Words it breaks: {finding['words']}"
        if "words" in finding
        else f"Test it breaks: {finding['test_file']}"
    )
    return (
        f"{without_mark(finding['problem'])}\n{broken}\nCommand: {finding['command']}\n"
        f"It printed: {finding['printed']}"
    )


def judge_all(
    inspections: Sequence[Inspection], tries: Path, judge: Judge, answers: Path, cap_usd: float
) -> Judging:
    """Judge every try that needs it, and add each answer to the file `answers`.

    A try with an answer to the same question is not asked again. No more is asked once the file's
    answers cost `cap_usd`, or when the judge can't be asked.
    """
    kept = read_answers(answers)
    _cut_torn_line(answers)
    known = {
        (answer["task"], answer["number"], answer["question_sha256"])
        for answer in kept
        if answer["judged"] is not None
    }
    lock = threading.Lock()
    spent = sum(answer["cost_usd"] for answer in kept)

    questions = [
        (one, findings, question(one, findings, tries))
        for one, findings in findings_by_try(inspections)
    ]
    wanted = {(one.tried.task, one.tried.number): _sha256(text) for one, _, text in questions}

    def ask(inspection: Inspection, findings: list[Asked], text: str) -> None:
        nonlocal spent
        task, number = inspection.tried.task, inspection.tried.number
        if (task, number, _sha256(text)) in known:
            return
        with lock:
            if spent >= cap_usd:
                raise JudgeStopped(f"the judge has cost ${spent:.2f}, its cap is ${cap_usd:.2f}")
        reply = judge(text)
        judged = reply.judged
        numbers = [] if judged is None else sorted(one.number for one in judged.findings)
        if judged is not None and numbers != list(range(1, len(findings) + 1)):
            judged = None
        answer = {
            "task": task,
            "number": number,
            "question_sha256": _sha256(text),
            "asked": [asdict(finding) for finding in findings],
            "judged": None if judged is None else judged.model_dump(),
            "cost_usd": reply.cost_usd,
            "error": reply.error,
        }
        with lock:
            spent += reply.cost_usd
            with answers.open("a") as file:
                file.write(json.dumps(answer) + "\n")

    stopped = None
    with ThreadPoolExecutor(_AT_ONCE) as pool:
        asked = [pool.submit(ask, *each) for each in questions]
        try:
            for each in asked:
                each.result()
        except JudgeStopped as error:
            stopped = str(error)
            for each in asked:
                each.cancel()
    usable = {
        (answer["task"], answer["number"]): answer
        for answer in read_answers(answers)
        if answer["judged"] is not None
        and wanted.get((answer["task"], answer["number"])) == answer["question_sha256"]
    }
    return Judging(
        answers=list(usable.values()),
        not_judged=[f"{task} {number}" for task, number in wanted if (task, number) not in usable],
        cost_usd=spent,
        stopped=stopped,
    )


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def read_answers(path: Path) -> list[dict[str, Any]]:
    """The answers in a file, none when there is no file. A last line that was cut short as it was
    written is passed over."""
    if not path.exists():
        return []
    lines = path.read_text().split("\n")[:-1]
    return [json.loads(line) for line in lines]


def _cut_torn_line(path: Path) -> None:
    """Cut a last line without its end off the file, so that the next answer starts a line."""
    if path.exists():
        text = path.read_bytes()
        os.truncate(path, text.rfind(b"\n") + 1)
