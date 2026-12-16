"""Check cost per solve and the bootstrap of its difference, including arms that solved nothing."""

import math

import pytest
from made_up_rows import graded, lost, task_rows

from halter_harness.cost_per_solve import cost_per_solve, cost_per_solve_difference
from halter_harness.paired_tasks import paired_tasks


def test_cost_per_solve_divides_the_graded_cost_by_the_solves_and_leaves_lost_tries_out() -> None:
    spent = lost(cost_usd=5.0, tokens={"uncached_input": 9, "cached_input": 0, "output": 1})
    tries = [graded(1, cost_usd=0.3), graded(0, cost_usd=0.2), spent, graded(1, cost_usd=0.1)]
    assert cost_per_solve(tries) == pytest.approx(0.6 / 2)


def test_a_try_with_no_cost_counts_as_costing_nothing() -> None:
    no_cost = graded(1)
    del no_cost["cost_usd"], no_cost["tokens"]
    assert cost_per_solve([no_cost, graded(1, cost_usd=0.4)]) == pytest.approx(0.2)


def test_an_arm_that_solved_nothing_costs_more_than_any_number_per_solve() -> None:
    assert cost_per_solve([graded(0, cost_usd=0.3)]) == math.inf
    assert cost_per_solve([lost()]) == math.inf


def test_a_candidate_that_costs_less_per_solve_on_every_project_lies_below_zero() -> None:
    rows = []
    for number in range(8):
        rows += task_rows(
            f"t{number}",
            [graded(1, cost_usd=0.4), graded(1, cost_usd=0.4)],
            [graded(1, cost_usd=0.1 + 0.01 * number), graded(0, cost_usd=0.1)],
        )
    interval = cost_per_solve_difference(paired_tasks(rows), 300, 4, 90)
    # The estimate is over every task: the candidate spends 1.6 + 0.28 on 8 solves.
    assert interval.estimate == pytest.approx((1.6 + 0.28) / 8 - 0.4)
    assert interval.low <= interval.estimate <= interval.high < 0


def test_swapping_the_arms_negates_the_estimate() -> None:
    rows, swapped = [], []
    for number in range(6):
        cheap = [graded(1, cost_usd=0.1), graded(number % 2, cost_usd=0.1)]
        dear = [graded(1, cost_usd=0.3), graded(1, cost_usd=0.3)]
        rows += task_rows(f"t{number}", dear, cheap)
        swapped += task_rows(f"t{number}", cheap, dear)
    forward = cost_per_solve_difference(paired_tasks(rows), 200, 1, 90)
    backward = cost_per_solve_difference(paired_tasks(swapped), 200, 1, 90)
    assert backward.estimate == pytest.approx(-forward.estimate)
    assert forward.high < 0 < backward.low


def test_a_draw_where_the_candidate_solves_nothing_counts_against_it() -> None:
    # One project the candidate solves and one it never does. A draw of only the second gives
    # the candidate no solve, which must land at the top, never at the bottom.
    rows = task_rows("solved", [graded(1, cost_usd=0.5)], [graded(1, cost_usd=0.1)])
    rows += task_rows("unsolved", [graded(1, cost_usd=0.5)], [graded(0, cost_usd=0.1)])
    interval = cost_per_solve_difference(paired_tasks(rows), 400, 2, 90)
    assert interval.high == math.inf
    assert interval.low < 0


def test_a_draw_where_only_the_baseline_solves_nothing_counts_for_the_candidate() -> None:
    rows = task_rows("solved", [graded(1, cost_usd=0.1)], [graded(1, cost_usd=0.5)])
    rows += task_rows("unsolved", [graded(0, cost_usd=0.1)], [graded(1, cost_usd=0.5)])
    interval = cost_per_solve_difference(paired_tasks(rows), 400, 2, 90)
    assert interval.low == -math.inf
    assert interval.high > 0


def test_neither_arm_solving_anything_counts_against_the_candidate() -> None:
    rows = task_rows("t1", [graded(0)], [graded(0)]) + task_rows("t2", [graded(0)], [graded(0)])
    interval = cost_per_solve_difference(paired_tasks(rows), 50, 2, 90)
    assert (interval.estimate, interval.low, interval.high) == (math.inf, math.inf, math.inf)


def test_both_arms_use_the_same_projects_in_each_draw() -> None:
    # Each project costs the candidate exactly 0.1 less per solve. If the arms were drawn apart,
    # some draws would mix projects of different costs and the interval would spread out.
    rows = []
    for number in range(10):
        price = 0.2 + 0.1 * number
        rows += task_rows(f"t{number}", [graded(1, cost_usd=price)], [graded(1, price - 0.1)])
    interval = cost_per_solve_difference(paired_tasks(rows), 300, 8, 90)
    assert interval.low == pytest.approx(-0.1)
    assert interval.high == pytest.approx(-0.1)


def test_no_tasks_are_refused() -> None:
    with pytest.raises(ValueError):
        cost_per_solve_difference([], 10, 1, 90)
