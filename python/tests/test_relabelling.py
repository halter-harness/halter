"""Check the relabelling check on made-up runs of one build against itself."""

import random

import pytest
from made_up_runs import same_build_run

from halter_harness.relabelling import relabelled_keeps


def test_relabelling_a_run_of_one_build_against_itself_keeps_about_1_deal_in_20() -> None:
    run = same_build_run(random.Random(7), 67, 3)
    kept = relabelled_keeps(run, 2000, 11, 90)
    assert 60 <= kept <= 140, kept


def test_the_same_seed_gives_the_same_count_and_another_seed_another() -> None:
    run = same_build_run(random.Random(8), 30, 3)
    first = relabelled_keeps(run, 400, 1, 90)
    assert relabelled_keeps(run, 400, 1, 90) == first
    assert any(relabelled_keeps(run, 400, seed, 90) != first for seed in (2, 3, 4))


def test_tasks_whose_tries_all_agree_are_never_kept() -> None:
    run = [([1.0, 1.0, 1.0], [1.0, 1.0, 1.0]), ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0])] * 10
    assert relabelled_keeps(run, 300, 1, 90) == 0


def test_a_real_difference_is_dealt_away() -> None:
    # The candidate solves every try and the baseline none. Kept as dealt, but a deal mixes the
    # tries, so only a few deals still favour the candidate.
    run = [([0.0, 0.0, 0.0], [1.0, 1.0, 1.0])] * 40
    assert relabelled_keeps(run, 500, 1, 90) < 50


def test_each_arm_keeps_its_count_of_tries() -> None:
    # A lone solved try among six, with one try in the baseline and five in the candidate. A deal
    # puts the solve in the baseline 1 time in 6, for a difference of -1, and otherwise gives
    # +1/5. Most deals then hold few -1s and the interval sits above zero more often than with
    # the counts the other way round, where the differences are +1 or -1/5.
    tasks = [([0.0], [1.0, 0.0, 0.0, 0.0, 0.0])] * 40
    swapped = [([1.0, 0.0, 0.0, 0.0, 0.0], [0.0])] * 40
    assert relabelled_keeps(tasks, 500, 5, 90) > relabelled_keeps(swapped, 500, 5, 90)


def test_one_deal_and_two_tasks_are_enough() -> None:
    run = [([0.0, 1.0], [1.0, 0.0]), ([1.0], [1.0])]
    assert relabelled_keeps(run, 1, 1, 90) in (0, 1)


@pytest.mark.parametrize(
    ("tasks", "deals", "level"),
    [
        ([([1.0], [0.0])] * 5, 0, 90),
        ([([1.0], [])] * 5, 10, 90),
        ([([], [1.0])] * 5, 10, 90),
        ([([1.0], [0.0])], 10, 90),
        ([([1.0], [0.0])] * 5, 10, 100),
    ],
)
def test_a_check_with_no_deal_an_empty_arm_one_task_or_a_bad_level_is_refused(
    tasks: list[tuple[list[float], list[float]]], deals: int, level: int
) -> None:
    with pytest.raises(ValueError):
        relabelled_keeps(tasks, deals, 1, level)
