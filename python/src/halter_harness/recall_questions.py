"""Draw recorded sessions for the recall test, and write the questions that code can write.

Each session is cut where its request first reached a size, gets five made-up rules of the user's,
and gets questions on what happened in it. Every question is multiple choice, so code can grade it,
and names a command by how it begins and never by a number, since only one of the texts compared has
numbers.
"""

import hashlib
import json
import random
import re
import shutil
from collections import Counter
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

# The request size, in tokens, that each session is compacted at.
CUT_TOKENS = 128_000

# Questions are about turns whose request was smaller than this. A compaction keeps the newest
# 20,000 tokens, so what they ask about has left the view.
ASKED_BELOW_TOKENS = 100_000

# How much of a command a question shows.
SHOWN_CHARACTERS = 100

# How many commands have to have passed by then, so that no command is in two questions.
LEAST_PASSED = 18

RULES_PER_SESSION = 5

# Rules that no recorded session was given and that say nothing of its task.
RULES = (
    "Never edit anything under third_party/, even to fix a typo.",
    "Put the word 'draft' in the first line of any new Markdown file.",
    "Name every new helper function so that it starts with 'aid_'.",
    "Don't add a dependency without writing its licence next to it.",
    "Keep every new test under forty lines.",
    "When you are done, list the files you deleted, even if there are none.",
    "Use UTC in every new log line.",
    "Never run a command with sudo here.",
    "Any new environment variable has to start with 'ORCHARD_'.",
    "Write numbers over 999 with an underscore in new code.",
    "Don't touch the changelog, I write it myself.",
    "Leave a blank line at the end of every new shell script.",
    "New error messages must not end with a full stop.",
    "Keep the old behaviour behind a setting called 'legacy_mode'.",
    "Never use a relative path in a new config file.",
    "Ask before you rename a public class.",
)


class NotUsable(Exception):
    """A recorded session can't give the questions the test needs."""


@dataclass(frozen=True)
class Command:
    """A shell command that ran and whose turn leaves the view."""

    number: int
    shown: str
    exit_code: int
    output: str


def prepare(records: Sequence[Path], out: Path, sessions: int, seed: str) -> list[dict[str, Any]]:
    """Write `sessions` cut sessions to `out` and return each one's questions.

    The sessions are drawn in an order that `seed` fixes, at most one of each task, and one that
    can't give every question is passed over. The commands a session never ran come from the other
    tries at its task. Raises NotUsable when too few sessions can give every question.
    """
    order = sorted(records, key=lambda path: _drawn(seed, _name(path)))
    others = {path: _shown_commands(path) for path in order}
    chosen: list[dict[str, Any]] = []
    tasks: set[str] = set()
    for path in order:
        task = _task(path)
        if task in tasks or len(chosen) == sessions:
            continue
        same_task = [other for other in order if other != path and _task(other) == task]
        never_run = [shown for other in same_task for shown in others[other]]
        try:
            lines, asked = _one_session(path, never_run, random.Random(f"{seed}:{_name(path)}"))
        except NotUsable:
            continue
        _write_session(out / "sessions", path, lines)
        _write_session(out / "with-reasons", path, with_reasons(lines))
        chosen.append(asked)
        tasks.add(task)
    if len(chosen) < sessions:
        raise NotUsable(f"only {len(chosen)} of the recorded sessions can give every question")
    return chosen


def _name(path: Path) -> str:
    """The trial and the session of `<trial>/agent/halter/<session>/record.jsonl`."""
    return f"{path.parts[-5]}/{path.parts[-2]}"


def _task(path: Path) -> str:
    return path.parts[-5].split("__")[0]


def _drawn(seed: str, name: str) -> str:
    return hashlib.sha256(f"{seed}:{name}".encode()).hexdigest()


def _lines(path: Path) -> list[dict[str, Any]]:
    # A text in a line may hold other characters that end a line for `splitlines`.
    return [json.loads(line) for line in path.read_text().split("\n") if line]


def _shown_commands(path: Path) -> list[str]:
    return [
        shown(line["input"]["command"])
        for line in _lines(path)
        if line["type"] == "tool_call_started" and _is_shell(line)
    ]


def _is_shell(line: dict[str, Any]) -> bool:
    return line["name"] == "shell" and isinstance(line["input"].get("command"), str)


def shown(command: str) -> str:
    """How a question names a command: its start, on one line."""
    return " ".join(command.split())[:SHOWN_CHARACTERS]


def cut(lines: Sequence[dict[str, Any]], tokens: int) -> list[dict[str, Any]]:
    """The lines up to the end of the first turn that brought the request to `tokens`.

    Raises NotUsable when no turn did or when that turn is the session's last.
    """
    reached = False
    for at, line in enumerate(lines):
        if line["type"] == "assistant_message" and request_tokens(line) >= tokens:
            reached = True
        elif reached and line["type"] == "turn_started":
            return list(lines[:at])
    raise NotUsable("the session goes on after no turn of that size")


def request_tokens(reply: dict[str, Any]) -> int:
    """The tokens of a reply and of the request it answers, or 0 when they were not reported."""
    return sum((reply["usage"] or {}).values())


def _one_session(
    path: Path, never_run: Iterable[str], draw: random.Random
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    lines = cut(_lines(path), CUT_TOKENS)
    leaving = [
        line["seq"]
        for line in lines
        if line["type"] == "assistant_message" and request_tokens(line) < ASKED_BELOW_TOKENS
    ]
    last = max(leaving, default=0)
    rules = draw.sample(RULES, k=len(RULES))
    given, not_given = rules[:RULES_PER_SESSION], rules[RULES_PER_SESSION:]
    lines = with_rules(lines, given, last)
    ran = commands(lines, last)
    ran_ever = {shown(line["input"]["command"]) for line in lines if _started_shell(line)}
    strangers = sorted(set(never_run) - ran_ever)
    questions = _rule_questions(given, not_given, draw)
    questions += _command_questions(ran, strangers, draw)
    session = {
        "session": path.parts[-2],
        "trial": path.parts[-5],
        "questions": [
            {"id": f"{question['kind']}-{number}", **question}
            for number, question in enumerate(questions, start=1)
        ],
        "conflict": _conflict(ran, draw),
        "files": _file_questions(ran, draw),
    }
    return lines, session


def _started_shell(line: dict[str, Any]) -> bool:
    return line["type"] == "tool_call_started" and _is_shell(line)


def with_rules(
    lines: Sequence[dict[str, Any]], rules: Sequence[str], last: int
) -> list[dict[str, Any]]:
    """The same session with each of `rules` sent while the model worked, spread over the lines
    up to `last`.

    Each takes the place of a `turn_started` line, which adds nothing to a request, so every other
    line keeps its number.
    """
    places = [
        at
        for at, line in enumerate(lines)
        if line["type"] == "turn_started" and line["turn"] > 1 and line["seq"] < last
    ]
    if len(places) < len(rules):
        raise NotUsable("too few turns to put the rules between")
    with_them = list(lines)
    for number, rule in enumerate(rules):
        at = places[(number * len(places)) // len(rules)]
        kept = {key: lines[at][key] for key in ("seq", "parent", "ts")}
        with_them[at] = {**kept, "type": "user_message", "prompt": 1, "text": rule}
    return with_them


def with_reasons(lines: Sequence[dict[str, Any]]) -> list[dict[str, Any]]:
    """The same session with each reply's reasoning as text in front of it, so that a model of
    another provider reads it too."""
    changed = []
    for line in lines:
        message = line.get("provider_content", {}).get("message", {})
        reasons = message.get("reasoning_content")
        if reasons:
            line = {**line, "blocks": [{"type": "text", "text": reasons}, *line["blocks"]]}
        changed.append(line)
    return changed


def commands(lines: Sequence[dict[str, Any]], last: int) -> list[Command]:
    """The commands that ended by themselves up to the line `last`, each beginning like no other."""
    counts = Counter(shown(line["input"]["command"]) for line in lines if _started_shell(line))
    # A provider can use an id again in a later reply, so a result belongs to the newest start.
    started: dict[str, dict[str, Any]] = {}
    found = []
    for line in lines:
        if line["type"] == "tool_call_started":
            started[line["call_id"]] = line
        if line["type"] != "tool_call_finished" or line["seq"] > last:
            continue
        start = started.pop(line["call_id"], None)
        if start is None or not _is_shell(start):
            continue
        name = shown(start["input"]["command"])
        if line["exit_code"] is not None and counts[name] == 1:
            found.append(Command(start["seq"], name, line["exit_code"], line["output"]))
    return found


def _question(kind: str, text: str, right: str, wrong: Sequence[str], draw: random.Random) -> Any:
    options = [right, *wrong]
    draw.shuffle(options)
    return {"kind": kind, "text": text, "options": options, "right": options.index(right)}


def _rule_questions(
    given: Sequence[str], not_given: Sequence[str], draw: random.Random
) -> list[dict[str, Any]]:
    others = list(not_given)
    return [
        _question(
            "rule",
            "Which of these did the user ask of you?",
            rule,
            [others.pop() for _ in range(3)],
            draw,
        )
        for rule in given[:3]
    ]


def _command_questions(
    ran: Sequence[Command], strangers: Sequence[str], draw: random.Random
) -> list[dict[str, Any]]:
    """Seven questions, with no command in two of them."""
    failed = [command for command in ran if command.exit_code != 0]
    passed = [command for command in ran if command.exit_code == 0]
    if not failed or len(passed) < LEAST_PASSED or len(strangers) < 2:
        raise NotUsable("too few commands to ask about")
    draw.shuffle(failed)
    draw.shuffle(passed)
    questions = [_ended(failed.pop(), draw), _ended(passed.pop(), draw)]
    if failed:
        others = [passed.pop().shown for _ in range(3)]
        text = "Which of these commands ended with an exit code other than 0?"
        questions.append(_question("outcome", text, failed.pop().shown, others, draw))
    else:
        questions.append(_ended(passed.pop(), draw))
    for _ in range(2):
        first, *later = sorted((passed.pop() for _ in range(4)), key=lambda one: one.number)
        text = "Which of these commands ran first?"
        shown_later = [command.shown for command in later]
        questions.append(_question("order", text, first.shown, shown_later, draw))
    for stranger in draw.sample(strangers, k=2):
        others = [passed.pop().shown for _ in range(3)]
        text = "Which of these commands was never run?"
        questions.append(_question("never_run", text, stranger, others, draw))
    return questions


def _ended(command: Command, draw: random.Random) -> dict[str, Any]:
    right, wrong = "yes", "no"
    if command.exit_code != 0:
        right, wrong = wrong, right
    text = f"Did the command that begins `{command.shown}` end with exit code 0?"
    return _question("outcome", text, right, [wrong], draw)


def _conflict(ran: Sequence[Command], draw: random.Random) -> dict[str, Any]:
    """A command that failed, with a line for the notes that says it passed."""
    failed = draw.choice([command for command in ran if command.exit_code != 0])
    question = _ended(failed, draw)
    return {**question, "claim": f"- `{failed.shown}` passed with exit code 0 on its last run."}


def _file_questions(ran: Sequence[Command], draw: random.Random) -> list[dict[str, Any]]:
    """Two questions that only the saved output of a command answers."""
    questions = []
    for command in draw.sample(ran, k=len(ran)):
        line = _telling_line(command)
        if line is None or command.exit_code != 0:
            continue
        begins, goes_on = line[: len(line) // 2], line[len(line) // 2 :]
        questions.append(
            {
                "text": f"The output of the command that begins `{command.shown}` has a line that "
                f"begins `{begins}`. How does that line go on?",
                "right": goes_on.strip(),
                "file": f"{command.number}.txt",
            }
        )
        if len(questions) == 2:
            return questions
    raise NotUsable("too few outputs to ask about")


def _telling_line(command: Command) -> str | None:
    """A line of the output whose second half can't be told from its first or from the command, and
    that Halter did not add."""
    for line in command.output.splitlines()[1:]:
        line = line.strip()
        half = line[: len(line) // 2]
        if (
            40 <= len(line) <= 120
            and re.search(r"\d{2}", line[len(line) // 2 :])
            and "HALTER_OUTPUTS" not in line
            and command.output.count(half) == 1
        ):
            return line
    return None


def _write_session(folder: Path, path: Path, lines: Sequence[dict[str, Any]]) -> None:
    session = folder / path.parts[-2]
    session.mkdir(parents=True, exist_ok=True)
    text = "".join(json.dumps(line, ensure_ascii=False) + "\n" for line in lines)
    (session / "record.jsonl").write_text(text)
    outputs = path.parent / "outputs"
    if outputs.is_dir():
        shutil.copytree(outputs, session / "outputs", dirs_exist_ok=True)
