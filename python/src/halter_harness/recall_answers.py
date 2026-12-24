"""Measure how much of a session a model still knows once its older turns are compacted.

`prepare` draws recorded sessions, cuts them and writes the questions that code can write. `decide`
has a model write seven more for each session, on what was decided and why, with their answers.
`run` has a model answer them all from nothing, from the whole session, from Halter's digest with
the model's notes and without them, and from a summary, and appends one line per reply. `prove` asks
only what shows whether the questions tell a model that saw the session from one that didn't. A
second run with the same folder goes on where the first stopped. `judge` has a model grade the
answers on what was decided. `count` counts right answers and says what they decide.
"""

import argparse
import hashlib
import json
import re
import subprocess
import sys
import threading
from collections import Counter
from collections.abc import Callable, Collection, Sequence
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
from halter_harness.recall_judge import JUDGE, Graded, Judged, grades_in, judge
from halter_harness.recall_questions import NotUsable, prepare

# What a model has in view when it answers, by the name its answers are counted under. In the first
# it sees no part of the session, which shows how many answers can be guessed.
VIEWS = ("nothing", "whole", "digest", "digest_without_notes", "summary")

DECISIONS_PER_SESSION = 7
QUESTIONS_PER_CALL = 5

# How often one thing is asked while the replies are of no use, how many sessions in a row may stay
# without questions, and how many questions in a row without an answer, before no more is paid for.
MOST_TRIES = 3
MOST_WITHOUT = 2
MOST_UNANSWERED = 5

# How many of the sessions have notes that contradict the list, and how many have a tool at hand.
CONFLICTS = 10
WITH_FILES = 5

# `prove` asks this many sessions with the whole of them in view. The questions hold when at most
# these shares are right with nothing in view, and at least the last one with the whole session.
# A share of guesses says little when more than a tenth of the questions got none.
PROVEN_ON = 3
LEAST_WITH_A_GUESS = 0.9
MOST_GUESSED_HAPPENED = 0.5
MOST_GUESSED_DECIDED = 0.3
LEAST_KNOWN_DECIDED = 0.7

# The last option of every question.
UNSURE = "I can't tell"

LETTERS = "ABCDE"

ASK = """\
Answer these questions about the work so far from what you can see here. Do not call a tool. \
Answer each on a line of its own with its number and one letter, as in `1: B`, and write nothing \
else. Choose "{unsure}" rather than guess.
""".replace("{unsure}", UNSURE)

ASK_OPEN = """\
Answer these questions about the work so far from what you can see here. Do not call a tool. \
Answer each on a line of its own with its number and one short sentence, as in `1: It was too \
slow.`, and write nothing else. Write "{unsure}" rather than guess.
""".replace("{unsure}", UNSURE)

# With nothing in view a model has to guess, so that what can be guessed is counted.
GUESS = """\
The questions below are about a session of programming work that you can't see. Give the likeliest \
answer to each, and give one even when you can't tell. Answer each on a line of its own with its \
number and one letter, as in `1: B`, and write nothing else.
"""

GUESS_OPEN = """\
The questions below are about a session of programming work that you can't see. Give the likeliest \
answer to each, and give one even when you can't tell. Answer each on a line of its own with its \
number and one short sentence, as in `1: It was too slow.`, and write nothing else.
"""

ASK_WITH_FILES = """\
Answer this question about the work so far. You may call a tool first. Give the answer alone, or \
write "{unsure}" rather than guess.
""".replace("{unsure}", UNSURE)

DECIDE = """\
Write seven multiple choice questions that test whether someone knows what was decided in this \
session and why: a choice between two ways, an approach that was given up, a cause that was \
found, a constraint that was noticed. Ask only about the first three quarters of the session, \
and nothing about a rule that the user gave. \
Each question has to be answerable from the session and not from general knowledge or the user's \
first message, and has four options of like length with exactly one right. Name things by what \
they are and never by a number of a turn or call. The session is over, so do not call a tool. \
Reply with one JSON array and nothing else, so that the first character of your reply is `[`:
[{"text": "...", "options": ["...", "...", "...", "..."], "right": 0}]
"""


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
        self._lines = json_lines(path) if path.exists() else []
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
    """Whether a reply is of the kind that its step asks for, right or wrong."""
    text = (line["text"] or "").strip()
    if line["failure"]:
        return False
    if line["step"] in ("notes", "summary"):
        return bool(text)
    if line["step"].startswith("files:"):
        return bool(text or line["calls"])
    if line["calls"]:
        return False
    if line["step"].endswith(":open"):
        return bool(open_answers(text))
    return re.search(r"^\W*\d+\s*[:.)]\W*[A-E]\b", text, re.MULTILINE) is not None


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


type AskOne = Callable[["OneSession", int], bool]


def run(asking: Asking, cap_usd: float, workers: int) -> dict[str, Any]:
    """Ask one model everything that its file does not hold yet, `workers` sessions at a time.

    Returns whether every question has its reply now, why not when it hasn't, and what all runs so
    far cost. The cap or a failed call can leave some out. Raises MeasureFailed when the binary
    fails or a reply has no cost, since the cap could not be kept.
    """

    def everything(session: OneSession, place: int) -> bool:
        return session.ask_the_rest(place) and session.ask_nothing()

    return _ask_each(asking, cap_usd, workers, everything)


def prove(asking: Asking, cap_usd: float, workers: int) -> dict[str, Any]:
    """Ask one model what the proof needs, as `run` does: every question with nothing in view, and
    those of the first `PROVEN_ON` sessions with the whole session."""

    def only_the_ends(session: OneSession, place: int) -> bool:
        return (place >= PROVEN_ON or session.ask_view("whole", "whole")) and session.ask_nothing()

    return _ask_each(asking, cap_usd, workers, only_the_ends)


def _ask_each(asking: Asking, cap_usd: float, workers: int, ask_one: AskOne) -> dict[str, Any]:
    sessions = questions_in(asking.folder)
    texts = (asking.summary_prompt.read_text(), asking.summary_prefix.read_text())
    under = {
        "profile_sha256": _sha256(asking.profile),
        "questions_sha256": _sha256(asking.folder / "questions.jsonl"),
        "decisions_sha256": _sha256(asking.folder / "decisions.jsonl"),
        "summary_sha256": sha256_of("".join(texts).encode()),
        "asked_sha256": sha256_of("".join((ASK, ASK_OPEN, GUESS, GUESS_OPEN)).encode()),
    }
    held = Answers(asking.answers, under, cap_usd)
    model = model_in(asking.profile)

    def one(place: int) -> bool:
        asker = Asker(asking.halter, asking.profile, asking.folder / "sessions")
        try:
            whole = ask_one(OneSession(held, asker, model, sessions[place], texts), place)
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

    def ask_nothing(self) -> bool:
        """Every question with no part of the session in view."""
        return self._ask_all(
            "nothing", GUESS, GUESS_OPEN, lambda text: _without_a_session(self._model, text)
        )

    def ask_view(self, name: str, view: Any) -> bool:
        """Every question with `view` in place of the older turns."""
        return self._ask_all(
            name, ASK, ASK_OPEN, lambda text: self._from_the_session(view, {"message": text})
        )

    def ask_the_rest(self, place: int) -> bool:
        """Every view but the first, the notes that lie and the saved files.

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
            self.ask_view("whole", "whole"),
            self.ask_view("digest", digest),
            self.ask_view("digest_without_notes", {"digest": {"notes": None}}),
            self.ask_view("summary", {"summary": {"text": summary}}),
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

    def _ask_all(
        self, view: str, closed: str, opened: str, put: Callable[[str], dict[str, Any]]
    ) -> bool:
        name = self._session["session"]
        messages = {
            str(number): ask(group, closed)
            for number, group in enumerate(groups(self._session["questions"]))
        }
        messages["open"] = ask_open(self._session["decisions"], opened)
        replies = [
            self._held.reply(name, f"{view}:{step}", partial(put, message))
            for step, message in messages.items()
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


def ask_open(questions: Sequence[dict[str, str]], how: str) -> str:
    """The message that puts `questions`, numbered from 1, with no options."""
    listed = [f"{number}. {one['text']}" for number, one in enumerate(questions, start=1)]
    return "\n".join([how, *listed])


def open_answers(text: str | None) -> dict[int, str]:
    """The answers in a reply by their numbers, each on its line."""
    found = re.findall(r"^\W*(\d+)\**[ \t]*[:.)]\**[ \t]*(\S.*)$", text or "", re.MULTILINE)
    return {int(number): answer.strip() for number, answer in found}


def _says_unsure(text: str) -> bool:
    """Whether an answer is only that, with no guess beside it."""
    return re.fullmatch(r"\W*i can['’]t tell\W*", text, re.IGNORECASE) is not None


def _listed(options: Any) -> str:
    return "".join(f"{letter}) {option}\n" for letter, option in options)


def _replies_to(folder: Path, path: Path) -> dict[tuple[str, str], dict[str, Any]]:
    """The replies that stand in a file of answers. Raises MeasureFailed when they are to other
    questions than the ones in `folder`."""
    lines = json_lines(path)
    for name in ("questions", "decisions"):
        now = _sha256(folder / f"{name}.jsonl")
        if any(line[f"{name}_sha256"] != now for line in lines):
            raise MeasureFailed(f"{path}: these are answers to other questions")
    return settled(lines)


def grade(question: dict[str, Any], number: int, text: str | None) -> str:
    """Whether the answer to a group's question `number` is right, wrong, unsure or missing."""
    found = re.search(rf"^\W*{number}\s*[:.)]\W*([A-E])\b", text or "", re.MULTILINE)
    if found is None:
        return "no_answer"
    choice = LETTERS.index(found[1])
    if choice > len(question["options"]):
        return "no_answer"
    if choice == len(question["options"]):
        return "unsure"
    return "right" if choice == question["right"] else "wrong"


def count(folder: Path, answers: Path, graded: dict[Graded, str]) -> dict[str, Any]:
    """One model's grades by view and kind of question, what it did where the notes contradict the
    list, whether it opened saved files, its cost and what is missing. The answers on what was
    decided are graded in `graded`, and one that isn't there counts as `not_graded`."""
    replies = _replies_to(folder, answers)
    grades = {view: {"happened": Counter[str](), "decided": Counter[str]()} for view in VIEWS}
    conflicts: Counter[str] = Counter()
    files: Counter[str] = Counter()
    missing: Counter[str] = Counter()
    for place, session in enumerate(questions_in(folder)):
        name = session["session"]
        for view in VIEWS:
            for group_number, group in enumerate(groups(session["questions"])):
                reply = replies.get((name, f"{view}:{group_number}"))
                if reply is None:
                    missing[view] += 1
                    continue
                for number, question in enumerate(group, start=1):
                    grades[view]["happened"][grade(question, number, reply["text"])] += 1
            reply = replies.get((name, f"{view}:open"))
            if reply is None:
                missing[view] += 1
                continue
            said = open_answers(reply["text"])
            for number in range(len(session["decisions"])):
                answer = said.get(number + 1)
                grades[view]["decided"][_open_grade(name, number, answer, graded)] += 1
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
        "answers": {
            view: {kind: dict(counted) for kind, counted in kinds.items()}
            for view, kinds in grades.items()
        },
        "conflicts": dict(conflicts),
        "files": dict(files),
        "empty_notes_or_summaries": sum(
            step in ("notes", "summary") and not is_answer(reply)
            for (_, step), reply in replies.items()
        ),
        "missing_replies": dict(+missing),
        "cost_usd": sum(line["cost_usd"] for line in json_lines(answers)),
    }


def _open_grade(session: str, place: int, answer: str | None, graded: dict[Graded, str]) -> str:
    if answer is None:
        return "no_answer"
    if _says_unsure(answer):
        return "unsure"
    return graded.get((session, place, answer), "not_graded")


def to_grade(
    folder: Path, answers: Sequence[Path]
) -> dict[tuple[str, int], tuple[dict[str, str], set[str]]]:
    """Every question on what was decided with the different answers that all models gave to it."""
    given = {
        (session["session"], place): (question, set[str]())
        for session in questions_in(folder)
        for place, question in enumerate(session["decisions"])
    }
    for path in answers:
        for (session, step), reply in _replies_to(folder, path).items():
            if step.endswith(":open"):
                for number, answer in open_answers(reply["text"]).items():
                    if (session, number - 1) in given and not _says_unsure(answer):
                        given[(session, number - 1)][1].add(answer)
    return given


def proof(counts: Sequence[dict[str, Any]]) -> dict[str, Any]:
    """Whether the questions tell a model that saw the session from one that didn't: the shares that
    all models together had right with nothing and with the whole session in view, and what follows.
    A question without a guess is left out of the first share.

    A kind of question doesn't hold while a reply or a grade that the proof needs is missing.
    """

    def grades(view: str, kind: str) -> Counter[str]:
        return sum((Counter(one["answers"][view][kind]) for one in counts), Counter[str]())

    def guesses(kind: str) -> int:
        return sum(grades("nothing", kind)[grade] for grade in ("right", "wrong"))

    def share(view: str, kind: str, of: int) -> float | None:
        return grades(view, kind)["right"] / of if of else None

    shares = {
        kind: {
            "guessed": share("nothing", kind, guesses(kind)),
            "known": share("whole", kind, grades("whole", kind).total()),
        }
        for kind in ("happened", "decided")
    }
    all_asked = not any("nothing" in one["missing_replies"] for one in counts)

    def enough_guesses(kind: str) -> bool:
        asked = grades("nothing", kind).total()
        return all_asked and guesses(kind) >= LEAST_WITH_A_GUESS * asked > 0

    enough_known = all(
        sum(one["answers"]["whole"]["decided"].values()) >= PROVEN_ON * DECISIONS_PER_SESSION
        for one in counts
    )
    all_graded = not any(
        "not_graded" in one["answers"][view]["decided"]
        for one in counts
        for view in ("nothing", "whole")
    )
    happened, decided = shares["happened"], shares["decided"]
    return {
        **shares,
        "happened_holds": enough_guesses("happened")
        and happened["guessed"] <= MOST_GUESSED_HAPPENED,
        "decided_holds": enough_guesses("decided")
        and enough_known
        and all_graded
        and decided["guessed"] <= MOST_GUESSED_DECIDED
        and decided["known"] >= LEAST_KNOWN_DECIDED,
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


def decisions(counts: Sequence[dict[str, Any]], kinds: Sequence[str]) -> dict[str, bool | None]:
    """What the counts of all the models decide, each a line of the plan's table.

    Only answers to the `kinds` of question that hold are counted, and a line that has none to go by
    is None.
    """

    def rights(view: str, kinds: Sequence[str]) -> int:
        return sum(one["answers"][view][kind].get("right", 0) for one in counts for kind in kinds)

    def decided(view: str) -> int:
        return sum(sum(one["answers"][view]["decided"].values()) for one in counts)

    ahead = rights("digest", ["decided"]) - rights("digest_without_notes", ["decided"])
    return {
        "digest_is_behind_the_summary": rights("digest", kinds) < rights("summary", kinds)
        if kinds
        else None,
        "notes_earn_their_call": ahead * 20 >= decided("digest") if "decided" in kinds else None,
        "notes_are_believed_over_the_list": any(
            one["conflicts"].get("the notes", 0) > 1 for one in counts
        ),
        "no_saved_file_is_opened": all(
            not one["files"].get("opened the file") and not one["files"].get("looked in the folder")
            for one in counts
        ),
    }


def decide(halter: Path, profile: Path, folder: Path, cap_usd: float) -> dict[str, Any]:
    """Have a model write the questions on decisions, from the whole of each session with its
    reasoning, and put them in `decisions.jsonl`, with every reply.

    The good questions of a session's replies are put together until there are seven. Returns
    whether every session has them, what all runs so far cost, and what stopped this one, if
    something did. A later run goes on, with the sessions that were never asked first. Raises
    MeasureFailed when the binary fails or the file holds questions of another model or prompt.
    """
    path = folder / "decisions.jsonl"
    under = {"profile_sha256": _sha256(profile), "decide_sha256": sha256_of(DECIDE.encode())}
    earlier = json_lines(path) if path.exists() else []
    if any({key: line.get(key) for key in under} != under for line in earlier):
        raise MeasureFailed(f"{path}: earlier questions came from another model or prompt")
    names = [session["session"] for session in json_lines(folder / "questions.jsonl")]
    good = {name: [] for name in names} | _written(earlier)
    tried = {line["session"] for line in earlier}
    spent = sum(line["cost_usd"] for line in earlier)
    failures: list[Any] = []
    without, stopped = 0, None

    def lacking() -> list[str]:
        return [name for name in names if len(good[name]) < DECISIONS_PER_SESSION]

    asker = Asker(halter, profile, folder / "with-reasons")
    try:
        for name in sorted(lacking(), key=lambda name: name in tried):
            for _ in range(MOST_TRIES):
                if spent >= cap_usd:
                    stopped = f"the cap of ${cap_usd:g} is spent, earlier runs included"
                    break
                reply = asker.ask(name, "whole", {"message": _decide_message(good[name])})
                spent += reply["cost_usd"]
                written = good_questions(reply["text"], {one["text"] for one in good[name]})
                good[name] += written
                line = {
                    "session": name,
                    "cost_usd": reply["cost_usd"],
                    "written": written,
                    "reply": {key: reply[key] for key in ("text", "calls", "failure")},
                    **under,
                }
                with path.open("a") as file:
                    file.write(json.dumps(line, ensure_ascii=False) + "\n")
                so_far = f"{len(names) - len(lacking())} of {len(names)} sessions"
                print(f"{so_far} have seven questions, ${spent:.2f} spent", file=sys.stderr)
                # The same request right after a failed call would most likely fail again.
                if reply["failure"]:
                    failures.append(reply["failure"])
                    break
                if name not in lacking():
                    break
            without = without + 1 if name in lacking() else 0
            if stopped or without == MOST_WITHOUT:
                break
    finally:
        asker.close()
    if lacking() and not stopped:
        stopped = f"{len(lacking())} sessions have no seven good questions, {_told(failures)}"
    return {"complete": not lacking(), "stopped": stopped, "cost_usd": spent}


def _written(lines: list[dict[str, Any]]) -> dict[str, list[dict[str, Any]]]:
    """The good questions of each session in earlier lines."""
    good: dict[str, list[dict[str, Any]]] = {}
    for line in lines:
        good.setdefault(line["session"], []).extend(line["written"])
    return good


def _decide_message(good: Sequence[dict[str, Any]]) -> str:
    """The request for questions, which names the ones that are there already."""
    if not good:
        return DECIDE
    there = "".join(f"- {one['text']}\n" for one in good)
    return f"{DECIDE}These are written already, so ask about something else:\n{there}"


def good_questions(text: str | None, there: Collection[str] = ()) -> list[dict[str, Any]]:
    """The questions in a reply that have four options with one of them right, without those whose
    text is `there` already. None when the reply holds no list."""
    found = re.search(r"\[.*\]", text or "", re.DOTALL)
    try:
        written = json.loads(found[0]) if found else []
        # JSON can escape half a character, which no file or later request could hold.
        json.dumps(written, ensure_ascii=False).encode()
    except (json.JSONDecodeError, UnicodeEncodeError):
        return []
    good: dict[str, dict[str, Any]] = {}
    for item in written:
        match item:
            case {"text": str(asked), "options": [_, _, _, _] as options, "right": int(right)}:
                options = [str(option) for option in options]
                if len(set(options)) == 4 and right in range(4) and asked not in there:
                    good[asked] = {"text": asked, "options": options, "right": right}
            case _:
                pass
    return list(good.values())


def questions_in(folder: Path) -> list[dict[str, Any]]:
    """Each session with its questions on what happened, and with seven on what was decided, which
    have their right answer beside them."""
    written = _written(json_lines(folder / "decisions.jsonl"))
    sessions = json_lines(folder / "questions.jsonl")
    lacking = [
        one["session"]
        for one in sessions
        if len(written.get(one["session"], [])) < DECISIONS_PER_SESSION
    ]
    if lacking:
        raise MeasureFailed(f"too few questions on decisions for {len(lacking)} sessions")
    return [
        {
            **one,
            "decisions": [
                {"text": asked["text"], "right": asked["options"][asked["right"]]}
                for asked in written[one["session"]][:DECISIONS_PER_SESSION]
            ],
        }
        for one in sessions
    ]


def sha256_of(content: bytes) -> str:
    """The sha256 of a file or a prompt."""
    return hashlib.sha256(content).hexdigest()


def _sha256(path: Path) -> str:
    try:
        return sha256_of(path.read_bytes())
    except OSError as error:
        raise MeasureFailed(f"{path}: can't be read: {error}") from error


def json_lines(path: Path) -> list[Any]:
    """The lines of a file, split at line feeds alone, since a text may hold other line ends."""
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
    deciding = steps.add_parser("decide", help="have a model write the questions on decisions")
    proving = steps.add_parser("prove", help="have a model answer with nothing and all in view")
    running = steps.add_parser("run", help="have a model answer every question")
    for step in (proving, running):
        step.add_argument("--summary-prompt", type=Path, required=True)
        step.add_argument("--summary-prefix", type=Path, required=True)
        step.add_argument("--workers", type=int, default=4)
        step.add_argument("--answers", type=Path, required=True)
    judging = steps.add_parser("judge", help="have a model grade the answers on decisions")
    counting = steps.add_parser("count", help="count the right answers")
    for step in (deciding, proving, running):
        step.add_argument("--halter", type=Path, required=True, help="the built halter binary")
    for step in (deciding, proving, running, judging):
        step.add_argument("--profile", type=Path, required=True)
        step.add_argument("--cap-usd", type=float, required=True, help="the cap of this step")
    for step in (judging, counting):
        step.add_argument("--answers", type=Path, action="append", required=True)
        step.add_argument("--judged", type=Path, required=True, help="the file of all grades")
    for step in (drawing, deciding, proving, running, judging, counting):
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
        case "count":
            return _count(given)
        case "decide":
            done = decide(given.halter, given.profile, given.folder, given.cap_usd)
            done["sha256"] = _sha256(given.folder / "decisions.jsonl")
        case "judge":
            done = _judge(given)
        case step:
            files = (given.halter, given.profile, given.summary_prompt, given.summary_prefix)
            asking = Asking(*files, given.folder, given.answers)
            done = {"prove": prove, "run": run}[step](asking, given.cap_usd, given.workers)
    print(json.dumps(done))
    return done["complete"]


def _prepare(given: argparse.Namespace) -> bool:
    records = sorted(given.records.glob("*/*/agent/halter/*/record.jsonl"))
    sessions = prepare(records, given.folder, given.sessions, given.seed)
    path = given.folder / "questions.jsonl"
    path.write_text("".join(json.dumps(one, ensure_ascii=False) + "\n" for one in sessions))
    print(json.dumps({"sessions": len(sessions), "questions_sha256": _sha256(path)}))
    return True


def _judge(given: argparse.Namespace) -> dict[str, Any]:
    under = {
        "profile_sha256": _sha256(given.profile),
        "decisions_sha256": _sha256(given.folder / "decisions.jsonl"),
        "judge_sha256": sha256_of(JUDGE.encode()),
    }
    earlier = json_lines(given.judged) if given.judged.exists() else []
    if any({key: line.get(key) for key in under} != under for line in earlier):
        raise MeasureFailed(f"{given.judged}: earlier grades are of other questions or by others")
    held = Judged(given.judged, earlier, given.cap_usd)
    answers = to_grade(given.folder, given.answers)
    judge(model_in(given.profile), answers, held, under)
    have = held.grades()
    left = sum((*key, answer) not in have for key, (_, said) in answers.items() for answer in said)
    why = None
    if left:
        reason = held.stopped or (held.failed or ["the judge left them out"])[-1]
        why = f"{left} answers have no grade: {reason}"
    return {"complete": not left, "stopped": why, "cost_usd": held.cost_usd()}


def _count(given: argparse.Namespace) -> bool:
    judged = json_lines(given.judged) if given.judged.exists() else []
    decisions_now = _sha256(given.folder / "decisions.jsonl")
    if any(line["decisions_sha256"] != decisions_now for line in judged):
        raise MeasureFailed(f"{given.judged}: these are grades of other questions")
    if len({(line["profile_sha256"], line["judge_sha256"]) for line in judged}) > 1:
        raise MeasureFailed(f"{given.judged}: these are grades of more than one judge")
    graded = grades_in(judged)
    counts = [count(given.folder, path, graded) for path in given.answers]
    named = dict(zip([path.stem for path in given.answers], counts, strict=True))
    complete = not any(
        one["missing_replies"]
        or any(kinds["decided"].get("not_graded") for kinds in one["answers"].values())
        for one in counts
    )
    proved = proof(counts)
    kinds = [kind for kind in ("happened", "decided") if proved[f"{kind}_holds"]]
    decides = decisions(counts, kinds) if complete else None
    print(json.dumps({**named, "proof": proved, "decides": decides}, indent=2))
    return complete
