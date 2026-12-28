"""Tests for the tables of failed tries, on made-up jobs."""

import shutil
from dataclasses import replace
from pathlib import Path

import pytest
from made_up_experiment import record_lines, write_record
from test_failed_tries import COMMIT, entry_of, write_report, write_trace
from test_job_folder import MadeUpTrial, write_job

from halter_harness.failed_tries import ListFailed
from halter_harness.failure_table import MOST_TESTS, failure_table, main


def one_try(task: str, number: int, *failing: str, reward: int = 0) -> tuple[MadeUpTrial, list]:
    """A made-up try of `task` whose report has the failing tests and two that passed."""
    trial = MadeUpTrial(name=f"{task}__{number}", task=task, rewards={"reward": reward})
    return trial, [entry_of(name) for name in failing] + [
        entry_of("old", status="passed"),
        entry_of("new", status="passed"),
    ]


def write_run(folder: Path, *tries: tuple[MadeUpTrial, list], name: str = "example-job") -> Path:
    """A finished job of Halter tries that each left a record, a report and a trace."""
    job = write_job(folder, [trial for trial, _ in tries], name=name)
    for trial, tests in tries:
        write_record(job / trial.name / "agent", record_lines(COMMIT))
        write_report(job / trial.name, tests)
        write_trace(job / trial.name, "ls")
    return job


def test_a_run_shows_each_task_its_failing_tests_and_the_files_to_open(tmp_path: Path) -> None:
    job = write_run(
        tmp_path,
        one_try("far", 1, "a", "b", "c"),
        one_try("near", 1, "empty input", "sorting"),
        one_try("near", 2, "empty input"),
        one_try("near", 3, reward=1),
    )
    first, second, far = (
        next((job / name / "agent" / "halter").glob("*/record.jsonl"))
        for name in ("near__1", "near__2", "far__1")
    )
    assert (
        failure_table([job])
        == f"""\
Job           Graded   Failed   Lost
example-job   4        3        0


Failed tasks, the closest to a pass first

Tries failed   Fewest tests failing   Failing every time   Task   Agent
2 of 3         1 of 3                 1 of 2               near   halter-baseline in example-job
1 of 1         3 of 5                 one try              far    halter-baseline in example-job


near by halter-baseline in example-job

Fails in   Test
2 of 2     empty input
1 of 2     sorting

Try       Tests failing   How it ended   Session file
near__1   2 of 4          completed      {first}
near__2   1 of 3          completed      {second}


far by halter-baseline in example-job

Fails in   Test
1 of 1     a
1 of 1     b
1 of 1     c

Try      Tests failing   How it ended   Session file
far__1   3 of 5          completed      {far}"""
    )


def test_a_test_that_a_report_names_twice_counts_once_for_its_try(tmp_path: Path) -> None:
    job = write_run(tmp_path, one_try("a", 1, "same", "same"), one_try("a", 2, "other"))
    shown = failure_table([job])
    assert "1 of 2     same\n" in shown
    assert "0 of 2" in shown


def test_a_try_that_broke_everything_shows_the_first_tests_and_how_many_more(
    tmp_path: Path,
) -> None:
    names = [f"test {number:02}" for number in range(MOST_TESTS + 2)]
    shown = failure_table([write_run(tmp_path, one_try("a", 1, *names))])
    assert f"1 of 1     {names[MOST_TESTS - 1]}\n2 more\n" in shown
    assert names[MOST_TESTS] not in shown


def test_what_can_not_be_read_is_told_and_its_task_comes_last(tmp_path: Path) -> None:
    job = write_run(tmp_path, one_try("a", 1, "x"), one_try("b", 1, "y"), one_try("b", 2, "y"))
    (job / "a__1" / "verifier" / "ctrf.json").unlink()
    shutil.rmtree(job / "a__1" / "agent" / "halter")
    (job / "b__1" / "verifier" / "ctrf.json").write_text("{}")
    (job / "a__1" / "agent" / "trajectory.json").unlink()
    lines = failure_table([job]).splitlines()
    tasks = [line.split() for line in lines if line.endswith("example-job")]
    assert tasks[1] == ["1", "of", "1", *"not known not known a".split(), *tasks[1][-3:]]
    assert "a__1   not known       not known      none" in lines
    assert "a__1: the grader's test report can't be read: No such file or directory" in lines
    assert "b__1: the grader's test report can't be read: KeyError" in lines
    # The one report of `b` that could be read says nothing of every time.
    assert "2 of 2         1 of 3                 one try" in "\n".join(lines)


def test_another_agents_try_shows_the_error_it_ended_with_and_its_trace(tmp_path: Path) -> None:
    trial = MadeUpTrial(
        name="a__1",
        task="a",
        agent="mini-swe-agent",
        rewards={"reward": 0},
        exception="AgentTimeoutError",
    )
    job = write_job(tmp_path, [trial])
    write_trace(job / "a__1", "ls")
    row = next(line for line in failure_table([job]).splitlines() if line.startswith("a__1 "))
    trace = job / "a__1" / "agent" / "trajectory.json"
    assert row == f"a__1   not known       AgentTimeoutError   {trace}"


def test_a_try_that_the_grader_ended_shows_both_ends(tmp_path: Path) -> None:
    trial, tests = one_try("a", 1, "x")
    hung = replace(trial, rewards=None, exception="VerifierTimeoutError")
    shown = failure_table([write_run(tmp_path, (hung, tests))])
    assert "a__1   1 of 3          completed, VerifierTimeoutError   " in shown


def test_a_failed_try_with_no_failing_test_says_nothing_of_how_close_it_came(
    tmp_path: Path,
) -> None:
    broken, _ = one_try("a", 3)
    job = write_run(
        tmp_path,
        one_try("a", 1, "x", "y"),
        one_try("a", 2, "x"),
        (broken, []),
        one_try("b", 1),
    )
    lines = failure_table([job]).splitlines()
    overview = [line for line in lines if line.endswith("example-job")][:2]
    assert overview[0].startswith("3 of 3         1 of 3                 1 of 2, in 2 tries   a ")
    assert overview[1].startswith("1 of 1         not known              not known            b ")
    assert any(line.startswith("a__3   0 of 0 ") for line in lines)


def test_two_versions_of_a_task_are_shown_apart(tmp_path: Path) -> None:
    trial, tests = one_try("a", 3, "y")
    other = replace(trial, digest="sha256:" + "7" * 64)
    job = write_run(tmp_path, one_try("a", 1, "x"), one_try("a", 2, "x"), (other, tests))
    shown = failure_table([job])
    assert "2 of 2         1 of 3                 1 of 1 " in shown
    assert "1 of 1         1 of 3                 one try " in shown


def test_two_jobs_are_shown_apart(tmp_path: Path) -> None:
    first = write_run(tmp_path, one_try("a", 1, "x"))
    second = write_run(tmp_path, one_try("a", 1, "x", "y"), name="second-job")
    shown = failure_table([first, second])
    assert "example-job   1        1        0\nsecond-job    1        1        0\n" in shown
    assert "a by halter-baseline in example-job" in shown
    assert "a by halter-baseline in second-job" in shown


def test_control_codes_in_a_report_do_not_reach_the_terminal(tmp_path: Path) -> None:
    shown = failure_table([write_run(tmp_path, one_try("a", 1, "x\x1b[2J\ny"))])
    assert "1 of 1     x [2J y\n" in shown


def test_a_run_with_no_failed_try_shows_only_its_counts(tmp_path: Path) -> None:
    job = write_run(tmp_path, one_try("a", 1, reward=1))
    assert failure_table([job]) == (
        "Job           Graded   Failed   Lost\nexample-job   1        0        0"
    )


def test_the_command_prints_the_tables_or_says_what_it_can_not_read(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = write_run(tmp_path, one_try("a", 1, "x"))
    assert main([str(job)]) == 0
    assert capsys.readouterr().out == failure_table([job]) + "\n"
    assert main([str(tmp_path / "nothing")]) == 1
    said = capsys.readouterr()
    assert said.out == ""
    assert said.err.startswith("halter-failure-table: ")
    with pytest.raises(ListFailed):
        failure_table([tmp_path / "nothing"])
