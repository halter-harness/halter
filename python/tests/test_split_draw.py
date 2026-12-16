"""Tests for the removal of tasks that failed a check and the draw of the two splits."""

import pytest

from halter_harness.job_folder import CheckTry
from halter_harness.split_draw import check_problems, draw_benchmark, removal_reason
from halter_harness.task_pool import PoolTask

DIGEST = "sha256:" + "b" * 64


def task(name: str, project: str | None = None) -> PoolTask:
    """A made-up pool task, its own project unless one is given."""
    return PoolTask("example-bench", name, DIGEST, project or name)


def check(
    task_name: str,
    agent: str,
    reward: float | None = None,
    error: str | None = None,
    attempt: int = 1,
) -> CheckTry:
    """One made-up try of a check. With no reward and no error it is the one the check wants."""
    if reward is None and error is None:
        reward = 0 if agent == "nop" else 1
    return CheckTry(f"{task_name}-{agent}-{attempt}", task_name, DIGEST, agent, reward, error)


def passing_checks(names: list[str]) -> list[CheckTry]:
    """Two passing tries of each check for each task."""
    return [
        check(name, agent, attempt=attempt)
        for name in names
        for agent in ("nop", "oracle")
        for attempt in (1, 2)
    ]


def by_split(drawn: list, split: str) -> list[str]:
    """The names of the drawn tasks in one split, in the draw's order."""
    return [item.task.name for item in drawn if item.split == split]


def test_checks_that_cover_the_pool_have_no_problem():
    assert check_problems([task("a"), task("b")], passing_checks(["a", "b"])) == []


def test_a_task_with_one_try_of_a_check_is_a_problem():
    tries = [item for item in passing_checks(["a"]) if item.trial_name != "a-oracle-2"]
    assert check_problems([task("a")], tries) == [
        "a: 1 tries of the reference solution check, and it needs 2"
    ]


def test_a_task_with_no_checks_is_a_problem_for_each_check():
    assert check_problems([task("a")], []) == [
        "a: 0 tries of the do-nothing check, and it needs 2",
        "a: 0 tries of the reference solution check, and it needs 2",
    ]


def test_a_try_of_another_agent_is_a_problem_and_does_not_count():
    tries = passing_checks(["a"]) + [check("a", "terminus-2")]
    assert check_problems([task("a")], tries) == [
        "a-terminus-2-1: agent terminus-2 is not a task check"
    ]


def test_a_try_of_a_task_outside_the_pool_is_a_problem():
    tries = passing_checks(["a"]) + [check("z", "nop")]
    assert check_problems([task("a")], tries) == ["z-nop-1: task z is not in the pool"]


def test_a_try_of_changed_task_content_is_a_problem_and_does_not_count():
    changed = CheckTry("a-nop-3", "a", "sha256:" + "c" * 64, "nop", 0, None)
    tries = [item for item in passing_checks(["a"]) if item.trial_name != "a-nop-2"] + [changed]
    assert check_problems([task("a")], tries) == [
        "a-nop-3: ran a with different content",
        "a: 1 tries of the do-nothing check, and it needs 2",
    ]


def test_a_task_that_passed_both_checks_twice_stays():
    checks = {"nop": (check("a", "nop"),) * 2, "oracle": (check("a", "oracle"),) * 2}
    assert removal_reason(checks) is None


@pytest.mark.parametrize(
    ("agent", "reward", "reason"),
    [
        ("nop", 1, "the do-nothing check scored 1"),
        ("nop", -1, "the do-nothing check scored -1"),
        ("nop", 0.5, "the do-nothing check scored 0.5"),
        ("oracle", 0, "the reference solution check scored 0"),
        ("oracle", -1, "the reference solution check scored -1"),
    ],
)
def test_an_unexpected_reward_on_either_try_removes_the_task(
    agent: str, reward: float, reason: str
):
    other = "oracle" if agent == "nop" else "nop"
    checks = {
        agent: (check("a", agent), check("a", agent, reward=reward)),
        other: (check("a", other),) * 2,
    }
    assert removal_reason(checks) == reason


@pytest.mark.parametrize("agent", ["nop", "oracle"])
def test_an_error_on_either_try_removes_the_task(agent: str):
    other = "oracle" if agent == "nop" else "nop"
    checks = {
        agent: (check("a", agent, error="VerifierTimeoutError"), check("a", agent)),
        other: (check("a", other),) * 2,
    }
    name = "do-nothing" if agent == "nop" else "reference solution"
    assert removal_reason(checks) == f"the {name} check ended with VerifierTimeoutError"


def test_every_reason_is_given_once_in_check_order():
    checks = {
        "nop": (check("a", "nop", reward=1), check("a", "nop", reward=1)),
        "oracle": (check("a", "oracle", error="RewardFileNotFoundError"), check("a", "oracle")),
    }
    assert removal_reason(checks) == (
        "the do-nothing check scored 1; the reference solution check ended with "
        "RewardFileNotFoundError"
    )


def test_the_same_pool_and_seed_give_the_same_draw():
    pool = [task(f"t{number:02}") for number in range(30)]
    tries = passing_checks([item.name for item in pool])
    assert draw_benchmark(pool, tries, 7) == draw_benchmark(list(reversed(pool)), tries, 7)


def test_another_seed_gives_another_draw():
    pool = [task(f"t{number:02}") for number in range(30)]
    tries = passing_checks([item.name for item in pool])
    first, second = draw_benchmark(pool, tries, 7), draw_benchmark(pool, tries, 8)
    assert by_split(first, "dev") != by_split(second, "dev")


@pytest.mark.parametrize(("count", "dev"), [(3, 1), (4, 2), (6, 2), (7, 3), (89, 30), (113, 38)])
def test_the_development_split_takes_a_third_rounded_up(count: int, dev: int):
    pool = [task(f"t{number:03}") for number in range(count)]
    drawn = draw_benchmark(pool, passing_checks([item.name for item in pool]), 1)
    assert len(by_split(drawn, "dev")) == dev
    assert len(by_split(drawn, "held-out")) == count - dev


def test_the_draw_follows_the_seeded_shuffle_of_sorted_projects():
    # Pinned so a change to the shuffle or the project order shows up here.
    pool = [task(name) for name in ["c", "a", "e", "b", "d", "f"]]
    drawn = draw_benchmark(pool, passing_checks(["a", "b", "c", "d", "e", "f"]), 2026)
    assert [(item.task.name, item.split) for item in drawn] == PINNED_ORDER


PINNED_ORDER = [
    ("b", "dev"),
    ("f", "dev"),
    ("d", "held-out"),
    ("e", "held-out"),
    ("c", "held-out"),
    ("a", "held-out"),
]


def test_a_project_is_never_split():
    pool = [task(f"t{number:02}", project=f"p{number % 4}") for number in range(24)]
    drawn = draw_benchmark(pool, passing_checks([item.name for item in pool]), 3)
    for project in {item.project for item in pool}:
        splits = {item.split for item in drawn if item.task.project == project}
        assert len(splits) == 1, project


def test_a_project_that_overshoots_the_third_still_goes_whole_to_development():
    pool = [task("big1", "big"), task("big2", "big"), task("big3", "big"), task("lone")]
    drawn = draw_benchmark(pool, passing_checks(["big1", "big2", "big3", "lone"]), 0)
    dev = by_split(drawn, "dev")
    assert dev in (["big1", "big2", "big3"], ["lone"])


def test_a_project_s_tasks_come_together_by_name():
    pool = [task("p-b", "p"), task("q", "q"), task("p-a", "p")]
    drawn = draw_benchmark(pool, passing_checks(["p-a", "p-b", "q"]), 5)
    names = [item.task.name for item in drawn]
    assert names.index("p-b") == names.index("p-a") + 1


def test_removed_tasks_follow_the_drawn_ones_by_name_with_their_reason():
    pool = [task("a"), task("z"), task("m")]
    tries = passing_checks(["a"]) + [
        check(name, agent, reward=reward, attempt=attempt)
        for name, reward in (("z", 1), ("m", 1))
        for agent in ("nop", "oracle")
        for attempt in (1, 2)
    ]
    drawn = draw_benchmark(pool, tries, 4)
    assert [(item.task.name, item.split) for item in drawn] == [
        ("a", "dev"),
        ("m", "removed"),
        ("z", "removed"),
    ]
    assert drawn[1].removed_because == "the do-nothing check scored 1"


def test_removed_tasks_do_not_count_toward_the_third():
    pool = [task(name) for name in ["a", "b", "c", "x", "y"]]
    broken = [check(name, "oracle", reward=0, attempt=a) for name in ["x", "y"] for a in (1, 2)]
    nop = [check(name, "nop", attempt=a) for name in ["x", "y"] for a in (1, 2)]
    drawn = draw_benchmark(pool, passing_checks(["a", "b", "c"]) + broken + nop, 9)
    assert len(by_split(drawn, "dev")) == 1


def test_each_drawn_task_keeps_its_checks_in_order():
    drawn = draw_benchmark([task("a")], passing_checks(["a"]), 0)
    assert [item.trial_name for item in drawn[0].checks["nop"]] == ["a-nop-1", "a-nop-2"]
    assert [item.trial_name for item in drawn[0].checks["oracle"]] == ["a-oracle-1", "a-oracle-2"]


def test_a_reward_written_as_a_float_passes_like_the_whole_number():
    checks = {
        "nop": (check("a", "nop", reward=0.0), check("a", "nop", reward=0.0)),
        "oracle": (check("a", "oracle", reward=1.0), check("a", "oracle", reward=1.0)),
    }
    assert removal_reason(checks) is None
