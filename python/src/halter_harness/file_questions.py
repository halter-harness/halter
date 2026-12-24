"""Ask Halter questions about pictures and documents, and count the right answers of two builds.

Each question is a session of its own, in a new folder that holds nothing but the file it is about.
The questions with their answers are hidden from its commands.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import tomllib
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from halter_harness.atif_trace import RecordNotTraceable, read_record

# The builds, by the names of their answer files.
BUILDS = ("with-view", "before-view")
# The most one question may cost and take, so that one lost session can't use up the money.
_QUESTION_USD = 0.25
_QUESTION_SECONDS = 300
# How many sessions run at once.
_AT_ONCE = 6
# How many answers have to be right with the tool, and how many may be without it.
_LEAST_WITH_VIEW = 25
_MOST_BEFORE_VIEW = 10
# The ends of a session that say nothing of the build, None when it was killed. The question is
# asked again after them.
LOST = (None, "cancelled", "cost_unknown", "model_error")
# The failures of a model call that the request or the reply caused. They come again each time, so
# they count, and the answer is wrong.
_OF_THE_BUILD = ("bad_request", "context_too_long", "bad_reply")
_HOW_TO_ANSWER = "End with one line that holds the answer alone, as the file has it."


class NotAsked(Exception):
    """The questions can't be asked or counted, for the reason given."""


@dataclass(frozen=True)
class Question:
    """One question about one file, with the answer that stands in it."""

    id: str
    kind: str
    file: str
    question: str
    answer: str
    sha256: str


@dataclass(frozen=True)
class Answered:
    """What came of one session with one question. `reply` is None when it ended with no reply,
    `end` is why it ended, and `commit` says so when the build had changes that no commit holds."""

    id: str
    kind: str
    commit: str
    reply: str | None
    is_right: bool
    end: str | None
    cost_usd: float


def read_questions(path: Path) -> list[Question]:
    """The questions in `path`, whose files lie in `files` beside it.

    Raises NotAsked when a line is no question, an id comes twice or a file is not the one the
    question was written for.
    """
    try:
        questions = [Question(**json.loads(line)) for line in path.read_text().splitlines()]
    except (OSError, json.JSONDecodeError, TypeError) as error:
        raise NotAsked(f"{path}: {error}") from error
    if len({question.id for question in questions}) != len(questions):
        raise NotAsked(f"{path}: an id comes twice")
    for question in questions:
        file = path.parent / "files" / question.file
        if not file.is_file() or hashlib.sha256(file.read_bytes()).hexdigest() != question.sha256:
            raise NotAsked(f"{file} is not the file of {question.id}")
    return questions


def is_right(reply: str, answer: str) -> bool:
    """Whether the last line of `reply` that says anything holds `answer`, and not as a part of a
    longer number, time or word. Upper case, the marks between thousands, a unit right after a
    number, zeros after its point, a colon before it and a column after a line don't matter."""
    lines = [line for line in reply.splitlines() if line.strip().strip("`")]
    if not lines:
        return False
    said = re.sub(r"[\u2010\u2011\u2212]", "-", lines[-1].lower())
    marks = r"[,'\s]"
    thousands = rf"(?<![\w.,:-])\d{{1,3}}(?:{marks}\d{{3}})+(?!\d)"
    said = re.sub(thousands, lambda number: re.sub(marks, "", number[0]), said)
    wanted = re.escape(answer.lower())
    if re.fullmatch(r"\d+(\.\d+)?", answer):
        zeros = "" if "." in answer else r"(?:\.0+)?"
        # `11:47` is a time, and `:47:11` or `file.rs:47:11` a line and its column.
        number = rf"(?:(?<=:){wanted}{zeros}|{wanted}{zeros}(?!:\d))"
        return re.search(rf"(?<![\d.,-])(?<!\d:){number}(?!\d|[.,]\d)", said) is not None
    return re.search(rf"(?<![\w.-]){wanted}(?!\w|[.-]\w)", said) is not None


class Asker:
    """Puts questions to one build, `halter`, and keeps each session in a folder of its own.

    A command of a session can't read the questions, also not in the history of their Git
    repository, the answers so far, the other build's sessions or an earlier try at its question.
    The rest of this machine is as hidden from it as in this person's own sessions. So another copy
    of the questions stays readable.
    """

    def __init__(self, halter: Path, build: str, questions: Path, out: Path) -> None:
        self._halter = halter.resolve()
        self._build = build
        self._questions = questions.resolve()
        self._out = out.resolve()
        self._profile = self._questions.parent / "deepseek-flash.toml"
        self._key = tomllib.loads(self._profile.read_text())["model"]["api_key_env"]
        others = [self._out / "sessions" / name for name in BUILDS if name != build]
        self._hidden = [self._questions.parent, *git_folder(self._questions.parent)]
        self._hidden += [self._out / "answers", *others]
        self._hidden_by_this_person = hidden_by_this_person()

    def ask(self, question: Question) -> Answered:
        """Ask in a new folder. Raises NotAsked when Halter can't be started or left no record
        that can be read."""
        earlier = _tries(self._out / "sessions" / self._build, question.id)
        folder = self._out / "sessions" / self._build / f"{question.id}-try-{len(earlier) + 1}"
        workspace, halter_home = folder / "work", folder / "halter"
        workspace.mkdir(parents=True)
        halter_home.mkdir()
        shutil.copy(self._questions.parent / "files" / question.file, workspace)
        hidden = [str(path) for path in (*self._hidden, *earlier)] + self._hidden_by_this_person
        (halter_home / "policy.toml").write_text(f"[files]\nhidden = {json.dumps(hidden)}\n")
        prompt = f"Look at the file {question.file}. {question.question} {_HOW_TO_ANSWER}"
        command = [str(self._halter), "run", prompt, "--profile", str(self._profile)]
        command += ["--sandbox", "os", "--when-asked", "refuse"]
        command += ["--max-cost-usd", str(_QUESTION_USD), "--max-seconds", str(_QUESTION_SECONDS)]
        # With the real home folder Halter knows which files of this person to hide. Their notes and
        # what they approved don't count here, since Halter's own folder is a new one.
        passed = {
            name: os.environ[name] for name in ("PATH", "HOME", self._key) if name in os.environ
        }
        try:
            with (folder / "said.txt").open("w") as said:
                status = subprocess.run(
                    command,
                    cwd=workspace,
                    env={**passed, "HALTER_HOME": str(halter_home)},
                    stdin=subprocess.DEVNULL,
                    stdout=said,
                    stderr=subprocess.STDOUT,
                ).returncode
        except OSError as error:
            raise NotAsked(f"{self._halter} can't be started: {error}") from error
        records = list((halter_home / "sessions").glob("*/record.jsonl"))
        if len(records) != 1:
            raise NotAsked(f"halter ended with {status} and left no record: see {folder}/said.txt")
        try:
            return _answered(question, read_record(records[0]))
        except RecordNotTraceable as error:
            raise NotAsked(str(error)) from error


def git_folder(folder: Path) -> list[Path]:
    """The folder with the history of the Git repository that `folder` is in, if it is in one."""
    command = ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"]
    try:
        asked = subprocess.run(command, cwd=folder, capture_output=True, text=True)
    except OSError as error:
        raise NotAsked(f"git can't be started: {error}") from error
    return [Path(asked.stdout.strip())] if asked.returncode == 0 else []


def hidden_by_this_person() -> list[str]:
    """Halter's own folder of the person who runs this, and what their policy hides in it."""
    home = Path(os.environ.get("HALTER_HOME") or Path.home() / ".halter").resolve()
    policy = home / "policy.toml"
    try:
        hidden = tomllib.loads(policy.read_text()).get("files", {}).get("hidden", [])
    except FileNotFoundError:
        hidden = []
    except (OSError, ValueError) as error:
        raise NotAsked(f"{policy}: {error}") from error
    return [str(home), *hidden]


def how_it_ended(lines: Sequence[dict[str, Any]]) -> str | None:
    """Why the session with these lines ended, one of `LOST` when that says nothing of the build. A
    model call that failed for the request or the reply gives its own kind."""
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    end = ends[-1]["reason"] if ends else None
    # A background job can end at any time, after the prompt too, and the snapshot then can fail.
    beside = {"job_ended", "checkpoint_failed"}
    of_prompts = [line["type"] for line in lines if line["type"] not in beside]
    if end != "completed" and of_prompts[-2:-1] == ["model_call_failed"]:
        # A provider that asks for a longer wait than is left ends the prompt at its time limit.
        return "model_error"
    if end == "model_error" and ends[-1]["failure"]["kind"] in _OF_THE_BUILD:
        return ends[-1]["failure"]["kind"]
    return end


def _answered(question: Question, lines: Sequence[dict[str, Any]]) -> Answered:
    if not lines:
        # It was stopped before the first line of its record was whole.
        return Answered(question.id, question.kind, "", None, False, None, _QUESTION_USD)
    replies = [line for line in lines if line["type"] == "assistant_message"]
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    end = how_it_ended(lines)
    last = replies[-1]["blocks"] if end == "completed" and replies else []
    reply = "\n".join(block["text"] for block in last if block["type"] == "text") or None
    cost = ends[-1]["prompt_totals"]["cost_usd"] if ends else None
    build = lines[0]["halter"]
    return Answered(
        id=question.id,
        kind=question.kind,
        commit=build["commit"] + ("-dirty" if build["dirty"] else ""),
        reply=reply,
        is_right=reply is not None and is_right(reply, question.answer),
        end=end,
        # A session that can't say what it cost counts as one that cost the most it could.
        cost_usd=_QUESTION_USD if cost is None else cost,
    )


def run(halter: Path, build: str, questions: Path, out: Path, cap_usd: float) -> list[str]:
    """Ask `halter` every question that `out` has no answer of `build` to, and keep what came of
    each session, the lost ones too.

    Returns the ids that still have no answer: the session was lost, or the sessions in `out` had
    cost `cap_usd`. The spend passes the cap by the sessions that run at once at most. Raises
    NotAsked when a session could not be held, once those beside it are kept. Ctrl+C keeps those
    that run, too. Raises NotAsked at once when `out` is in a Git repository, whose files a command
    would find.
    """
    if any((folder / ".git").exists() for folder in (out.resolve(), *out.resolve().parents)):
        raise NotAsked(f"{out} is in a Git repository. Give a folder outside of any.")
    done = {answered.id for answered in read_answers(out, build)}
    left = [question for question in read_questions(questions) if question.id not in done]
    asker = Asker(halter, build, questions, out)
    sessions = _sessions_file(out, build)
    for path in (sessions.parent, *(out / "sessions" / name for name in BUILDS)):
        path.mkdir(parents=True, exist_ok=True)
    unanswered = {question.id for question in left}
    failed = []
    writes = threading.Lock()

    def ask(question: Question) -> Answered:
        answered = asker.ask(question)
        # Written here and not in the loop below, which Ctrl+C leaves while sessions still end.
        with writes, sessions.open("a") as kept:
            kept.write(json.dumps(asdict(answered)) + "\n")
        return answered

    with ThreadPoolExecutor(_AT_ONCE) as pool:
        for start in range(0, len(left), _AT_ONCE):
            if failed or spent_usd(out) >= cap_usd:
                break
            asked = [pool.submit(ask, question) for question in left[start:][:_AT_ONCE]]
            for one in as_completed(asked):
                try:
                    answered = one.result()
                except NotAsked as error:
                    failed.append(error)
                    continue
                if answered.end not in LOST:
                    unanswered.discard(answered.id)
    if failed:
        raise failed[0]
    return [question.id for question in left if question.id in unanswered]


def _tries(parent: Path, name: str) -> list[Path]:
    """The folders in `parent` of the tries at `name` so far."""
    return sorted(parent.glob(f"{name}-try-*"))


def _sessions_file(out: Path, build: str) -> Path:
    return out / "answers" / f"{build}.jsonl"


def _read_sessions(out: Path, build: str) -> list[Answered]:
    path = _sessions_file(out, build)
    try:
        return [Answered(**json.loads(line)) for line in path.read_text().splitlines()]
    except FileNotFoundError:
        return []
    except (json.JSONDecodeError, TypeError) as error:
        raise NotAsked(f"{path}: {error}") from error


def read_answers(out: Path, build: str) -> list[Answered]:
    """The answers of `build` so far, without the sessions that were lost. Raises NotAsked when the
    file can't be read."""
    return [answered for answered in _read_sessions(out, build) if answered.end not in LOST]


def spent_usd(out: Path) -> float:
    """What the sessions of both builds in `out` have cost, the lost ones too."""
    return sum(session.cost_usd for build in BUILDS for session in _read_sessions(out, build))


def count(questions: Path, out: Path, before_view: str) -> tuple[str, bool]:
    """The right answers of both builds, by kind of file, and whether both bars are met.

    Raises NotAsked when a question has no answer, a build was not the same throughout or had
    changes of its own, or the one before the tool is not of the commit `before_view`.
    """
    asked = read_questions(questions)
    kinds = list(dict.fromkeys(question.kind for question in asked))
    rows, right = [], {}
    for build in BUILDS:
        answers = read_answers(out, build)
        if sorted(answered.id for answered in answers) != sorted(question.id for question in asked):
            raise NotAsked(f"{build} has {len(answers)} answers to {len(asked)} questions")
        commits = {answered.commit for answered in answers}
        if len(commits) != 1:
            raise NotAsked(f"{build} is more than one build: {', '.join(sorted(commits))}")
        [commit] = commits
        if commit.endswith("-dirty") or (commit == before_view) != (build == BUILDS[1]):
            raise NotAsked(f"{build} is the wrong build: {commit}")
        right[build] = sum(answered.is_right for answered in answers)
        cells = [
            f"{sum(a.is_right for a in answers if a.kind == kind)} of "
            f"{sum(a.kind == kind for a in answers)}"
            for kind in kinds
        ]
        spent = sum(session.cost_usd for session in _read_sessions(out, build))
        total = f"{right[build]} of {len(answers)}"
        rows.append([build, commit[:8], *cells, total, f"${spent:.2f}"])
    heads = ["Build", "Commit", *kinds, "All", "Cost"]
    lines = [heads, ["---"] * len(heads), *rows]
    passed = right[BUILDS[0]] >= _LEAST_WITH_VIEW and right[BUILDS[1]] <= _MOST_BEFORE_VIEW
    return "\n".join(f"| {' | '.join(line)} |" for line in lines), passed


def main(argv: Sequence[str] | None = None) -> int:
    """Ask the questions of both builds and print the table. Exits with 1 when a bar is missed and
    with 2 when the questions could not all be asked."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0] if __doc__ else None)
    parser.add_argument("--experiment", type=Path, required=True)
    parser.add_argument("--with-view", type=Path, required=True, help="the build with the tool")
    parser.add_argument("--before-view", type=Path, required=True, help="the build before it")
    parser.add_argument("--out", type=Path, required=True)
    arguments = parser.parse_args(argv)
    questions = arguments.experiment / "questions.jsonl"
    try:
        plan = tomllib.loads((arguments.experiment / "plan.toml").read_text())
        for build, halter in zip(BUILDS, (arguments.with_view, arguments.before_view), strict=True):
            left = run(halter, build, questions, arguments.out, plan["cost_cap_usd"])
            if left:
                raise NotAsked(f"{build} has no answer yet to {', '.join(left)}. Run this again.")
        [before_view] = [one["pin"] for one in plan["inputs"] if one["name"] == "build before view"]
        table, passed = count(questions, arguments.out, before_view)
    except NotAsked as error:
        print(error, file=sys.stderr)
        return 2
    print(f"{table}\n\n{'Both bars are met.' if passed else 'A bar is missed.'}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
