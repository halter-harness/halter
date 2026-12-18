"""Check every number a result's task rows decide, on made-up rows worked out by hand."""

import json
import math
import random
import statistics
from typing import Any

import pytest
from made_up_rows import graded, lost, rewards_rows, task_rows
from made_up_runs import same_build_run

from halter_harness.decision import Claim, Split
from halter_harness.paired_tasks import Arm
from halter_harness.relabelling import relabelled_keeps
from halter_harness.result_numbers import Relabelling, Settings, result_numbers
from halter_harness.student_t import t_percentile


def settings(
    claim: Claim = Claim.SCORE,
    split: Split = Split.HELD_OUT,
    halter_arms: tuple[Arm, ...] = (Arm.BASELINE, Arm.CANDIDATE),
    relabelling: Relabelling | None = None,
) -> Settings:
    return Settings(
        claim=claim,
        split=split,
        bootstrap_seed=7,
        bootstrap_draws=300,
        halter_arms=halter_arms,
        relabelling=relabelling,
    )


def better_on_every_task(tasks: int = 8) -> list[tuple[list[int], list[int]]]:
    return [([0, 0, number % 2], [1, 1, 1]) for number in range(tasks)]


def test_a_candidate_that_solves_more_on_every_task_is_kept() -> None:
    numbers = result_numbers(rewards_rows(better_on_every_task()), settings())
    assert numbers["decision"] == {"outcome": "keep", "decided_by": "score-rule"}
    assert numbers["paired_difference"]["confidence"] == 0.9
    # Half the tasks gain 100 points and half 66.7.
    assert numbers["paired_difference"]["estimate"] == pytest.approx((100 + 200 / 3) / 2)
    assert numbers["paired_difference"]["paired_t"]["lower"] > 0
    assert numbers["paired_difference"]["bootstrap"]["lower"] > 0
    # Half the baseline's tasks were never solved, but the candidate solved each of them.
    assert numbers["tasks_nobody_solved"] == []


def test_swapping_the_arms_negates_the_estimate_and_is_not_kept() -> None:
    swapped = [(candidate, baseline) for baseline, candidate in better_on_every_task()]
    forward = result_numbers(rewards_rows(better_on_every_task()), settings())
    backward = result_numbers(rewards_rows(swapped), settings())
    assert backward["paired_difference"]["estimate"] == -forward["paired_difference"]["estimate"]
    assert backward["paired_difference"]["paired_t"]["upper"] < 0
    assert backward["decision"]["outcome"] == "not-proven"
    assert backward["tasks_turned"] == [
        {"benchmark": "bench-a", "task": f"t{n:02d}"} for n in range(0, 8, 2)
    ]


def test_with_every_difference_at_zero_the_interval_is_a_point_and_nothing_is_proven() -> None:
    same = [([1, 0, 1], [0, 1, 1]), ([0, 0, 0], [0, 0, 0]), ([1, 1, 1], [1, 1, 1])]
    numbers = result_numbers(rewards_rows(same), settings())
    paired = numbers["paired_difference"]
    assert (paired["estimate"], paired["paired_t"], paired["bootstrap"]) == (
        0.0,
        {"lower": 0.0, "upper": 0.0},
        {"lower": 0.0, "upper": 0.0},
    )
    assert numbers["decision"] == {"outcome": "not-proven", "decided_by": "no-rule"}
    assert numbers["tasks_nobody_solved"] == [{"benchmark": "bench-a", "task": "t01"}]


def test_a_task_with_no_graded_try_in_an_arm_leaves_both_arms_and_is_listed() -> None:
    rows = rewards_rows([([1], [1]), ([0], [1])])
    rows += task_rows("gone", [graded(1)], [lost(), lost()])
    rows += task_rows("empty", [lost()], [lost()])
    numbers = result_numbers(rows, settings())
    assert numbers["paired_difference"]["tasks"] == 2
    assert numbers["paired_difference"]["estimate"] == 50.0
    assert numbers["tasks_left_out"] == [
        {
            "benchmark": "bench-a",
            "task": "empty",
            "reason": "no graded try in the baseline or the candidate",
        },
        {"benchmark": "bench-a", "task": "gone", "reason": "no graded try in the candidate"},
    ]
    # The left-out tasks still count in the lost tries: 1 of 4 against 3 of 5.
    lost_tries = numbers["lost_tries_difference"]
    assert (lost_tries["baseline_percent"], lost_tries["candidate_percent"]) == (25.0, 60.0)
    assert numbers["arms"]["candidate"]["lost_tries"] == {"ApiOverloadedError": 3}
    assert numbers["arms"]["candidate"]["planned_tries"] == 5
    assert numbers["arms"]["candidate"]["graded_tries"] == 2


def test_cost_per_solve_is_compared_on_the_tasks_graded_in_both_arms_only() -> None:
    rows = task_rows("t1", [graded(1, cost_usd=0.2)], [graded(1, cost_usd=0.1)])
    rows += task_rows("t2", [graded(1, cost_usd=0.2)], [graded(1, cost_usd=0.1)])
    # The baseline's dear solve on a task the candidate lost would raise its cost per solve.
    rows += task_rows("gone", [graded(1, cost_usd=5.0)], [lost()])
    numbers = result_numbers(rows, settings(claim=Claim.COST))
    assert numbers["cost_per_solve_difference"]["estimate"] == pytest.approx(-0.1)
    assert numbers["arms"]["baseline"]["cost"]["per_solve_usd"] == pytest.approx(5.4 / 3)


def test_a_candidate_that_loses_many_more_tries_is_vetoed() -> None:
    rows = []
    for number in range(20):
        rows += task_rows(f"t{number:02d}", [graded(0), graded(1)], [graded(1), lost()])
    numbers = result_numbers(rows, settings())
    assert numbers["decision"] == {"outcome": "vetoed", "decided_by": "lost-tries-veto"}
    assert numbers["lost_tries_difference"]["estimate"] == 50.0


def test_fewer_than_two_tasks_graded_in_both_arms_are_refused() -> None:
    rows = rewards_rows([([1], [1])]) + task_rows("gone", [graded(1)], [lost()])
    with pytest.raises(ValueError, match="two tasks graded in both arms"):
        result_numbers(rows, settings())


def test_a_cost_claim_is_decided_by_cost_per_solve() -> None:
    rows = []
    for number in range(10):
        rows += task_rows(
            f"t{number}",
            [graded(1, cost_usd=0.4), graded(number % 2, cost_usd=0.4)],
            [graded(1, cost_usd=0.1), graded(number % 2, cost_usd=0.1)],
        )
    numbers = result_numbers(rows, settings(claim=Claim.COST))
    assert numbers["decision"] == {"outcome": "keep-for-cost", "decided_by": "cost-rule"}
    # The baseline spends 8.0 on 15 solves and the candidate 2.0 on 15.
    assert numbers["cost_per_solve_difference"]["estimate"] == pytest.approx(2.0 / 15 - 8.0 / 15)
    assert numbers["cost_per_solve_difference"]["upper"] < 0


def test_an_infinite_cost_edge_is_written_as_null() -> None:
    rows = rewards_rows([([1], [0]), ([1], [0])])
    numbers = result_numbers(rows, settings(claim=Claim.COST, split=Split.DEV))
    assert numbers["cost_per_solve_difference"] == {"estimate": None, "lower": None, "upper": None}
    assert numbers["decision"] == {
        "outcome": "not-proven",
        "decided_by": "no-rule",
        "worth_a_confirm": False,
    }
    json.dumps(numbers, allow_nan=False)


def test_the_development_split_says_whether_to_confirm_and_held_out_does_not() -> None:
    rows = rewards_rows(better_on_every_task())
    assert result_numbers(rows, settings(split=Split.DEV))["decision"]["worth_a_confirm"] is True
    assert "worth_a_confirm" not in result_numbers(rows, settings())["decision"]


def test_each_benchmark_with_two_tasks_gets_its_own_interval() -> None:
    rows = rewards_rows([([0], [1]), ([1], [1])], benchmark="bench-a")
    # A benchmark with one task, sorted before the other, is skipped and the rest still read.
    rows += task_rows("lone", [graded(0)], [graded(1)], benchmark="bench-0")
    per_benchmark = result_numbers(rows, settings())["paired_difference"]["per_benchmark"]
    assert [entry["benchmark"] for entry in per_benchmark] == ["bench-a"]
    assert per_benchmark[0]["tasks"] == 2
    assert per_benchmark[0]["estimate"] == pytest.approx(50.0)


def t_edges(values: list[float], probability: float) -> tuple[float, float]:
    mean = statistics.fmean(values)
    half_width = t_percentile(probability, len(values) - 1) * statistics.stdev(values)
    half_width /= math.sqrt(len(values))
    return mean - half_width, mean + half_width


def test_both_arms_losing_tries_give_each_share_and_a_90_percent_interval() -> None:
    rows = task_rows("t1", [graded(1), lost(), lost()], [lost(), lost(), graded(1)])
    rows += task_rows("t2", [graded(0), graded(1), graded(1)], [graded(1), lost(), graded(0)])
    rows += task_rows("t3", [graded(1)] * 3, [graded(0)] * 3)
    lost_tries = result_numbers(rows, settings())["lost_tries_difference"]
    assert lost_tries["baseline_percent"] == pytest.approx(200 / 9)
    assert lost_tries["candidate_percent"] == pytest.approx(300 / 9)
    # Candidate minus baseline share by task: 2/3 - 2/3, 1/3 - 0 and 0 - 0.
    differences = [0.0, 100 / 3, 0.0]
    assert lost_tries["estimate"] == pytest.approx(100 / 9)
    lower, upper = t_edges(differences, 0.95)
    assert lost_tries["paired_t"] == {"lower": pytest.approx(lower), "upper": pytest.approx(upper)}


def test_the_score_difference_is_a_90_percent_paired_t_interval() -> None:
    rows = rewards_rows([([0, 0], [1, 1]), ([0, 1], [1, 1]), ([1, 1], [1, 0])])
    paired = result_numbers(rows, settings())["paired_difference"]
    lower, upper = t_edges([100.0, 50.0, -50.0], 0.95)
    assert paired["paired_t"] == {"lower": pytest.approx(lower), "upper": pytest.approx(upper)}


def test_a_try_with_neither_tokens_nor_cost_adds_nothing_to_the_cost() -> None:
    rows = task_rows("t1", [graded(1, cost_usd=0.3), lost()], [graded(1)])
    rows += task_rows("t2", [graded(0, cost_usd=0.2)], [graded(1)])
    cost = result_numbers(rows, settings())["arms"]["baseline"]["cost"]
    assert cost["total_usd"] == pytest.approx(0.5)
    assert cost["trials_without_tokens"] == 1


def card_rows() -> list[dict[str, Any]]:
    # bench-a: t1 solved 2 of 3 by the baseline; t2 solved every try.
    # bench-b: t3 never solved by the baseline.
    return (
        task_rows(
            "t1",
            [
                graded(1, cost_usd=0.2, minutes=10, end_reason="completed"),
                graded(0, cost_usd=0.2, minutes=20, end_reason="completed"),
                graded(1, cost_usd=0.2, minutes=30, end_reason="turn_cap"),
            ],
            [graded(1), graded(1), graded(1)],
        )
        + task_rows(
            "t2",
            [
                graded(1, cost_usd=0.1, minutes=5, end_reason="completed"),
                graded(1, cost_usd=0.1, minutes=6, end_reason="completed",
                       fetched_task_source=True, patch_applied=False),
                lost(cost_usd=0.05, end_reason="model_error",
                     tokens={"uncached_input": 50, "cached_input": 0, "output": 5}),
            ],
            [graded(0), graded(0), graded(0)],
        )
        + task_rows(
            "t3",
            [
                # Built at run time, as a class read from a file is, so it is not interned.
                graded(0, minutes=40, error_class="".join(["Agent", "TimeoutError"]),
                       end_reason="cancelled", patch_applied=False),
                graded(0, minutes=50, patch_applied=True, end_reason="completed"),
            ],
            [graded(0), graded(1)],
            benchmark="bench-b",
        )
    )  # fmt: skip


def test_the_card_numbers_of_an_arm_match_a_count_by_hand() -> None:
    card = result_numbers(card_rows(), settings())["arms"]["baseline"]
    assert card["planned_tries"] == 8
    assert card["graded_tries"] == 7
    assert card["lost_tries"] == {"ApiOverloadedError": 1}
    # Task pass rates 2/3, 1 and 0.
    assert card["score"]["percent"] == pytest.approx(100 * (2 / 3 + 1 + 0) / 3)
    lower, upper = t_edges([200 / 3, 100.0, 0.0], 0.975)
    assert (card["score"]["lower"], card["score"]["upper"]) == (
        pytest.approx(lower),
        pytest.approx(upper),
    )
    assert card["per_benchmark"] == [
        {"benchmark": "bench-a", "percent": pytest.approx(100 * (2 / 3 + 1) / 2)},
        {"benchmark": "bench-b", "percent": 0.0},
    ]
    assert card["board_average_percent"] == pytest.approx(100 * (2 / 3 + 1) / 4)
    assert card["solved_every_try_percent"] == pytest.approx(100 / 3)
    assert card["solved_once_percent"] == pytest.approx(200 / 3)
    # Graded cost 0.6 + 0.2 + 0.2 for 4 solves; the lost try's 0.05 counts only in the total.
    assert card["cost"] == {
        "total_usd": pytest.approx(1.05),
        "per_trial_usd": pytest.approx(1.05 / 8),
        "per_solve_usd": pytest.approx(1.0 / 4),
        "trials_without_tokens": 0,
    }
    assert card["tokens"] == {"uncached_input": 750, "cached_input": 2100, "output": 145}
    assert card["ended_at_task_time_limit"] == 1
    assert card["source_fetches"] == 1
    # One try had its patch applied and two did not.
    assert card["patches_not_applied"] == 2
    # Minutes 1, 5, 6, 10, 20, 30, 40, 50.
    assert card["median_minutes"] == 15.0
    # Five graded tries ended as completed, and the grader failed two of them.
    assert card["false_done_percent"] == 40.0
    assert card["end_reasons"] == {
        "cancelled": 1,
        "completed": 5,
        "model_error": 1,
        "turn_cap": 1,
    }


def test_the_false_done_share_is_not_rounded() -> None:
    # Built at run time, as a reason read from a file is, so it is not interned.
    completed = "".join(["comp", "leted"])
    done = [graded(1, end_reason=completed), graded(0, end_reason=completed)]
    rows = task_rows("t1", [*done, graded(1, end_reason="completed")], [graded(1)])
    rows += task_rows("t2", [graded(1)], [graded(1)])
    # One of three completed tries failed.
    card = result_numbers(rows, settings())["arms"]["baseline"]
    assert card["false_done_percent"] == pytest.approx(100 / 3)


def test_a_card_counts_the_tries_a_guard_wrote_in_when_its_rows_count_guard_messages() -> None:
    guarded = [graded(0, guard_messages=1), graded(1, guard_messages=2), graded(1)]
    rows = task_rows("t1", guarded, [graded(1, guard_messages=0)])
    rows += task_rows("t2", [graded(1)], [graded(1)])
    arms = result_numbers(rows, settings())["arms"]
    assert arms["baseline"]["tries_with_a_guard_message"] == 2
    assert arms["candidate"]["tries_with_a_guard_message"] == 0
    # Rows written before guards existed hold no count, and their card stays as it was.
    plain = result_numbers(card_rows(), settings())["arms"]["baseline"]
    assert "tries_with_a_guard_message" not in plain


def test_a_reference_arm_has_no_halter_only_numbers() -> None:
    numbers = result_numbers(card_rows(), settings(halter_arms=(Arm.CANDIDATE,)))
    assert "false_done_percent" not in numbers["arms"]["baseline"]
    assert "end_reasons" not in numbers["arms"]["baseline"]
    # The candidate's tries carry no end reason, so no try ended as completed.
    assert numbers["arms"]["candidate"]["false_done_percent"] is None
    assert numbers["arms"]["candidate"]["end_reasons"] == {}


def test_an_arm_that_solved_nothing_has_no_cost_per_solve() -> None:
    rows = rewards_rows([([1], [0]), ([1], [0])])
    assert result_numbers(rows, settings())["arms"]["candidate"]["cost"]["per_solve_usd"] is None


def test_relabelling_is_reported_only_when_asked_for() -> None:
    run = same_build_run(random.Random(3), 30, 3)
    pairs = [([int(r) for r in b], [int(r) for r in c]) for b, c in run]
    rows = rewards_rows(pairs)
    assert "relabelling" not in result_numbers(rows, settings())
    report = result_numbers(rows, settings(relabelling=Relabelling(seed=5, deals=200)))
    assert report["relabelling"]["seed"] == 5
    assert report["relabelling"]["deals"] == 200
    kept = relabelled_keeps(pairs, 200, 5, 90)
    # An odd count of 200 shows the share is not rounded to a whole percent.
    assert kept % 2 == 1
    assert report["relabelling"]["kept_percent"] == kept / 2


def test_the_same_rows_and_settings_give_the_same_numbers_and_they_fit_in_json() -> None:
    rows = rewards_rows(better_on_every_task()) + task_rows("gone", [graded(1)], [lost()])
    first = result_numbers(rows, settings(split=Split.DEV))
    assert result_numbers(list(reversed(rows)), settings(split=Split.DEV)) == first
    assert json.loads(json.dumps(first, allow_nan=False)) == first
    assert not any(isinstance(v, float) and math.isnan(v) for v in json_values(first))


def json_values(value: Any) -> list[Any]:
    if isinstance(value, dict):
        return [inner for item in value.values() for inner in json_values(item)]
    if isinstance(value, list):
        return [inner for item in value for inner in json_values(item)]
    return [value]
