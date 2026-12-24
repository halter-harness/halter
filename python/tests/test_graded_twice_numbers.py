"""Check the numbers and the decision that follow from the rows of a run graded twice."""

from typing import Any

import pytest

from halter_harness.graded_twice_numbers import (
    GradedTwiceSettings,
    graded_twice_numbers,
    grades_differ_too_often,
    same_state,
)


def rows(gains: list[float], tries: int = 100) -> list[dict[str, Any]]:
    """Rows of an addition whose tasks each gained the given share of their tries."""
    made = []
    for number, gain in enumerate(gains):
        gained = round(gain * tries)
        graded = [
            {
                "trial_name": f"t{number}-{one}",
                "live_reward": 1,
                "first_reward": 0 if one < gained else 1,
                "end_reward": 1,
                "changed": one < gained,
                "first_cost_usd": 0.0,
                "end_cost_usd": 1.0,
            }
            for one in range(tries)
        ]
        task = {"benchmark": "bench-a", "task": f"t{number}", "project": f"p{number}"}
        made.append({**task, "arm": "addition", "tries": graded})
    return made


@pytest.mark.parametrize(
    ("split", "gains", "alternative_gain", "outcome"),
    [
        ("held-out", [0.02] * 5, 1.99, "keep"),
        ("held-out", [0.02] * 5, 2.0, "not-kept"),
        ("held-out", [0.02] * 5, 3.0, "not-kept"),
        # The lower end of the paired range is 0.2 points here, and 0.7 below zero in the next one.
        ("held-out", [0.02, 0.02, 0.02, 0.02, 0.10], 0.0, "keep"),
        ("held-out", [0.02, 0.02, 0.02, 0.02, 0.14], 0.0, "not-kept"),
        ("held-out", [0.01] * 5, 0.0, "not-kept"),
        ("held-out", [0.0, 0.0, 0.0, 0.0, 0.5], 0.0, "not-kept"),
        ("dev", [0.01] * 5, 0.5, "goes-on"),
        ("dev", [0.01] * 5, 1.0, "stops"),
        ("dev", [0.0] * 5, -1.0, "stops"),
        ("dev", [0.0, 0.0, 0.0, 0.0, 0.5], 0.0, "goes-on"),
    ],
)
def test_the_marks_of_each_split_decide(
    split: Any, gains: list[float], alternative_gain: float, outcome: str
) -> None:
    settings = GradedTwiceSettings(split, 7, 200, alternative_gain)

    assert graded_twice_numbers(rows(gains), settings)["decision"]["outcome"] == outcome


def test_two_points_made_of_thirds_are_two_points() -> None:
    settings = GradedTwiceSettings("held-out", 7, 200, 0.0)  # type: ignore[arg-type]
    decided = graded_twice_numbers(rows([1 / 3] * 3 + [0.0] * 47, tries=3), settings)["decision"]

    assert decided["big_enough"] is True


def test_a_first_part_that_cost_nothing_has_no_share_of_extra_cost() -> None:
    settings = GradedTwiceSettings("dev", 7, 200, 0.0)  # type: ignore[arg-type]
    cost = graded_twice_numbers(rows([0.1, 0.1]), settings)["arms"]["addition"]["cost"]

    assert cost["extra_percent"] is None


def test_an_arm_is_summed_up_from_its_graded_tries() -> None:
    made = rows([1 / 3] * 3, tries=3)
    for task in made:
        for one in task["tries"]:
            one["first_cost_usd"] = 0.5
            one["end_cost_usd"] = 1.5
    lost = [{"trial_name": f"lost-{one}", "lost_reason": "no patch"} for one in range(3)]
    made[0]["tries"] += lost
    settings = GradedTwiceSettings("dev", 7, 200, 0.0)  # type: ignore[arg-type]

    arm = graded_twice_numbers(made, settings)["arms"]["addition"]

    assert (arm["tries"], arm["lost"], arm["tasks"]) == (12, 3, 3)
    assert arm["first_percent"] == pytest.approx(200 / 3)
    assert arm["end_percent"] == 100
    assert arm["fixed"] == ["t0-0", "t1-0", "t2-0"]
    assert arm["cost"] == {"first_usd": 4.5, "end_usd": 13.5, "extra_percent": 200}


def test_one_task_gives_no_range() -> None:
    settings = GradedTwiceSettings("dev", 7, 200, 0.0)  # type: ignore[arg-type]
    with pytest.raises(ValueError, match="needs two tasks with a graded try, not 1"):
        graded_twice_numbers(rows([0.5]), settings)


@pytest.mark.parametrize(("tries", "too_often"), [(50, False), (49, True)])
def test_one_differing_grade_in_fifty_is_the_most_that_counts(tries: int, too_often: bool) -> None:
    assert grades_differ_too_often({"tries": tries, "differing": ["t1"]}) == too_often


def test_a_copy_is_unlike_the_run_only_when_both_its_grades_are() -> None:
    graded = [
        {"trial_name": "steady", "live_reward": 1, "end_reward": 1, "end_again_reward": 1},
        {"trial_name": "unlike", "live_reward": 1, "end_reward": 0, "end_again_reward": 0},
        {"trial_name": "unsteady", "live_reward": 1, "end_reward": 0, "end_again_reward": 1},
    ]
    compared = same_state([{"tries": graded}])
    assert compared == {"tries": 3, "differing": ["unsteady"], "copies_unlike_live": ["unlike"]}
