"""Check the project bootstrap: whole projects drawn, seeded draws and the percentile ranks."""

import pytest

from halter_harness.interval import Interval
from halter_harness.project_bootstrap import (
    bootstrap_mean_interval,
    bootstrap_means,
    percentile_interval,
    project_draws,
)


def test_the_draws_are_pinned_by_their_seed() -> None:
    # Built from random() alone, so these positions hold on every Python version.
    assert list(project_draws(5, 3, 7)) == [[1, 0, 3, 0, 2], [1, 0, 2, 0, 2], [0, 0, 2, 4, 0]]


def test_each_draw_picks_as_many_projects_as_there_are_and_another_seed_draws_others() -> None:
    draws = list(project_draws(12, 300, 1))
    assert len(draws) == 300
    assert all(len(picked) == 12 and all(0 <= p < 12 for p in picked) for picked in draws)
    assert {p for picked in draws for p in picked} == set(range(12))
    assert draws != list(project_draws(12, 300, 2))


def test_one_project_and_one_draw_are_enough() -> None:
    assert list(project_draws(1, 1, 5)) == [[0]]
    interval = bootstrap_mean_interval([[0.25, 0.75]], 1, 5, 90)
    assert (interval.estimate, interval.low, interval.high) == (0.5, 0.5, 0.5)


@pytest.mark.parametrize(("projects", "draws"), [(0, 10), (3, 0)])
def test_draws_with_no_project_or_no_draw_are_refused(projects: int, draws: int) -> None:
    with pytest.raises(ValueError):
        list(project_draws(projects, draws, 1))


def test_a_draw_takes_every_task_of_a_picked_project() -> None:
    # A project of three solved tasks and a project of one failed task. Drawing whole projects can
    # only give a mean of 1 (two picks of the first), 3/4 (one of each) or 0 (two of the second).
    # Drawing four single tasks would also give 1/4 and 1/2.
    means = bootstrap_means([[1.0, 1.0, 1.0], [0.0]], 400, 3)
    assert set(means) == {1.0, 0.75, 0.0}


def test_every_task_weighs_the_same_in_the_estimate() -> None:
    interval = bootstrap_mean_interval([[1.0, 1.0, 1.0], [0.0]], 300, 3, 90)
    assert interval.estimate == 0.75


def test_the_same_seed_gives_the_same_interval_and_another_seed_another() -> None:
    projects = [[0.1 * n, -0.05 * n] for n in range(-6, 14)] + [[0.2], [-0.3, 0.4, 0.0]]
    first = bootstrap_mean_interval(projects, 300, 42, 90)
    assert bootstrap_mean_interval(projects, 300, 42, 90) == first
    assert bootstrap_mean_interval(projects, 300, 43, 90) != first
    assert first.low < first.estimate < first.high


def test_with_every_difference_at_zero_the_interval_is_a_point_at_zero() -> None:
    interval = bootstrap_mean_interval([[0.0], [0.0, 0.0], [0.0]], 200, 1, 90)
    assert (interval.estimate, interval.low, interval.high) == (0.0, 0.0, 0.0)


def test_a_candidate_better_on_every_task_lies_above_zero_and_the_swap_below() -> None:
    projects = [[1 / 3], [2 / 3, 1 / 3], [1.0], [1 / 3, 1 / 3, 2 / 3], [2 / 3]]
    better = bootstrap_mean_interval(projects, 300, 9, 90)
    swapped = bootstrap_mean_interval([[-v for v in tasks] for tasks in projects], 300, 9, 90)
    assert better.low > 0
    assert swapped.estimate == -better.estimate
    assert swapped.high < 0


@pytest.mark.parametrize("projects", [[], [[1.0], []]])
def test_a_bootstrap_with_no_project_or_an_empty_project_is_refused(
    projects: list[list[float]],
) -> None:
    with pytest.raises(ValueError):
        bootstrap_mean_interval(projects, 100, 1, 90)


@pytest.mark.parametrize(
    ("count", "low", "high"),
    [(10_000, 500, 9_500), (20, 1, 19), (21, 2, 20), (3, 1, 3), (1, 1, 1), (300, 15, 285)],
)
def test_the_percentiles_are_the_draws_at_ranks_rounded_up(count: int, low: int, high: int) -> None:
    # Draws 1 to count, given in reverse, so the draw at rank r is r itself.
    interval = percentile_interval(0.5, [float(n) for n in range(count, 0, -1)], 90)
    assert (interval.estimate, interval.low, interval.high) == (0.5, low, high)


def test_a_wider_level_reaches_further_into_the_draws() -> None:
    draws = [float(n) for n in range(1, 101)]
    narrow, wide = percentile_interval(0.0, draws, 50), percentile_interval(0.0, draws, 98)
    assert (narrow.low, narrow.high) == (25.0, 75.0)
    assert (wide.low, wide.high) == (1.0, 99.0)


def test_levels_of_1_and_99_percent_are_accepted() -> None:
    draws = [float(n) for n in range(1, 201)]
    assert percentile_interval(0.0, draws, 1) == Interval(0.0, 99.0, 101.0)
    assert percentile_interval(0.0, draws, 99) == Interval(0.0, 1.0, 199.0)


@pytest.mark.parametrize(
    ("draws", "level"), [([], 90), ([1.0], 0), ([1.0], 100), ([1.0], 101), ([1.0], -5)]
)
def test_percentiles_of_no_draws_or_at_a_bad_level_are_refused(
    draws: list[float], level: int
) -> None:
    with pytest.raises(ValueError):
        percentile_interval(0.0, draws, level)
