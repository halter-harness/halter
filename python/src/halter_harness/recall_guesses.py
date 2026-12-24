"""How often a model guesses the recall test's questions on decisions right without any session.

`guess` puts every written question to each model with nothing to go by, in several rounds. All
rounds but the last choose, for each session, the questions that are guessed right least often, and
the last one measures how often those are. It writes the chosen ones to `decisions.jsonl`, which the
recall test reads. A second run with the same file goes on where the first one stopped.
"""

import argparse
import http.client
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
    json_lines,
    sha256_of,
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

# A group of questions put to a model: its id, the round, the session and the group's number.
type Key = tuple[str, int, str, int]


class CallFailed(Exception):
    """A model gave no reply."""


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """Follows no redirect, since the key would go to the host it names."""

    def redirect_request(self, *args: Any) -> None:
        """Nothing to follow, which leaves the redirect as a failed call."""


class Guesses:
    """The file of all guesses. Several threads may add to it."""

    def __init__(self, path: Path, made_under: dict[str, str], cap_usd: float) -> None:
        self._path = path
        self._made_under = made_under
        self._cap_usd = cap_usd
        self._lock = threading.Lock()
        self.failed: list[str] = []
        self.unpriced: str | None = None
        self.lines = json_lines(path) if path.exists() else []
        if any({key: line.get(key) for key in made_under} != made_under for line in self.lines):
            raise MeasureFailed(f"{path}: earlier guesses were at other questions or by others")

    def spent(self) -> float:
        """What all runs so far cost."""
        return sum(line["cost_usd"] for line in self.lines)

    def may_ask(self, key: Key) -> bool:
        """Whether nothing stands for `key` yet, and the cap is not reached and can be kept."""
        with self._lock:
            under_cap = self.unpriced is None and self.spent() < self._cap_usd
            return under_cap and key not in standing(self.lines)

    def add(self, line: dict[str, Any]) -> None:
        """Keep one reply, whatever it holds."""
        with self._lock, self._path.open("a") as file:
            file.write(json.dumps({**line, **self._made_under}) + "\n")
            self.lines.append(line)


def standing(lines: Sequence[dict[str, Any]]) -> dict[Key, dict[str, Any]]:
    """The reply that counts for each group: the first that answers every question, or the last of
    `MOST_TRIES` that don't."""
    stands: dict[Key, dict[str, Any]] = {}
    tries: Counter[Key] = Counter()
    for line in lines:
        key = (line["model"], line["round"], line["session"], line["group"])
        tries[key] += 1
        if key not in stands and (None not in line["right"] or tries[key] == MOST_TRIES):
            stands[key] = line
    return stands


def guess(written: Written, profiles: Sequence[Path], held: Guesses) -> int:
    """Put every question to every model `ROUNDS` times, its options in another order each time.

    Returns how many groups of questions there are to ask about. A failed call is left for a later
    run, and `held.failed` names it. Raises MeasureFailed when a reply has no cost, since the cap
    could not be kept.
    """

    def one(asked: tuple[dict[str, Any], Key]) -> None:
        profile, key = asked
        model, turn, session, group = key
        places = groups(list(range(len(written[session]))))[group]
        questions = [
            shuffled(written[session][place], random.Random(f"{turn}:{session}:{place}"))
            for place in places
        ]
        while held.may_ask(key):
            try:
                text, cost = reply_of(profile, message(questions))
            except CallFailed as error:
                held.failed.append(str(error))
                return
            except MeasureFailed as error:
                held.unpriced = str(error)
                return
            grades = [grade(question, at, text) for at, question in enumerate(questions, start=1)]
            line = {"model": model, "round": turn, "session": session, "group": group}
            right = [None if one == "no_answer" else one == "right" for one in grades]
            held.add({**line, "places": places, "right": right, "text": text, "cost_usd": cost})

    models = [tomllib.loads(profile.read_text()) for profile in profiles]
    asked = [
        (profile, (profile["model"]["id"], turn, session, group))
        for turn in range(ROUNDS)
        for profile in models
        for session, questions in written.items()
        for group in range(len(groups(questions)))
    ]
    with ThreadPoolExecutor(max_workers=WORKERS) as pool:
        list(pool.map(one, asked))
    if held.unpriced:
        raise MeasureFailed(held.unpriced)
    return len(asked)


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
    """A model's reply and its cost with no cache counted.

    Raises CallFailed when none came, without naming the key, and MeasureFailed when it has no cost.
    """
    model, price = profile["model"], profile["price_usd_per_million_tokens"]
    key = os.environ.get(model["api_key_env"])
    if not key:
        raise CallFailed(f"{model['api_key_env']} is not set")
    request = urllib.request.Request(
        f"{model['base_url']}/chat/completions",
        json.dumps(
            {"model": model["id"], "messages": [{"role": "user", "content": text}]}
        ).encode(),
        {"authorization": f"Bearer {key}", "content-type": "application/json"},
    )
    try:
        opener = urllib.request.build_opener(NoRedirect)
        with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
            answer = json.load(response)
    except urllib.error.HTTPError as error:
        raise CallFailed(f"{model['id']}: status {error.code}") from None
    except (OSError, ValueError, http.client.HTTPException) as error:
        raise CallFailed(f"{model['id']}: {type(error).__name__}") from None
    match answer:
        case {"usage": {"prompt_tokens": int(sent), "completion_tokens": int(got)}}:
            cost = (sent * price["input"] + got * price["output"]) / 1e6
        case _:
            raise MeasureFailed(f"{model['id']}: a reply with no usage, so the cap can't be kept")
    match answer:
        case {"choices": [{"message": {"content": str(said)}}, *_]}:
            return said, cost
        case _:
            return "", cost


def chosen(written: Written, lines: Sequence[dict[str, Any]]) -> dict[str, list[int]]:
    """The places of each session's five questions that are guessed right least often, with the last
    round left out. Of equals, the one whose right option is least long for its question wins."""
    counted = rates([line for line in lines if line["round"] < ROUNDS - 1])
    unknown = sum(len(questions) for questions in written.values()) - len(counted)
    if unknown:
        raise MeasureFailed(f"{unknown} questions have no guess to choose by")
    return {
        session: sorted(
            sorted(
                range(len(questions)),
                key=lambda place: (counted[(session, place)], lead(questions[place])),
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
    try:
        return _guess_and_choose(given)
    except MeasureFailed as error:
        print(f"halter-recall-guesses: {error}")
        return 1


def _guess_and_choose(given: argparse.Namespace) -> int:
    if given.chosen.exists():
        raise MeasureFailed(f"{given.chosen} is there already, and nothing is written over it")
    written: Written = defaultdict(list)
    for line in json_lines(given.written):
        written[line["session"]].extend(line["written"])
    few = [session for session, one in written.items() if len(one) < DECISIONS_PER_SESSION]
    if few:
        raise MeasureFailed(
            f"{len(few)} sessions have fewer than {DECISIONS_PER_SESSION} questions"
        )
    under = {
        "written_sha256": sha256_of(given.written.read_bytes()),
        "profiles_sha256": sha256_of(b"".join(profile.read_bytes() for profile in given.profile)),
        "guess_sha256": sha256_of(GUESS.encode()),
    }
    held = Guesses(given.guesses, under, given.cap_usd)
    expected = guess(written, given.profile, held)
    stands = list(standing(held.lines).values())
    if len(stands) < expected:
        why = f"the cap of ${given.cap_usd:g} is spent"
        if held.failed:
            why = f"{len(held.failed)} calls failed, the last one with {held.failed[-1]}"
        raise MeasureFailed(f"{len(stands)} of {expected} groups are guessed, {why}")
    places = chosen(written, stands)
    lines = []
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
        lines.append(json.dumps({"session": session, "places": kept, "questions": questions}))
    given.chosen.write_text("".join(f"{line}\n" for line in lines))
    print(json.dumps({**floors(written, stands, places), "cost_usd": held.spent()}, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
