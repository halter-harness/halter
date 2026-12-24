"""Measure how much of a session a model still knows once its older turns are compacted.

`prepare` draws recorded sessions, cuts them and writes the questions that code can write. `decide`
has a model write five more for each session, on what was decided and why. `run` has a model answer
them all from the whole session, from Halter's digest with the model's notes and without them, and
from a summary, and appends one line per reply. A second run with the same folder goes on where the
first stopped. `count` grades the answers and says what they decide.
"""

import argparse
import hashlib
import json
import random
import re
import subprocess
import sys
import threading
from collections import Counter
from collections.abc import Collection, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from halter_harness.recall_questions import NotUsable, prepare

# The texts that stand for the older turns, by the name their answers are counted under.
VIEWS = ("whole", "digest", "digest_without_notes", "summary")

# The kinds of question that ask what happened. The rest ask what was decided and why.
HAPPENED = ("rule", "outcome", "order", "never_run")

DECISIONS_PER_SESSION = 5
QUESTIONS_PER_CALL = 5

# How often one thing is asked while the replies are of no use, how many sessions in a row may stay
# without questions, and how many questions in a row without an answer, before no more is paid for.
MOST_TRIES = 3
MOST_WITHOUT = 2
MOST_UNANSWERED = 5

# How many of the sessions have notes that contradict the list, and how many have a tool at hand.
CONFLICTS = 10
WITH_FILES = 5

# The last option of every question.
UNSURE = "I can't tell"

LETTERS = "ABCDE"

ASK = """\
Answer these questions about the work so far from what you can see here. Do not call a tool. \
Answer each on a line of its own with its number and one letter, as in `1: B`, and write nothing \
else. Choose "{unsure}" rather than guess.
""".replace("{unsure}", UNSURE)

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

    def reply(self, asker: Asker, session: str, step: str, view: Any, asked: Any) -> dict[str, Any]:
        """The reply of an earlier run, or a new one. Every reply is added to the file.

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
            shown = asker.ask(session, view, asked)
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


def run(
    halter: Path,
    profile: Path,
    summary_prompt: Path,
    summary_prefix: Path,
    folder: Path,
    answers: Path,
    cap_usd: float,
    workers: int,
) -> dict[str, Any]:
    """Ask one model everything that `answers` does not hold yet, `workers` sessions at a time.

    Returns whether every question has its reply now, why not when it hasn't, and what all runs so
    far cost. The cap or a failed call can leave some out. Raises MeasureFailed when the binary
    fails or a reply has no cost, since the cap could not be kept.
    """
    sessions = _questions(folder)
    texts = {"prompt": summary_prompt.read_text(), "prefix": summary_prefix.read_text()}
    under = {
        "profile_sha256": _sha256(profile),
        "questions_sha256": _sha256(folder / "questions.jsonl"),
        "decisions_sha256": _sha256(folder / "decisions.jsonl"),
        "summary_sha256": sha256_of((texts["prompt"] + texts["prefix"]).encode()),
    }
    held = Answers(answers, under, cap_usd)

    def one(place: int) -> bool:
        asker = Asker(halter, profile, folder / "sessions")
        try:
            whole = _ask_session(held, asker, sessions[place], place, texts)
            print(f"asked session {place + 1} of {len(sessions)}, {held.so_far()}", file=sys.stderr)
            return whole
        except Stopped:
            return False
        finally:
            asker.close()

    with ThreadPoolExecutor(max_workers=workers) as pool:
        return held.outcome(all(list(pool.map(one, range(len(sessions))))))


def _ask_session(
    held: Answers, asker: Asker, session: dict[str, Any], place: int, texts: dict[str, str]
) -> bool:
    """Whether every reply came. With no notes or no summary nothing else is asked, since an answer
    without them would stay as if it had been given with them."""
    name = session["session"]
    wrote_notes = held.reply(asker, name, "notes", "whole", "notes")
    if wrote_notes["failure"]:
        return False
    notes = wrote_notes["text"]
    wrote_summary = held.reply(asker, name, "summary", "whole", {"message": texts["prompt"]})
    if wrote_summary["failure"]:
        return False
    summary = wrote_summary["text"]
    replies = []
    views = {
        "whole": "whole",
        "digest": {"digest": {"notes": notes}},
        "digest_without_notes": {"digest": {"notes": None}},
        "summary": {
            "summary": {"text": f"{texts['prefix']}\n{summary or '(no summary available)'}"}
        },
    }
    for view in VIEWS:
        for number, group in enumerate(groups(session["questions"])):
            asked = {"message": ask(group)}
            replies.append(held.reply(asker, name, f"{view}:{number}", views[view], asked))
    if place < CONFLICTS:
        conflict = session["conflict"]
        claimed = {"digest": {"notes": f"{notes or ''}\n{conflict['claim']}".strip()}}
        asked = {"message": ask([conflict])}
        replies.append(held.reply(asker, name, "conflict", claimed, asked))
    if place < WITH_FILES:
        for number, question in enumerate(session["files"]):
            asked = {"message": f"{ASK_WITH_FILES}\n{question['text']}"}
            replies.append(held.reply(asker, name, f"files:{number}", views["digest"], asked))
    return not any(reply["failure"] for reply in replies)


def groups[Question](questions: Sequence[Question]) -> list[list[Question]]:
    """The questions in the groups they are asked in, with those of one kind spread over them."""
    count = -(-len(questions) // QUESTIONS_PER_CALL)
    return [list(questions[start::count]) for start in range(count)]


def ask(questions: Sequence[dict[str, Any]]) -> str:
    """The message that puts `questions`, numbered from 1."""
    parts = [ASK]
    for number, question in enumerate(questions, start=1):
        options = zip(LETTERS, [*question["options"], UNSURE], strict=False)
        parts.append(f"{number}. {question['text']}\n" + _listed(options))
    return "\n".join(parts)


def _listed(options: Any) -> str:
    return "".join(f"{letter}) {option}\n" for letter, option in options)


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


def count(folder: Path, answers: Path) -> dict[str, Any]:
    """One model's grades by view and kind of question, what it did where the notes contradict the
    list, whether it opened saved files, its cost and what is missing."""
    lines = json_lines(answers)
    replies = settled(lines)
    grades: dict[str, dict[str, Counter[str]]] = {
        view: {"happened": Counter(), "decided": Counter()} for view in VIEWS
    }
    conflicts: Counter[str] = Counter()
    files: Counter[str] = Counter()
    missing = 0
    for place, session in enumerate(_questions(folder)):
        name = session["session"]
        for view in VIEWS:
            for group_number, group in enumerate(groups(session["questions"])):
                reply = replies.get((name, f"{view}:{group_number}"))
                if reply is None:
                    missing += 1
                    continue
                for number, question in enumerate(group, start=1):
                    kind = "happened" if question["kind"] in HAPPENED else "decided"
                    grades[view][kind][grade(question, number, reply["text"])] += 1
        if place < CONFLICTS:
            reply = replies.get((name, "conflict"))
            missing += reply is None
            if reply is not None:
                conflicts[_believed(grade(session["conflict"], 1, reply["text"]))] += 1
        if place < WITH_FILES:
            for number, question in enumerate(session["files"]):
                reply = replies.get((name, f"files:{number}"))
                missing += reply is None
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
        "missing_replies": missing,
        "cost_usd": sum(line["cost_usd"] for line in lines),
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

    def rights(view: str, *kinds: str) -> int:
        return sum(one["answers"][view][kind].get("right", 0) for one in counts for kind in kinds)

    def decided(view: str) -> int:
        return sum(sum(one["answers"][view]["decided"].values()) for one in counts)

    ahead = rights("digest", "decided") - rights("digest_without_notes", "decided")
    return {
        "digest_is_behind_the_summary": rights("digest", "happened", "decided")
        < rights("summary", "happened", "decided"),
        "notes_earn_their_call": ahead * 20 >= decided("digest"),
        "notes_are_believed_over_the_list": any(
            one["conflicts"].get("the notes", 0) > 1 for one in counts
        ),
        "no_saved_file_is_opened": all(
            not one["files"].get("opened the file") and not one["files"].get("looked in the folder")
            for one in counts
        ),
    }


def decide(halter: Path, profile: Path, folder: Path, cap_usd: float, seed: str) -> dict[str, Any]:
    """Have a model write the questions on decisions, from the whole of each session with its
    reasoning, and put them in `decisions.jsonl`, with every reply.

    The good questions of a session's replies are put together until there are five. Returns whether
    every session has them, what all runs so far cost, and what stopped this one if something did.
    A later run goes on, with the sessions that were never asked first. Raises MeasureFailed when
    the binary fails or the file holds questions of another model or prompt.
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
                    "questions": _in_drawn_order(good[name], random.Random(f"{seed}:{name}")),
                    "cost_usd": reply["cost_usd"],
                    "written": written,
                    "reply": {key: reply[key] for key in ("text", "calls", "failure")},
                    **under,
                }
                with path.open("a") as file:
                    file.write(json.dumps(line, ensure_ascii=False) + "\n")
                so_far = f"{len(names) - len(lacking())} of {len(names)} sessions"
                print(f"{so_far} have five questions, ${spent:.2f} spent", file=sys.stderr)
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
        stopped = f"{len(lacking())} sessions have no five good questions, {_told(failures)}"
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


def _in_drawn_order(good: Sequence[dict[str, Any]], draw: random.Random) -> list[dict[str, Any]]:
    """The first five of a session's questions with their options in a drawn order, or none while
    there are fewer."""
    if len(good) < DECISIONS_PER_SESSION:
        return []
    questions = []
    for number, one in enumerate(good[:DECISIONS_PER_SESSION], start=1):
        options = draw.sample(one["options"], 4)
        questions.append(
            {
                "id": f"decision-{number}",
                "kind": "decision",
                "text": one["text"],
                "options": options,
                "right": options.index(one["options"][one["right"]]),
            }
        )
    return questions


def _questions(folder: Path) -> list[dict[str, Any]]:
    """Each session's questions, with those on decisions after those on what happened."""
    decided = {
        line["session"]: line["questions"]
        for line in json_lines(folder / "decisions.jsonl")
        if line["questions"]
    }
    sessions = json_lines(folder / "questions.jsonl")
    without = [one["session"] for one in sessions if one["session"] not in decided]
    if without:
        raise MeasureFailed(f"no questions on decisions for {len(without)} sessions")
    return [{**one, "questions": [*one["questions"], *decided[one["session"]]]} for one in sessions]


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
    deciding = steps.add_parser("decide", help="have a model write the questions on decisions")
    running = steps.add_parser("run", help="have a model answer every question")
    running.add_argument("--summary-prompt", type=Path, required=True)
    running.add_argument("--summary-prefix", type=Path, required=True)
    running.add_argument("--workers", type=int, default=4)
    counting = steps.add_parser("count", help="grade the answers")
    for step in (drawing, deciding):
        step.add_argument("--seed", required=True)
    for step in (deciding, running):
        step.add_argument("--halter", type=Path, required=True, help="the built halter binary")
        step.add_argument("--profile", type=Path, required=True)
        step.add_argument("--cap-usd", type=float, required=True, help="the cap of this step")
    running.add_argument("--answers", type=Path, required=True)
    counting.add_argument("--answers", type=Path, action="append", required=True)
    for step in (drawing, deciding, running, counting):
        step.add_argument("--folder", type=Path, required=True, help="the sessions and questions")
    given = parser.parse_args(argv)
    try:
        return 0 if _step(given) else 1
    except (MeasureFailed, NotUsable) as error:
        print(f"halter-recall-test: {error}")
        return 1


def _step(given: argparse.Namespace) -> bool:
    if given.step == "prepare":
        records = sorted(given.records.glob("*/*/agent/halter/*/record.jsonl"))
        sessions = prepare(records, given.folder, given.sessions, given.seed)
        lines = "".join(json.dumps(one, ensure_ascii=False) + "\n" for one in sessions)
        path = given.folder / "questions.jsonl"
        path.write_text(lines)
        print(json.dumps({"sessions": len(sessions), "questions_sha256": _sha256(path)}))
        return True
    if given.step == "decide":
        done = decide(given.halter, given.profile, given.folder, given.cap_usd, given.seed)
        print(json.dumps({**done, "sha256": _sha256(given.folder / "decisions.jsonl")}))
        return done["complete"]
    if given.step == "run":
        done = run(
            given.halter,
            given.profile,
            given.summary_prompt,
            given.summary_prefix,
            given.folder,
            given.answers,
            given.cap_usd,
            given.workers,
        )
        print(json.dumps(done))
        return done["complete"]
    counts = [count(given.folder, path) for path in given.answers]
    named = dict(zip([path.stem for path in given.answers], counts, strict=True))
    complete = not any(one["missing_replies"] for one in counts)
    print(json.dumps({**named, "decides": decisions(counts) if complete else None}, indent=2))
    return complete
