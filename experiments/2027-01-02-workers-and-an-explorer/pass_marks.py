"""What the tries have to show, as the plan fixed it before the run."""

import math
from collections.abc import Sequence
from statistics import fmean, variance
from typing import Any

from halter_harness.student_t import t_interval, t_percentile
from port_tries import BETTER, ONE, WORKERS
from question_sessions import ALONE, EXPLORER

Outcome = dict[str, Any]

# The workers have to need less than this share of a single agent's time.
MOST_OF_THE_TIME = 0.75
MOST_OF_THE_COST = 2.0
FEWEST_PORT_TRIES = 3
# With an explorer, this much of all questions may be lost, and the compactions have to halve.
MOST_LOST_ANSWERS = 0.10
MOST_OF_THE_COMPACTIONS = 0.5
FEWEST_SESSIONS = 4
# A session that compacts less often than this was not long enough to say anything.
FEWEST_COMPACTIONS = 3


def highest_ratio(ours: Sequence[float], theirs: Sequence[float]) -> float:
    """The upper edge of the 90% interval of how long `ours` takes as a share of `theirs`, by the
    logarithms of the times and Student's t with one spread for both."""
    mine, other = [math.log(time) for time in ours], [math.log(time) for time in theirs]
    freedom = len(mine) + len(other) - 2
    squares = (len(mine) - 1) * variance(mine) + (len(other) - 1) * variance(other)
    error = math.sqrt(squares / freedom * (1 / len(mine) + 1 / len(other)))
    return math.exp(fmean(mine) - fmean(other) + t_percentile(0.95, freedom) * error)


def judge_ports(tries: dict[str, list[Outcome]]) -> Outcome:
    """Whether the workers of one model earn their place, given the outcomes of each way."""
    table = {
        way: {
            "tries": len(done),
            "passed": sum(one["passed"] for one in done),
            "minutes": [round(one["seconds"] / 60, 1) for one in done],
            "cost_usd": fmean(one["cost_usd"] for one in done) if done else None,
        }
        for way, done in tries.items()
    }
    if any(len(done) < FEWEST_PORT_TRIES for done in tries.values()):
        return {
            "passes": None,
            "why": ["too few tries came to their end"],
            "ways": table,
        }
    workers, missed = table[WORKERS], []
    if workers["passed"] < workers["tries"] - 1:
        missed.append("more than one try of the workers failed the check")
    for way in (ONE, BETTER):
        single = table[way]
        if workers["passed"] / workers["tries"] < single["passed"] / single["tries"]:
            missed.append(f"the workers passed the check less often than {way}")
        times = [[one["seconds"] for one in tries[name]] for name in (WORKERS, way)]
        single["workers_need_at_most"] = highest_ratio(*times)
        if single["workers_need_at_most"] > MOST_OF_THE_TIME:
            missed.append(f"a quarter less time than {way} is not shown")
        if workers["cost_usd"] > MOST_OF_THE_COST * single["cost_usd"]:
            missed.append(f"the workers cost more than twice as much as {way}")
    return {"passes": not missed, "why": missed, "ways": table}


def judge_questions(tries: dict[str, list[Outcome]]) -> Outcome:
    """Whether the order to ask an explorer pays for one model, given the sessions of each way."""
    table = {
        way: {
            "sessions": len(done),
            "right": sum(one["right"] for one in done),
            "asked": sum(one["asked"] for one in done),
            "compactions": [one["compactions"] for one in done],
            "minutes": [round(one["seconds"] / 60, 1) for one in done],
            "read_characters": fmean(one["read_characters"] for one in done) if done else None,
            "cost_usd": fmean(one["cost_usd"] for one in done) if done else None,
            "questions_with_an_explorer": sum(
                answer.get("explorers", 0) > 0 for one in done for answer in one["answers"]
            ),
        }
        for way, done in tries.items()
    }
    if any(len(done) < FEWEST_SESSIONS for done in tries.values()):
        return {
            "passes": None,
            "why": ["too few sessions came to their end"],
            "ways": table,
        }
    compactions = {way: fmean(one["compactions"]) for way, one in table.items()}
    if compactions[ALONE] < FEWEST_COMPACTIONS:
        return {
            "passes": None,
            "why": ["the sessions were not long enough"],
            "ways": table,
        }
    shares = {way: _right_by_question(done) for way, done in tries.items()}
    gains = [shares[EXPLORER][name] - shares[ALONE][name] for name in shares[ALONE]]
    gain = t_interval(gains, 90)
    slowest = highest_ratio(*([one["seconds"] for one in tries[way]] for way in (EXPLORER, ALONE)))
    missed = []
    if gain.low < -MOST_LOST_ANSWERS:
        missed.append("as many right answers, to 10 points, are not shown")
    halved = compactions[EXPLORER] <= MOST_OF_THE_COMPACTIONS * compactions[ALONE]
    if not halved and slowest >= 1:
        missed.append("neither half the compactions nor less time")
    return {
        "passes": not missed,
        "why": missed,
        "more_right": {"estimate": gain.estimate, "low": gain.low, "high": gain.high},
        "explorer_needs_at_most": slowest,
        "ways": table,
    }


def _right_by_question(sessions: list[Outcome]) -> dict[str, float]:
    names = [answer["question"] for answer in sessions[0]["answers"]]
    return {
        name: fmean(
            answer["right"]
            for one in sessions
            for answer in one["answers"]
            if answer["question"] == name
        )
        for name in names
    }
