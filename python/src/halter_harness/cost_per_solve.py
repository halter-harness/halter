"""Cost per solved try, and the bootstrap interval of its difference between two arms.

An arm's cost per solve is its cost over graded tries divided by the number of those tries that
passed. Lost tries are left out of both. An arm that solved nothing has a cost per solve higher
than any number, written here as infinity.
"""

import math
from collections.abc import Sequence

from halter_harness.interval import Interval
from halter_harness.paired_tasks import Arm, PairedTask, Try, by_project
from halter_harness.project_bootstrap import percentile_interval, project_draws


def cost_per_solve(tries: Sequence[Try]) -> float:
    """Return the cost of the graded tries over the number that passed, or infinity for none.

    A try without a cost counts as costing nothing. Only a try with no token counts lacks one, and
    the card counts those tries.
    """
    cost, solved = _graded_cost_and_solved(tries)
    return cost / solved if solved else math.inf


def cost_per_solve_difference(
    tasks: Sequence[PairedTask], draws: int, seed: int, level_percent: int
) -> Interval:
    """Return the candidate's cost per solve minus the baseline's, with its bootstrap interval.

    Each draw picks whole projects with replacement and uses the same picks for both arms. A
    difference is +infinity when the candidate solved nothing, including when neither arm did,
    and -infinity when only the baseline solved nothing, so a draw with no solves never counts in
    the candidate's favour. Raises ValueError for no tasks or draws below 1.
    """
    if not tasks:
        raise ValueError("a cost per solve difference needs at least one task")
    projects = by_project(tasks)
    # Each project's cost and solves for each arm, worked out once and summed for every draw.
    baseline = [_project_cost_and_solved(group, Arm.BASELINE) for group in projects]
    candidate = [_project_cost_and_solved(group, Arm.CANDIDATE) for group in projects]
    every_project = range(len(projects))
    estimate = _difference(baseline, candidate, every_project)
    differences = [
        _difference(baseline, candidate, picked)
        for picked in project_draws(len(projects), draws, seed)
    ]
    return percentile_interval(estimate, differences, level_percent)


def _difference(
    baseline: Sequence[tuple[float, int]],
    candidate: Sequence[tuple[float, int]],
    picked: Sequence[int],
) -> float:
    """Return the candidate's cost per solve minus the baseline's over the picked projects."""
    candidate_cost = math.fsum(candidate[position][0] for position in picked)
    candidate_solved = sum(candidate[position][1] for position in picked)
    baseline_cost = math.fsum(baseline[position][0] for position in picked)
    baseline_solved = sum(baseline[position][1] for position in picked)
    if candidate_solved == 0:
        return math.inf
    if baseline_solved == 0:
        return -math.inf
    return candidate_cost / candidate_solved - baseline_cost / baseline_solved


def _project_cost_and_solved(group: Sequence[PairedTask], arm: Arm) -> tuple[float, int]:
    """Return one arm's cost over graded tries and its solved count across a project's tasks."""
    return _graded_cost_and_solved([one_try for task in group for one_try in task.tries(arm)])


def _graded_cost_and_solved(tries: Sequence[Try]) -> tuple[float, int]:
    """Return the summed cost of the graded tries and how many of them passed."""
    graded = [one_try for one_try in tries if "reward" in one_try]
    cost = math.fsum(one_try.get("cost_usd", 0.0) for one_try in graded)
    return cost, sum(one_try["reward"] for one_try in graded)
