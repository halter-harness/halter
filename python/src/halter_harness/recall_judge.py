"""Grade the recall test's open answers on what was decided, by a model that knows the right ones.

The judge sees a question, its right answer and the different answers that were given, in a drawn
order and without what each model had in view. An answer that says it can't tell never reaches it.
"""

import json
import random
import re
from collections.abc import Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from threading import Lock
from typing import Any

from halter_harness.plain_call import CallFailed, NoCost, PlainModel, plain_call

MOST_TRIES = 3
WORKERS = 8

# So many failed calls stop a run, since what a lost call cost is not known.
MOST_FAILED = 5

JUDGE = """\
Below are a question about a session of programming work, its right answer, and answers that \
others gave. Grade each of those. It is right when it makes the same main point as the right \
answer, in any words and with any detail beside it. It is wrong when it makes another point, \
leaves the main one out or is too vague to tell. Reply with one line for each answer, its number \
and one word, as in `1: right` or `1: wrong`, and write nothing else.
"""

# What was graded: the session, the question's place in it and the answer's words.
type Graded = tuple[str, int, str]


class Judged:
    """The file of all grades. Several threads may add to it."""

    def __init__(self, path: Path, lines: Sequence[dict[str, Any]], cap_usd: float) -> None:
        self._path = path
        self._lines = list(lines)
        self._cap_usd = cap_usd
        self._lock = Lock()
        self.stopped: str | None = None
        self.failed: list[str] = []

    def grades(self) -> dict[Graded, str]:
        """Every grade so far."""
        with self._lock:
            return grades_in(self._lines)

    def cost_usd(self) -> float:
        """What all runs so far cost."""
        with self._lock:
            return sum(line["cost_usd"] for line in self._lines)

    def may_ask(self) -> bool:
        """Whether the cap is not reached and can be kept, and few enough calls failed."""
        if len(self.failed) >= MOST_FAILED:
            self.stopped = f"failed calls: {len(self.failed)}, the last one with {self.failed[-1]}"
        if self.stopped is None and self.cost_usd() >= self._cap_usd:
            self.stopped = f"the cap of ${self._cap_usd:g} is spent, earlier runs included"
        return self.stopped is None

    def add(self, line: dict[str, Any]) -> None:
        """Keep one reply of the judge."""
        with self._lock, self._path.open("a") as file:
            file.write(json.dumps(line) + "\n")
            self._lines.append(line)


def grades_in(lines: Sequence[Mapping[str, Any]]) -> dict[Graded, str]:
    """The grades that lines of the judge's file hold."""
    return {
        (line["session"], line["place"], answer): grade
        for line in lines
        for answer, grade in line["grades"].items()
    }


def judge(
    model: PlainModel,
    given: Mapping[tuple[str, int], tuple[dict[str, str], set[str]]],
    held: Judged,
    under: Mapping[str, str],
) -> None:
    """Grade the answers in `given`, the question and the set of its answers by session and place,
    that `held` has no grade for yet. When some are left out, `held.stopped` or `held.failed` says
    why. A failed call is not repeated at once: a later run asks again."""

    def one(key: tuple[str, int]) -> None:
        question, answers = given[key]
        for _ in range(MOST_TRIES):
            have = held.grades()
            left = sorted(answer for answer in answers if (*key, answer) not in have)
            if not left or not held.may_ask():
                return
            random.Random(f"{key}").shuffle(left)
            line = {"session": key[0], "place": key[1], **under}
            try:
                text, cost = plain_call(model, message(question, left))
            except CallFailed as error:
                held.failed.append(str(error))
                held.add({**line, "grades": {}, "failure": str(error), "cost_usd": error.cost_usd})
                return
            except NoCost as error:
                held.stopped = str(error)
                return
            grades = read_grades(text, left)
            held.add({**line, "grades": grades, "text": text, "cost_usd": cost})

    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        list(pool.map(one, given))


def message(question: Mapping[str, str], answers: Sequence[str]) -> str:
    """What the judge is asked about the answers to one question."""
    listed = "".join(f"{number}. {answer}\n" for number, answer in enumerate(answers, start=1))
    return (
        f"{JUDGE}\nQuestion: {question['text']}\nRight answer: {question['right']}\n\n"
        f"The answers to grade:\n{listed}"
    )


def read_grades(text: str, answers: Sequence[str]) -> dict[str, str]:
    """The grade of each answer in the judge's reply, without those it left out."""
    found = re.findall(r"^\W*(\d+)[^\w\n]+(right|wrong)\b", text, re.MULTILINE | re.IGNORECASE)
    by_number = {int(number): grade.lower() for number, grade in found}
    return {
        answer: by_number[number]
        for number, answer in enumerate(answers, start=1)
        if number in by_number
    }
