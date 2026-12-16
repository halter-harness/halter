"""Check that task rows pair up by task and that malformed rows are refused."""

import pytest
from made_up_rows import graded, lost, task_rows

from halter_harness.paired_tasks import (
    Arm,
    by_project,
    lost_share,
    paired_tasks,
    pass_rate,
    rewards,
)


def test_rows_pair_up_by_task_in_sorted_order_whatever_order_they_come_in() -> None:
    rows = task_rows("zulu", [graded(1)], [graded(0)]) + task_rows("alpha", [graded(0)], [lost()])
    tasks = paired_tasks(list(reversed(rows)))
    assert [task.task for task in tasks] == ["alpha", "zulu"]
    assert tasks[1].tries(Arm.BASELINE) == (graded(1),)
    assert tasks[1].tries(Arm.CANDIDATE) == (graded(0),)
    assert tasks[0].is_scored() is False
    assert tasks[1].is_scored() is True


def test_the_same_task_name_in_two_benchmarks_is_two_tasks() -> None:
    rows = task_rows("same", [graded(1)], [graded(1)], benchmark="bench-a") + task_rows(
        "same", [graded(0)], [graded(0)], benchmark="bench-b"
    )
    assert [(t.benchmark, t.task) for t in paired_tasks(rows)] == [
        ("bench-a", "same"),
        ("bench-b", "same"),
    ]


def test_a_task_with_a_row_for_one_arm_only_is_refused() -> None:
    with pytest.raises(ValueError, match="a row for each arm"):
        paired_tasks(task_rows("alpha", [graded(1)], [graded(0)])[:1])


def test_a_row_for_an_arm_with_another_name_is_refused() -> None:
    rows = task_rows("alpha", [graded(1)], [graded(0)])
    with pytest.raises(ValueError, match="a row for each arm"):
        paired_tasks([*rows, {**rows[0], "arm": "control"}])


def test_a_task_with_two_rows_for_one_arm_is_refused() -> None:
    rows = task_rows("alpha", [graded(1)], [graded(0)])
    with pytest.raises(ValueError, match="two baseline rows"):
        paired_tasks([*rows, rows[0]])


def test_equal_projects_read_from_a_file_are_the_same_project() -> None:
    rows = task_rows("alpha", [graded(1)], [graded(0)], project="parser")
    # Built at run time, as text read from a file is, so the two are equal but not one object.
    rows[1] = {**rows[1], "project": "".join(["par", "ser"])}
    assert paired_tasks(rows)[0].project == "parser"


@pytest.mark.parametrize("other", ["elsewhere", "aaa"])
def test_a_task_whose_arms_name_different_projects_is_refused(other: str) -> None:
    rows = task_rows("alpha", [graded(1)], [graded(0)])
    rows[1] = {**rows[1], "project": other}
    with pytest.raises(ValueError, match="different project"):
        paired_tasks(rows)


@pytest.mark.parametrize("dropped", ["tokens", "cost_usd"])
def test_a_try_with_tokens_or_a_cost_alone_is_refused(dropped: str) -> None:
    half = graded(1)
    del half[dropped]
    with pytest.raises(ValueError, match="tokens or a cost alone"):
        paired_tasks(task_rows("alpha", [graded(1)], [half]))


def test_a_try_with_neither_tokens_nor_a_cost_is_accepted() -> None:
    bare = graded(1)
    del bare["tokens"], bare["cost_usd"]
    assert paired_tasks(task_rows("alpha", [graded(1)], [bare]))[0].candidate == (bare,)


def test_rewards_and_pass_rate_leave_lost_tries_out() -> None:
    tries = [graded(1), lost(), graded(0), graded(1)]
    assert rewards(tries) == [1, 0, 1]
    assert pass_rate(tries) == 2 / 3
    assert lost_share(tries) == 1 / 4


def test_a_pass_rate_with_no_graded_try_and_a_share_of_no_tries_are_refused() -> None:
    with pytest.raises(ValueError):
        pass_rate([lost()])
    with pytest.raises(ValueError):
        lost_share([])


def test_tasks_group_by_benchmark_and_project_in_sorted_order() -> None:
    rows = (
        task_rows("t1", [graded(1)], [graded(1)], project="p-b")
        + task_rows("t2", [graded(1)], [graded(1)], project="p-a")
        + task_rows("t3", [graded(1)], [graded(1)], project="p-b")
        + task_rows("t4", [graded(1)], [graded(1)], project="p-a", benchmark="bench-0")
    )
    groups = by_project(paired_tasks(rows))
    assert [[task.task for task in group] for group in groups] == [["t4"], ["t2"], ["t1", "t3"]]
