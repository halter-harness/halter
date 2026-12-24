"""How often a model guesses the recall test's questions on decisions right without any session.

`guess` puts every written question to each model with nothing to go by, in several rounds. All
rounds but the last choose, for each session, the questions that are guessed right least often, and
the last one measures how often those are. It writes the chosen ones to `decisions.jsonl`, which the
recall test reads. A second run with the same file goes on where the first one stopped.
"""

import argparse
import json
import os
import random
import sys
import threading
import tomllib
import urllib.error
import urllib.request
from collections import Counter, defaultdict
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from halter_harness.recall_answers import (
    DECISIONS_PER_SESSION,
    LETTERS,
    MOST_TRIES,
    MeasureFailed,
    grade,
    groups,
)

ROUNDS = 3
WORKERS = 8
TIMEOUT_SECONDS = 600

GUESS = """\
These questions are about a session of programming work that you can't see. Pick the option that \
seems likeliest for each, and pick one even when you can't tell. Answer each on a line of its own \
with its number and one letter, as in `1: B`, and write nothing else.
"""

type Written = dict[str, list[dict[str, Any]]]


class Guesses:
    """The file of all guesses. Several threads may add to it."""

    def __init__(self, path: Path, cap_usd: float) -> None:
        self._path = path
        self._cap_usd = cap_usd
        self._lock = threading.Lock()
        self.failed: list[str] = []
        self.lines: list[dict[str, Any]] = []
        if path.exists():
            self.lines = [json.loads(line) for line in path.read_text().splitlines()]

    def spent(self) -> float:
        """What all runs so far cost."""
        return sum(line["cost_usd"] for line in self.lines)

    def may_ask(self, key: dict[str, Any]) -> bool:
        """Whether `key` has no whole answer yet, may be asked again, and the cap is not reached."""
        with self._lock:
            earlier = [line for line in self.lines if key.items() <= line.items()]
            answered = any(None not in line["right"] for line in earlier)
            return not answered and len(earlier) < MOST_TRIES and self.spent() < self._cap_usd

    def add(self, line: dict[str, Any]) -> None:
        """Keep one reply, whatever it holds."""
        with self._lock, self._path.open("a") as file:
            file.write(json.dumps(line) + "\n")
            self.lines.append(line)


def guess(written: Written, profiles: Sequence[Path], path: Path, cap_usd: float) -> Guesses:
    """Put every question to every model `ROUNDS` times, its options in another order each time.

    A failed call is left for a later run, and `Guesses.failed` says how many there were.
    """
    held = Guesses(path, cap_usd)

    def one(asked: tuple[Path, int, str, int]) -> None:
        profile, turn, session, group = asked
        model = tomllib.loads(profile.read_text())
        key = {"model": model["model"]["id"], "round": turn, "session": session, "group": group}
        places = groups(list(range(len(written[session]))))[group]
        questions = [
            shuffled(written[session][place], random.Random(f"{turn}:{session}:{place}"))
            for place in places
        ]
        while held.may_ask(key):
            try:
                text, cost = reply_of(model, message(questions))
            except MeasureFailed as error:
                held.failed.append(str(error))
                return
            grades = [grade(question, at, text) for at, question in enumerate(questions, start=1)]
            right = [None if one == "no_answer" else one == "right" for one in grades]
            held.add({**key, "places": places, "right": right, "text": text, "cost_usd": cost})

    asked = [
        (profile, turn, session, group)
        for turn in range(ROUNDS)
        for profile in profiles
        for session, questions in written.items()
        for group in range(len(groups(questions)))
    ]
    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        list(pool.map(one, asked))
    return held


def shuffled(question: dict[str, Any], draw: random.Random) -> dict[str, Any]:
    """The question with its options in a drawn order."""
    options = draw.sample(question["options"], len(question["options"]))
    right = options.index(question["options"][question["right"]])
    return {**question, "options": options, "right": right}


def message(questions: Sequence[dict[str, Any]]) -> str:
    """The message that puts `questions`, numbered from 1."""
    parts = [GUESS]
    for number, question in enumerate(questions, start=1):
        options = "".join(
            f"{letter}) {option}\n"
            for letter, option in zip(LETTERS, question["options"], strict=False)
        )
        parts.append(f"{number}. {question['text']}\n{options}")
    return "\n".join(parts)


def reply_of(profile: dict[str, Any], text: str) -> tuple[str, float]:
    """A model's reply and its cost with no cache counted. A failure never names the key."""
    model, price = profile["model"], profile["price_usd_per_million_tokens"]
    key = os.environ.get(model["api_key_env"])
    if not key:
        raise MeasureFailed(f"{model['api_key_env']} is not set")
    request = urllib.request.Request(
        f"{model['base_url']}/chat/completions",
        json.dumps(
            {"model": model["id"], "messages": [{"role": "user", "content": text}]}
        ).encode(),
        {"authorization": f"Bearer {key}", "content-type": "application/json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as response:
            answer = json.load(response)
        used = answer["usage"]
        cost = used["prompt_tokens"] * price["input"] + used["completion_tokens"] * price["output"]
        return answer["choices"][0]["message"]["content"] or "", cost / 1e6
    except urllib.error.HTTPError as error:
        raise MeasureFailed(f"{model['id']}: status {error.code}") from None
    except (OSError, ValueError, LookupError) as error:
        raise MeasureFailed(f"{model['id']}: {type(error).__name__}") from None


def chosen(written: Written, lines: Sequence[dict[str, Any]]) -> dict[str, list[int]]:
    """The places of each session's five questions that are guessed right least often before the last
    round. Between equals, the one whose right option stands out least by its length goes first."""
    counted = rates([line for line in lines if line["round"] < ROUNDS - 1])
    return {
        session: sorted(
            sorted(
                range(len(questions)),
                key=lambda place: (counted.get((session, place), 0.0), lead(questions[place])),
            )[:DECISIONS_PER_SESSION]
        )
        for session, questions in written.items()
    }


def lead(question: dict[str, Any]) -> float:
    """The length of the right option over that of the longest wrong one."""
    lengths = [len(option) for option in question["options"]]
    right = lengths.pop(question["right"])
    return right / max(1, *lengths)


def rates(lines: Sequence[dict[str, Any]]) -> dict[tuple[str, int], float]:
    """The share of right guesses for each question. An answer that is missing is not counted."""
    counts: dict[tuple[str, int], Counter[bool]] = defaultdict(Counter)
    for line in lines:
        for place, right in zip(line["places"], line["right"], strict=True):
            if right is not None:
                counts[(line["session"], place)][right] += 1
    return {place: count[True] / count.total() for place, count in counts.items()}


def floors(written: Written, lines: Sequence[dict[str, Any]], places: dict[str, list[int]]) -> Any:
    """How often each model guesses right in the last round, among all questions and the chosen."""
    last = [line for line in lines if line["round"] == ROUNDS - 1]
    shares = {}
    for model in sorted({line["model"] for line in last}):
        counted = rates([line for line in last if line["model"] == model])
        picked = [share for (name, place), share in counted.items() if place in places[name]]
        shares[model] = {
            "all": {"asked": len(counted), "right": sum(counted.values())},
            "chosen": {"asked": len(picked), "right": sum(picked)},
        }
    leads = [lead(written[name][place]) > 1 for name, kept in places.items() for place in kept]
    return {"guessed_right": shares, "right_option_is_longest": sum(leads)}


def main(argv: Sequence[str] | None = None) -> int:
    """Guess, choose and measure from the command line. Returns 1 when not every guess is there."""
    parser = argparse.ArgumentParser(prog="halter-recall-guesses", description=__doc__)
    parser.add_argument("--written", type=Path, required=True, help="the lines `decide` wrote")
    parser.add_argument("--profile", type=Path, action="append", required=True)
    parser.add_argument("--guesses", type=Path, required=True, help="the file for every guess")
    parser.add_argument("--chosen", type=Path, required=True, help="the file for the chosen ones")
    parser.add_argument("--cap-usd", type=float, required=True)
    parser.add_argument("--seed", required=True)
    given = parser.parse_args(argv)
    written: Written = defaultdict(list)
    for line in given.written.read_text().splitlines():
        written[json.loads(line)["session"]].extend(json.loads(line)["written"])
    held = guess(written, given.profile, given.guesses, given.cap_usd)
    expected = ROUNDS * len(given.profile) * sum(len(groups(one)) for one in written.values())
    asked = {(one["model"], one["round"], one["session"], one["group"]) for one in held.lines}
    if len(asked) < expected:
        why = f"the cap of ${given.cap_usd:g} is spent"
        if held.failed:
            why = f"{len(held.failed)} calls failed, the last one with {held.failed[-1]}"
        print(f"halter-recall-guesses: {len(asked)} of {expected} asked, {why}")
        return 1
    places = chosen(written, held.lines)
    with given.chosen.open("w") as file:
        for session, kept in places.items():
            questions = [
                {
                    "id": f"decision-{number}",
                    "kind": "decision",
                    **shuffled(
                        written[session][place], random.Random(f"{given.seed}:{session}:{place}")
                    ),
                }
                for number, place in enumerate(kept, start=1)
            ]
            line = {"session": session, "places": kept, "questions": questions}
            file.write(json.dumps(line) + "\n")
    print(json.dumps({**floors(written, held.lines, places), "cost_usd": held.spent()}, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
