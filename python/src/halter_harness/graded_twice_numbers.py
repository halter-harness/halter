"""Every number of a run graded twice that its task rows decide: what each arm gained between the
first "done" and the end, how far the grades can be trusted, and the decision.

The numbers depend on nothing but the rows and the settings, so a result can be worked out again
from its own rows.
"""

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from halter_harness.decision import Split
from halter_harness.judged_passes import UNEARNED
from halter_harness.paired_tasks import PairedTask, pass_rate
from halter_harness.result_numbers import difference_intervals, edges, per_benchmark_differences

ADDITION = "addition"
ALTERNATIVE = "alternative"
ARMS = (ADDITION, ALTERNATIVE)

# An addition makes every try dearer, so a gain it is kept for has to be worth that.
KEPT_GAIN_POINTS = 2.0
# A smaller gain on the development tasks is still worth the run on the held-out ones.
SCREEN_GAIN_POINTS = 1.0
# More than one differing grade in this many, on one saved state, and no difference means much.
DIFFERING_ONE_IN = 50
ROUNDED_TO = 9


@dataclass(frozen=True)
class GradedTwiceSettings:
    """What the numbers depend on besides the rows.

    `alternative_gain` is the alternative's gain from an earlier result, or None when the
    alternative ran in this one.
    """

    split: Split
    bootstrap_seed: int
    bootstrap_draws: int
    alternative_gain: float | None


def graded_twice_numbers(
    task_rows: Sequence[Mapping[str, Any]], settings: GradedTwiceSettings
) -> dict[str, Any]:
    """Return the fields of a graded-twice result that follow from its rows, by their names there.

    Raises ValueError when an arm has fewer than two tasks with a graded try, or when the
    alternative's gain is neither in the rows nor in the settings.
    """
    rows_of = {arm: [row for row in task_rows if row["arm"] == arm] for arm in ARMS}
    arms = {arm: _arm(rows, settings) for arm, rows in rows_of.items() if rows}
    if ADDITION not in arms:
        raise ValueError("no row belongs to the addition")
    if ALTERNATIVE in arms:
        alternative_gain = arms[ALTERNATIVE]["gain"]["estimate"]
    elif settings.alternative_gain is not None:
        alternative_gain = settings.alternative_gain
    else:
        raise ValueError("the alternative's gain is not known")
    return {
        "same_state": same_state(task_rows),
        "arms": arms,
        "decision": _decision(arms[ADDITION]["gain"], alternative_gain, settings.split),
    }


def same_state(task_rows: Sequence[Mapping[str, Any]]) -> dict[str, Any]:
    """Compare the two grades of each try's end.

    A patch was graded in the run and once more after it. A copy of a container was graded twice
    after the run, and where both of those grades are unlike the run's own, the grader needed
    something that a copy doesn't hold. The grades are compared as the grader gave them, since the
    judge says nothing about the grader.
    """
    graded = [one for row in task_rows for one in row["tries"] if "end_reward" in one]
    differing = [
        one["trial_name"]
        for one in graded
        if one.get("end_again_reward", one["live_reward"]) != one["end_reward"]
    ]
    unlike_live = [
        one["trial_name"]
        for one in graded
        if one.get("end_again_reward") == one["end_reward"] != one["live_reward"]
    ]
    return {
        "tries": len(graded),
        "differing": sorted(differing),
        "copies_unlike_live": sorted(unlike_live),
    }


def grades_differ_too_often(compared: Mapping[str, Any]) -> bool:
    """Whether the grades of one state differ on more than 1 try in 50."""
    return len(compared["differing"]) * DIFFERING_ONE_IN > compared["tries"]


def _arm(rows: Sequence[Mapping[str, Any]], settings: GradedTwiceSettings) -> dict[str, Any]:
    """What one arm's tries were worth at the first "done" and at the end."""
    tries = [one for row in rows for one in row["tries"]]
    graded = [one for one in tries if "end_reward" in one]
    tasks = [task for task in map(_first_and_end, rows) if task.is_scored()]
    if len(tasks) < 2:
        raise ValueError(f"a gain needs two tasks with a graded try, not {len(tasks)}")
    paired_t, bootstrap = difference_intervals(
        tasks, settings.bootstrap_draws, settings.bootstrap_seed
    )
    first_usd = math.fsum(one["first_cost_usd"] for one in graded)
    end_usd = math.fsum(one["end_cost_usd"] for one in graded)
    return {
        "tries": len(tries),
        "lost": len(tries) - len(graded),
        "tasks": len(tasks),
        "first_percent": 100 * math.fsum(pass_rate(t.baseline) for t in tasks) / len(tasks),
        "end_percent": 100 * math.fsum(pass_rate(t.candidate) for t in tasks) / len(tasks),
        "gain": {
            "estimate": paired_t.estimate,
            "paired_t": edges(paired_t),
            "bootstrap": edges(bootstrap),
            "per_benchmark": per_benchmark_differences(tasks),
        },
        "changed": sum(one["changed"] for one in graded),
        "fixed": _turned(graded, first=0, end=1),
        "broken": _turned(graded, first=1, end=0),
        "cost": {
            "first_usd": first_usd,
            "end_usd": end_usd,
            "extra_percent": 100 * (end_usd / first_usd - 1) if first_usd else None,
        },
    }


def _first_and_end(row: Mapping[str, Any]) -> PairedTask:
    """One task of an arm as a pair: its work at the first "done", then the same tries' ends."""
    graded = [one for one in row["tries"] if "end_reward" in one]
    return PairedTask(
        benchmark=row["benchmark"],
        task=row["task"],
        project=row["project"],
        baseline=tuple({"reward": _counted(one, "first_reward")} for one in graded),
        candidate=tuple({"reward": _counted(one, "end_reward")} for one in graded),
    )


def _turned(graded: Sequence[Mapping[str, Any]], first: int, end: int) -> list[str]:
    """Name the tries that got the grade `first` at the first "done" and `end` at the end."""
    return sorted(
        one["trial_name"]
        for one in graded
        if (_counted(one, "first_reward"), _counted(one, "end_reward")) == (first, end)
    )


def _counted(one: Mapping[str, Any], grade: str) -> int:
    """A try's grade as it counts: a pass the judge found unearned is a fail at both points."""
    return 0 if one.get("judge_verdict") == UNEARNED else one[grade]


def _decision(gain: Mapping[str, Any], alternative_gain: float, split: Split) -> dict[str, Any]:
    """Apply the marks of the split the run used.

    On held-out tasks an addition is kept when both ranges lie above zero, the gain is 2 points or
    more and the alternative gained less. On development tasks 1 point and the last mark send it on.
    """
    # Thirds of a point add up with a rounding error, which must not decide a tie.
    points = round(gain["estimate"], ROUNDED_TO)
    beats_alternative = points > round(alternative_gain, ROUNDED_TO)
    ranges_above_zero = gain["paired_t"]["lower"] > 0 and gain["bootstrap"]["lower"] > 0
    match split:
        case Split.HELD_OUT:
            big_enough = points >= KEPT_GAIN_POINTS
            passed = ranges_above_zero and big_enough and beats_alternative
            outcome = "keep" if passed else "not-kept"
        case Split.DEV:
            big_enough = points >= SCREEN_GAIN_POINTS
            outcome = "goes-on" if big_enough and beats_alternative else "stops"
    return {
        "outcome": outcome,
        "ranges_above_zero": ranges_above_zero,
        "big_enough": big_enough,
        "beats_alternative": beats_alternative,
        "alternative_gain": alternative_gain,
    }
