"""The bootstrap interval that redraws whole projects, so tasks that share material stay together.

A project is a group of tasks: the tasks of one open-source project, or one Terminal-Bench task
family, or a single task. Each draw picks as many projects as there are, with replacement, and
takes the mean over every task of the picked projects.
"""

import math
import random
from collections.abc import Iterator, Sequence

from halter_harness.interval import Interval
from halter_harness.seeded_random import random_index


def project_draws(project_count: int, draws: int, seed: int) -> Iterator[list[int]]:
    """Yield `draws` lists of project positions, each `project_count` long, picked with replacement.

    The same count, draws and seed give the same lists on any Python version. Raises ValueError
    when either count is below 1.
    """
    if project_count < 1:
        raise ValueError(f"a bootstrap needs at least one project, not {project_count}")
    if draws < 1:
        raise ValueError(f"a bootstrap needs at least one draw, not {draws}")
    generator = random.Random(seed)
    for _ in range(draws):
        yield [random_index(generator, project_count) for _ in range(project_count)]


def percentile_interval(estimate: float, draws: Sequence[float], level_percent: int) -> Interval:
    """Return the estimate with the two percentiles of the draws that hold `level_percent` between.

    A percentile at share q of n sorted draws is the draw at rank ceil(q * n), counted from 1,
    with nothing worked out between two draws. The ranks are found in whole numbers, so no
    rounding of q can move them. Raises ValueError for no draws or a level outside 1 to 99.
    """
    if not draws:
        raise ValueError("a percentile needs at least one draw")
    if not 0 < level_percent < 100:
        raise ValueError(f"the level must be a percentage from 1 to 99, not {level_percent}")
    ordered = sorted(draws)
    count = len(ordered)
    # At least one draw and a level of at most 99 put both ranks from 1 to the count.
    low_rank = _ceiling_division(count * (100 - level_percent), 200)
    high_rank = _ceiling_division(count * (100 + level_percent), 200)
    return Interval(estimate=estimate, low=ordered[low_rank - 1], high=ordered[high_rank - 1])


def bootstrap_mean_interval(
    projects: Sequence[Sequence[float]], draws: int, seed: int, level_percent: int
) -> Interval:
    """Return the mean over every task with its project bootstrap interval at the given level.

    `projects` holds one sequence of task values per project. Every task weighs the same, so a
    project of three tasks counts three times as much as a project of one. Raises ValueError when
    there is no project, a project has no task, or the draws or level are out of range.
    """
    means = bootstrap_means(projects, draws, seed)
    # The same total as the t interval's mean, since fsum's total does not depend on the order.
    estimate = math.fsum(value for tasks in projects for value in tasks) / sum(map(len, projects))
    return percentile_interval(estimate, means, level_percent)


def bootstrap_means(projects: Sequence[Sequence[float]], draws: int, seed: int) -> list[float]:
    """Return the mean over every task of the picked projects, for each of `draws` draws.

    Raises ValueError when there is no project, a project has no task, or draws is below 1.
    """
    if not projects:
        raise ValueError("a bootstrap needs at least one project")
    if any(not tasks for tasks in projects):
        raise ValueError("every project in a bootstrap needs at least one task")
    sums = [math.fsum(tasks) for tasks in projects]
    sizes = [len(tasks) for tasks in projects]
    return [
        math.fsum(sums[position] for position in picked)
        / sum(sizes[position] for position in picked)
        for picked in project_draws(len(projects), draws, seed)
    ]


def _ceiling_division(numerator: int, denominator: int) -> int:
    """Return numerator / denominator rounded up, for whole numbers of zero or more."""
    return -(-numerator // denominator)
