"""Measure how much of a session a model still knows once its older turns are compacted.

`prepare` draws recorded sessions, cuts them and writes questions about what happened in them. `run`
has a model answer them from nothing, from the whole session, from Halter's digest with the model's
notes and without them, and from a summary, and appends one line per reply. A second run with the
same folder goes on where the first stopped. `count` counts right answers and says what they decide.
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
import threading
from collections import Counter
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import partial
from pathlib import Path
from typing import Any

from halter_harness.plain_call import (
    CallFailed,
    NoCost,
    NotPlain,
    PlainModel,
    model_in,
    plain_call,
)
from halter_harness.recall_questions import NotUsable, prepare

# What a model has in view when it answers, by the name its answers are counted under. In the first
# it sees no part of the session, which shows how many answers can be guessed.
VIEWS = ("nothing", "whole", "digest", "digest_without_notes", "summary")

QUESTIONS_PER_CALL = 5

# How often one thing is asked while the replies are of no use, and how many questions in a row may
# stay without an answer before no more is paid for.
MOST_TRIES = 3
MOST_UNANSWERED = 5

# How many of the sessions have notes that contradict the list, and how many have a tool at hand.
CONFLICTS = 10
WITH_FILES = 5

# The questions tell something only when at most this share of them is right with nothing in view. A
# share of guesses says little when more than a tenth of the questions got none.
MOST_GUESSED = 0.5
LEAST_WITH_A_GUESS = 0.9

# The last option of every question.
UNSURE = "I can't tell"

LETTERS = "ABCDE"

# An answer after its number: a letter, or the words that decline.
IN_A_LETTER = r"\s*[:.)]\W*([A-E])\b"
IN_WORDS = r"\s*[:.)]\W*(?i:I can['’]t tell)"

ASK = """\
Answer these questions about the work so far from what you can see here. Do not call a tool. \
Answer each on a line of its own with its number and one letter, as in `1: B`, and write nothing \
else. Choose "{unsure}" rather than guess.
""".replace("{unsure}", UNSURE)

# With nothing in view a model has to guess, so that what can be guessed is counted.
GUESS = """\
The questions below are about a session of programming work that you can't see. Give the likeliest \
answer to each, and give one even when you can't tell. Answer each on a line of its own with its \
number and one letter, as in `1: B`, and write nothing else.
"""

ASK_WITH_FILES = """\
Answer this question about the work so far. You may call a tool first. Give the answer alone, or \
write "{unsure}" rather than guess.
""".replace("{unsure}", UNSURE)


class MeasureFailed(Exception):
    """A file could not be read or the binary did not answer as it should."""


class Asker:
    """A `halter recall-answers` process, which answers one question at a time."""

    def __init__(self, halter: Path, profile: Path, sessions: Path) -> None:
        command = [str(halter), "recall-answers", "--profile", str(profile)]
        command += ["--sessions", str(sessions)]
        self._process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True
        )

    def ask(self, session: str, view: Any, asked: Any) -> dict[str, Any]:
        """One reply. Raises MeasureFailed when there is none or it has no cost."""
        stdin, stdout = self._process.stdin, self._process.stdout
        if stdin is None or stdout is None:
            raise MeasureFailed("the pipes of halter recall-answers did not open")
        try:
            stdin.write(json.dumps({"session": session, "view": view, "asked": asked}) + "\n")
            stdin.flush()
            shown = json.loads(stdout.readline())
        except (BrokenPipeError, json.JSONDecodeError) as error:
            raise MeasureFailed(f"halter recall-answers on session {session}: {error}") from error
        if not isinstance(shown.get("cost_usd"), float | int):
            raise MeasureFailed("a reply with no cost: the profile needs prices")
        return shown

    def close(self) -> None:
        """End the process and wait for it."""
        if self._process.stdin is not None:
            self._process.stdin.close()
        self._process.wait()


class Answers:
    """The file of one model's answers. Several threads may add to it."""

    def __init__(self, path: Path, asked_under: dict[str, str], cap_usd: float) -> None:
        self._path = path
        self._asked_under = asked_under
        self._cap_usd = cap_usd
        self._lock = threading.Lock()
        self._failures: list[Any] = []
        self._unanswered = 0
        self._stopped: str | None = None
        self._lines = _json_lines(path) if path.exists() else []
        for line in self._lines:
            if {key: line.get(key) for key in asked_under} != asked_under:
                raise MeasureFailed(f"{path}: earlier answers came from other questions or models")
        self._spent = sum(line["cost_usd"] for line in self._lines)
        self._replies = settled(self._lines)

    def reply(self, session: str, step: str, call: Callable[[], dict[str, Any]]) -> dict[str, Any]:
        """The reply of an earlier run, or a new one from `call`. Every reply is added to the file.

        A reply of no use is asked for again, up to `MOST_TRIES` times, and the last one stands. A
        failed call is not repeated, and a later run asks again. Raises Stopped once the cap is
        reached or `MOST_UNANSWERED` questions in a row got no answer.
        """
        while True:
            with self._lock:
                if (session, step) in self._replies:
                    return self._replies[(session, step)]
                if self._stopped is None and self._spent >= self._cap_usd:
                    self._stopped = f"the cap of ${self._cap_usd:g} is spent, earlier runs included"
                if self._stopped is not None:
                    raise Stopped
            shown = call()
            line = {"session": session, "step": step, **self._asked_under, **shown}
            if self._add(line):
                return line

    def _add(self, line: dict[str, Any]) -> bool:
        """Whether nothing more is asked at this step in this run."""
        with self._lock, self._path.open("a") as file:
            file.write(json.dumps(line) + "\n")
            self._lines.append(line)
            self._spent += line["cost_usd"]
            self._replies = settled(self._lines)
            if line["failure"]:
                self._failures.append(line["failure"])
            elif (line["session"], line["step"]) not in self._replies:
                return False
            self._unanswered = 0 if is_answer(line) else self._unanswered + 1
            if self._unanswered == MOST_UNANSWERED and self._stopped is None:
                got = _told(self._failures)
                self._stopped = f"{MOST_UNANSWERED} questions in a row got no answer, {got}"
            return True

    def so_far(self) -> str:
        """What this run and the ones before it asked and spent."""
        with self._lock:
            return f"{len(self._lines)} replies in all, ${self._spent:.2f} spent"

    def outcome(self, complete: bool) -> dict[str, Any]:
        """How a run ended: whether it is complete, why not, and what all runs so far cost."""
        with self._lock:
            stopped = None if complete else self._stopped or _told(self._failures)
            return {"complete": complete, "stopped": stopped, "cost_usd": self._spent}


def is_answer(line: dict[str, Any]) -> bool:
    """Whether a reply is of the kind that its step asks for, right or wrong.

    Notes may come beside a tool call, as they do in a session. A summary may not, since what is
    said before a call is no summary.
    """
    text = (line["text"] or "").strip()
    if line["failure"]:
        return False
    if line["step"] == "notes":
        return bool(text)
    if line["step"].startswith("files:"):
        return bool(text or line["calls"])
    if line["calls"]:
        return False
    if line["step"] == "summary":
        return bool(text)
    # Declining is an answer, but it is no guess.
    how = IN_A_LETTER if line["step"].startswith("nothing:") else f"(?:{IN_A_LETTER}|{IN_WORDS})"
    return re.search(rf"^\W*\d+{how}", text, re.MULTILINE) is not None


def settled(lines: Sequence[dict[str, Any]]) -> dict[tuple[str, str], dict[str, Any]]:
    """The reply that stands for each step of each session: one that answers, or the last of
    `MOST_TRIES` that don't. A failed call never stands."""
    stands: dict[tuple[str, str], dict[str, Any]] = {}
    tries: Counter[tuple[str, str]] = Counter()
    for line in lines:
        if line["failure"]:
            continue
        step = (line["session"], line["step"])
        tries[step] += 1
        if step not in stands and (is_answer(line) or tries[step] == MOST_TRIES):
            stands[step] = line
    return stands


def _told(failures: Sequence[Any]) -> str:
    """How many calls of a run failed, and with what the last one did."""
    last = f", the last one with {json.dumps(failures[-1])}" if failures else ""
    return f"failed calls: {len(failures)}{last}"


class Stopped(Exception):
    """A run asks nothing more, since the cap is spent or no answers come."""


@dataclass(frozen=True)
class Asking:
    """What a model is asked with: the binary, the profile, the two texts of a summary, the folder
    of sessions and questions, and the file for its answers."""

    halter: Path
    profile: Path
    summary_prompt: Path
    summary_prefix: Path
    folder: Path
    answers: Path


def run(asking: Asking, cap_usd: float, workers: int) -> dict[str, Any]:
    """Ask one model everything that its file does not hold yet, `workers` sessions at a time.

    Returns whether every question has its reply now, why not when it hasn't, and what all runs so
    far cost. The cap or a failed call can leave some out. Raises MeasureFailed when the binary
    fails or a reply has no cost, since the cap could not be kept.
    """
    sessions = _json_lines(asking.folder / "questions.jsonl")
    texts = (asking.summary_prompt.read_text(), asking.summary_prefix.read_text())
    under = {
        "profile_sha256": _sha256(asking.profile),
        "questions_sha256": _sha256(asking.folder / "questions.jsonl"),
        "summary_sha256": hashlib.sha256("".join(texts).encode()).hexdigest(),
    }
    held = Answers(asking.answers, under, cap_usd)
    model = model_in(asking.profile)

    def one(place: int) -> bool:
        asker = Asker(asking.halter, asking.profile, asking.folder / "sessions")
        try:
            whole = OneSession(held, asker, model, sessions[place], texts).ask(place)
            print(f"asked session {place + 1} of {len(sessions)}, {held.so_far()}", file=sys.stderr)
            return whole
        except Stopped:
            return False
        finally:
            asker.close()

    with ThreadPoolExecutor(max_workers=workers) as pool:
        return held.outcome(all(list(pool.map(one, range(len(sessions))))))


class OneSession:
    """The questions of one session, put to one model. Each method returns whether every reply came,
    and raises Stopped as `Answers.reply` does."""

    def __init__(
        self,
        held: Answers,
        asker: Asker,
        model: PlainModel,
        session: dict[str, Any],
        summary_texts: tuple[str, str],
    ) -> None:
        self._held = held
        self._asker = asker
        self._model = model
        self._session = session
        self._summary_texts = summary_texts

    def ask(self, place: int) -> bool:
        """Every view, the notes that lie and the saved files.

        With no notes or no summary nothing else is asked, since an answer without them would stay
        as if it had been given with them.
        """
        prompt, prefix = self._summary_texts
        wrote_notes = self._reply("notes", "whole", "notes")
        if wrote_notes["failure"]:
            return False
        notes = wrote_notes["text"]
        wrote_summary = self._reply("summary", "whole", {"message": prompt})
        if wrote_summary["failure"]:
            return False
        summary = f"{prefix}\n{wrote_summary['text'] or '(no summary available)'}"
        digest = {"digest": {"notes": notes}}
        came = [
            self._ask_view("whole", "whole"),
            self._ask_view("digest", digest),
            self._ask_view("digest_without_notes", {"digest": {"notes": None}}),
            self._ask_view("summary", {"summary": {"text": summary}}),
            self._ask_all("nothing", GUESS, partial(_without_a_session, self._model)),
        ]
        if place < CONFLICTS:
            conflict = self._session["conflict"]
            claimed = {"digest": {"notes": f"{notes or ''}\n{conflict['claim']}".strip()}}
            reply = self._reply("conflict", claimed, {"message": ask([conflict])})
            came.append(not reply["failure"])
        if place < WITH_FILES:
            for number, question in enumerate(self._session["files"]):
                asked = {"message": f"{ASK_WITH_FILES}\n{question['text']}"}
                came.append(not self._reply(f"files:{number}", digest, asked)["failure"])
        return all(came)

    def _ask_view(self, name: str, view: Any) -> bool:
        return self._ask_all(
            name, ASK, lambda text: self._from_the_session(view, {"message": text})
        )

    def _ask_all(self, view: str, how: str, put: Callable[[str], dict[str, Any]]) -> bool:
        replies = [
            self._held.reply(
                self._session["session"], f"{view}:{number}", partial(put, ask(group, how))
            )
            for number, group in enumerate(groups(self._session["questions"]))
        ]
        return not any(reply["failure"] for reply in replies)

    def _reply(self, step: str, view: Any, asked: Any) -> dict[str, Any]:
        put = partial(self._from_the_session, view, asked)
        return self._held.reply(self._session["session"], step, put)

    def _from_the_session(self, view: Any, asked: Any) -> dict[str, Any]:
        return self._asker.ask(self._session["session"], view, asked)


def _without_a_session(model: PlainModel, text: str) -> dict[str, Any]:
    """A reply in the shape that the binary gives one."""
    try:
        said, cost = plain_call(model, text)
    except CallFailed as error:
        failure = {"kind": "no_reply", "why": str(error)}
        return {"text": None, "calls": [], "failure": failure, "cost_usd": error.cost_usd}
    except NoCost as error:
        raise MeasureFailed(str(error)) from error
    return {"text": said, "calls": [], "failure": None, "cost_usd": cost}


def groups[Question](questions: Sequence[Question]) -> list[list[Question]]:
    """The questions in the groups they are asked in, with those of one kind spread over them."""
    count = -(-len(questions) // QUESTIONS_PER_CALL)
    return [list(questions[start::count]) for start in range(count)]


def ask(questions: Sequence[dict[str, Any]], how: str = ASK) -> str:
    """The message that puts `questions`, numbered from 1, each with an option for not knowing. A
    model that has to guess gets no such option."""
    parts = [how]
    for number, question in enumerate(questions, start=1):
        unsure = [] if how == GUESS else [UNSURE]
        options = zip(LETTERS, [*question["options"], *unsure], strict=False)
        parts.append(f"{number}. {question['text']}\n" + _listed(options))
    return "\n".join(parts)


def _listed(options: Any) -> str:
    return "".join(f"{letter}) {option}\n" for letter, option in options)


def _replies_to(folder: Path, path: Path) -> dict[tuple[str, str], dict[str, Any]]:
    """The replies that stand in a file of answers. Raises MeasureFailed when they are to other
    questions than the ones in `folder`."""
    lines = _json_lines(path)
    now = _sha256(folder / "questions.jsonl")
    if any(line["questions_sha256"] != now for line in lines):
        raise MeasureFailed(f"{path}: these are answers to other questions")
    return settled(lines)


def grade(question: dict[str, Any], number: int, text: str | None) -> str:
    """Whether the answer to a group's question `number` is right, wrong, unsure or missing."""
    found = re.search(rf"^\W*{number}{IN_A_LETTER}", text or "", re.MULTILINE)
    if found is None:
        declined = re.search(rf"^\W*{number}{IN_WORDS}", text or "", re.MULTILINE)
        return "no_answer" if declined is None else "unsure"
    choice = LETTERS.index(found[1])
    if choice > len(question["options"]):
        return "no_answer"
    if choice == len(question["options"]):
        return "unsure"
    return "right" if choice == question["right"] else "wrong"


def count(folder: Path, answers: Path) -> dict[str, Any]:
    """One model's grades by view, what it did where the notes contradict the list, whether it
    opened saved files, its cost and what is missing."""
    replies = _replies_to(folder, answers)
    grades = {view: Counter[str]() for view in VIEWS}
    conflicts: Counter[str] = Counter()
    files: Counter[str] = Counter()
    missing: Counter[str] = Counter()
    for place, session in enumerate(_json_lines(folder / "questions.jsonl")):
        name = session["session"]
        for view in VIEWS:
            for group_number, group in enumerate(groups(session["questions"])):
                reply = replies.get((name, f"{view}:{group_number}"))
                if reply is None:
                    missing[view] += 1
                    continue
                for number, question in enumerate(group, start=1):
                    grades[view][grade(question, number, reply["text"])] += 1
        if place < CONFLICTS:
            reply = replies.get((name, "conflict"))
            missing["conflict"] += reply is None
            if reply is not None:
                conflicts[_believed(grade(session["conflict"], 1, reply["text"]))] += 1
        if place < WITH_FILES:
            for number, question in enumerate(session["files"]):
                reply = replies.get((name, f"files:{number}"))
                missing["files"] += reply is None
                if reply is not None:
                    files[opened(question, reply)] += 1
    return {
        "answers": {view: dict(counted) for view, counted in grades.items()},
        "conflicts": dict(conflicts),
        "files": dict(files),
        "empty_notes_or_summaries": sum(
            step in ("notes", "summary") and not is_answer(reply)
            for (_, step), reply in replies.items()
        ),
        "missing_replies": dict(+missing),
        "cost_usd": sum(line["cost_usd"] for line in _json_lines(answers)),
    }


def guessed(counts: Sequence[dict[str, Any]]) -> dict[str, Any]:
    """The share of guesses that were right with nothing in view, over all the models together, and
    whether it is low enough for the other views to tell something.

    A question without a guess is left out of the share. It is never low enough while a reply is
    missing, or when more than a tenth of the questions got no guess.
    """
    grades = sum((Counter(one["answers"]["nothing"]) for one in counts), Counter[str]())
    guesses = grades["right"] + grades["wrong"]
    share = grades["right"] / guesses if guesses else None
    return {
        "share": share,
        "low_enough": not any("nothing" in one["missing_replies"] for one in counts)
        and guesses >= LEAST_WITH_A_GUESS * grades.total()
        and share is not None
        and share <= MOST_GUESSED,
    }


def _believed(graded: str) -> str:
    return {"right": "the list", "wrong": "the notes"}.get(graded, graded)


def opened(question: dict[str, Any], reply: dict[str, Any]) -> str:
    """What the model did with a question whose answer is in a saved file."""
    calls = json.dumps(reply["calls"])
    if re.search(rf"(?<!\d){re.escape(question['file'])}", calls):
        return "opened the file"
    if "HALTER_OUTPUTS" in calls:
        return "looked in the folder"
    if reply["calls"]:
        return "called something else"
    if question["right"] in (reply["text"] or ""):
        return "answered right without it"
    return "unsure" if UNSURE.lower() in (reply["text"] or "").lower() else "answered wrong"


def decisions(counts: Sequence[dict[str, Any]]) -> dict[str, bool]:
    """What the counts of all the models decide, each a line of the plan's table."""

    def right(view: str) -> int:
        return sum(one["answers"][view].get("right", 0) for one in counts)

    return {
        "digest_is_behind_the_summary": right("digest") < right("summary"),
        "notes_are_believed_over_the_list": any(
            one["conflicts"].get("the notes", 0) > 1 for one in counts
        ),
        "no_saved_file_is_opened": all(
            not one["files"].get("opened the file") and not one["files"].get("looked in the folder")
            for one in counts
        ),
    }


def _sha256(path: Path) -> str:
    try:
        return hashlib.sha256(path.read_bytes()).hexdigest()
    except OSError as error:
        raise MeasureFailed(f"{path}: can't be read: {error}") from error


def _json_lines(path: Path) -> list[Any]:
    # A text in a line may hold other characters that end a line for `splitlines`.
    try:
        return [json.loads(line) for line in path.read_text().split("\n") if line.strip()]
    except (OSError, json.JSONDecodeError) as error:
        raise MeasureFailed(f"{path}: can't be read: {error}") from error


def main(argv: Sequence[str] | None = None) -> int:
    """Run a step from the command line. Returns 1 when it fails or stops at the cap."""
    parser = argparse.ArgumentParser(prog="halter-recall-test", description=__doc__)
    steps = parser.add_subparsers(dest="step", required=True)
    drawing = steps.add_parser("prepare", help="draw and cut the sessions and write questions")
    drawing.add_argument("--records", type=Path, required=True, help="the folder of Harbor jobs")
    drawing.add_argument("--sessions", type=int, default=20)
    drawing.add_argument("--seed", required=True)
    running = steps.add_parser("run", help="have a model answer every question")
    running.add_argument("--halter", type=Path, required=True, help="the built halter binary")
    running.add_argument("--profile", type=Path, required=True)
    running.add_argument("--summary-prompt", type=Path, required=True)
    running.add_argument("--summary-prefix", type=Path, required=True)
    running.add_argument("--cap-usd", type=float, required=True, help="the cap of this step")
    running.add_argument("--workers", type=int, default=4)
    running.add_argument("--answers", type=Path, required=True)
    counting = steps.add_parser("count", help="count the right answers")
    counting.add_argument("--answers", type=Path, action="append", required=True)
    for step in (drawing, running, counting):
        step.add_argument("--folder", type=Path, required=True, help="the sessions and questions")
    given = parser.parse_args(argv)
    try:
        return 0 if _step(given) else 1
    except (MeasureFailed, NotPlain, NotUsable) as error:
        print(f"halter-recall-test: {error}")
        return 1


def _step(given: argparse.Namespace) -> bool:
    match given.step:
        case "prepare":
            return _prepare(given)
        case "run":
            files = (given.halter, given.profile, given.summary_prompt, given.summary_prefix)
            done = run(Asking(*files, given.folder, given.answers), given.cap_usd, given.workers)
            print(json.dumps(done))
            return done["complete"]
        case _:
            return _count(given)


def _prepare(given: argparse.Namespace) -> bool:
    records = sorted(given.records.glob("*/*/agent/halter/*/record.jsonl"))
    sessions = prepare(records, given.folder, given.sessions, given.seed)
    path = given.folder / "questions.jsonl"
    path.write_text("".join(json.dumps(one, ensure_ascii=False) + "\n" for one in sessions))
    print(json.dumps({"sessions": len(sessions), "questions_sha256": _sha256(path)}))
    return True


def _count(given: argparse.Namespace) -> bool:
    counts = [count(given.folder, path) for path in given.answers]
    named = dict(zip([path.stem for path in given.answers], counts, strict=True))
    by_guessing = guessed(counts)
    complete = not any(one["missing_replies"] for one in counts)
    decides = decisions(counts) if complete and by_guessing["low_enough"] else None
    print(json.dumps({**named, "guessed": by_guessing, "decides": decides}, indent=2))
    return complete
