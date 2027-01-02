"""Tests for the per-job health count of a batch, on made-up job folders."""

import shutil
from pathlib import Path
from typing import Any

import pytest
from test_job_folder import MadeUpTrial, write_job

from halter_harness import batch_health
from halter_harness.batch_health import JobHealth, job_health, main, problems, report
from halter_harness.job_folder import Trial, read_trial


def trials(count: int, prefix: str, **made_up: Any) -> list[MadeUpTrial]:
    """`count` made-up trials with names that start with `prefix`."""
    return [MadeUpTrial(name=f"{prefix}-{index}__aaaaaaa", **made_up) for index in range(count)]


def test_each_ended_trial_is_counted_as_passed_failed_or_lost_with_its_exception(tmp_path: Path):
    job = write_job(
        tmp_path,
        trials(2, "pass")
        + trials(1, "fail", rewards={"reward": 0})
        + trials(1, "timeout", rewards={"reward": 0}, exception="AgentTimeoutError")
        + trials(3, "lost", rewards=None, exception="ApiRateLimitError"),
        planned=12,
    )
    (job / "still-going__bbbbbbb").mkdir()
    (job / ".harbor-upload").mkdir()

    health = job_health(job)

    assert (health.name, health.planned, health.running) == ("example-job", 12, 1)
    assert (health.passed, health.failed, health.ended) == (2, 2, 7)
    assert health.lost == {"ApiRateLimitError": 3}
    assert health.exceptions == {"ApiRateLimitError": 3, "AgentTimeoutError": 1}
    assert health.cannot_count == []


def test_only_a_job_of_inspectors_may_hold_no_pass(tmp_path: Path):
    """It rebuilds work that failed, which then fails again."""
    said = {
        agent: problems(
            job_health(
                write_job(
                    tmp_path,
                    trials(10, "fail", rewards={"reward": 0}, agent=agent),
                    name=agent,
                    planned=20,
                )
            )
        )
        for agent in ("halter", "halter-inspector", "halter-carried-on", "mini-swe-agent")
    }
    none_passed = ["10 ended and none passed"]
    assert said == {
        "halter": none_passed,
        "halter-inspector": [],
        "halter-carried-on": [],
        "mini-swe-agent": none_passed,
    }


def test_a_class_the_table_does_not_list_cant_be_counted_and_is_a_problem(tmp_path: Path):
    job = write_job(tmp_path, trials(2, "crash", rewards=None, exception="RuntimeError"))

    health = job_health(job)

    assert health.ended == 2
    assert health.exceptions == {"RuntimeError": 2}
    assert all("RuntimeError" in reason for reason in health.cannot_count)
    assert problems(health) == ["2 ended trials can't be counted"]


@pytest.mark.parametrize(
    "torn",
    [b'{"task_name": "fix-', '{"task_name": "caf\u00e9'.encode()[:-1]],
    ids=["mid-json", "mid-character"],
)
def test_a_result_that_is_still_being_written_counts_as_running(tmp_path: Path, torn: bytes):
    job = write_job(tmp_path, trials(1, "pass"), planned=2)
    writing = job / "writing__bbbbbbb"
    writing.mkdir()
    (writing / "result.json").write_bytes(torn)

    health = job_health(job)

    assert (health.passed, health.running, health.ended) == (1, 1, 1)
    assert health.exceptions == {}
    assert problems(health) == []


def test_a_trial_whose_folder_goes_while_it_is_read_counts_as_running(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    job = write_job(tmp_path, trials(1, "retried", rewards=None, exception="ApiRateLimitError"))

    def read_as_harbor_starts_it_over(job_name: str, folder: Path) -> Trial | str:
        shutil.rmtree(folder)
        return read_trial(job_name, folder)

    monkeypatch.setattr(batch_health, "read_trial", read_as_harbor_starts_it_over)
    health = job_health(job)

    assert (health.running, health.ended, health.cannot_count) == (1, 0, [])


def test_a_cancelled_trial_waits_for_the_resume_and_is_no_problem(tmp_path: Path):
    job = write_job(
        tmp_path,
        trials(1, "pass") + trials(2, "cut", rewards=None, exception="CancelledError"),
        planned=3,
    )

    health = job_health(job)

    assert (health.cancelled, health.ended, health.cannot_count) == (2, 1, [])
    assert health.exceptions == {"CancelledError": 2}
    assert problems(health) == []
    assert report(health)[0] == "example-job: 1 of 3 ended, 0 running, 2 cancelled for the resume"


def test_a_task_check_job_is_counted_but_never_a_problem(tmp_path: Path):
    job = write_job(
        tmp_path,
        trials(10, "nop", agent="nop", rewards={"reward": 0})
        + trials(1, "odd", agent="oracle", rewards={"reward": 0.5})
        + trials(1, "crash", agent="oracle", rewards=None, exception="RuntimeError"),
        planned=12,
    )

    health = job_health(job)

    assert health.task_check
    assert (health.failed, health.ended) == (10, 12)
    assert problems(health) == []
    assert report(health) == [
        "example-job: task-check job, 12 of 12 ended, 0 running, 0 cancelled for the resume"
    ]


def test_one_lost_in_forty_planned_is_fine_and_one_more_is_a_problem(tmp_path: Path):
    lost = {"rewards": None, "exception": "ApiRateLimitError"}
    one = job_health(write_job(tmp_path, name="one", trials=trials(1, "lost", **lost), planned=40))
    two = job_health(write_job(tmp_path, name="two", trials=trials(2, "lost", **lost), planned=40))

    one_in_fewer = job_health(
        write_job(tmp_path, name="fewer", trials=trials(1, "lost", **lost), planned=39)
    )

    assert problems(one) == []
    assert problems(two) == ["2 lost of 40 planned, over 1 in 40"]
    assert problems(one_in_fewer) == ["1 lost of 39 planned, over 1 in 40"]


@pytest.mark.parametrize("arms, one_in", [(1, 40), (2, 40), (3, 60), (4, 80)])
def test_a_job_with_more_than_two_arms_may_lose_a_smaller_share(
    tmp_path: Path, arms: int, one_in: int
):
    """All lost tries can be of one arm, whose own limit is 1 in 20."""
    lost = trials(3, "lost", rewards=None, exception="ApiRateLimitError")
    fine = job_health(write_job(tmp_path, lost, name="fine", planned=3 * one_in, arms=arms))
    fewer = job_health(write_job(tmp_path, lost, name="fewer", planned=3 * one_in - 1, arms=arms))

    assert problems(fine) == []
    assert problems(fewer) == [f"3 lost of {3 * one_in - 1} planned, over 1 in {one_in}"]


def test_without_a_readable_lock_the_lost_limit_counts_the_ended_trials(tmp_path: Path):
    lost = {"rewards": None, "exception": "ApiRateLimitError"}
    one = write_job(tmp_path, name="one", trials=trials(39, "pass") + trials(1, "lost", **lost))
    two = write_job(tmp_path, name="two", trials=trials(39, "pass") + trials(2, "lost", **lost))
    (one / "lock.json").write_bytes('{"trials": "caf\u00e9'.encode()[:-1])
    (two / "lock.json").unlink()

    fine = job_health(one)

    assert fine.planned is None
    assert problems(fine) == []
    assert report(fine)[0] == "one: 40 of ? ended, 0 running, 0 cancelled for the resume"
    assert problems(job_health(two)) == ["2 lost of 41 ended, over 1 in 40"]


def test_ten_or_more_ended_with_no_pass_is_a_problem_but_nine_or_one_pass_is_not(tmp_path: Path):
    failed = {"rewards": {"reward": 0}}
    ten = job_health(
        write_job(tmp_path, name="ten", trials=trials(10, "fail", **failed), planned=50)
    )
    nine = job_health(
        write_job(tmp_path, name="nine", trials=trials(9, "fail", **failed), planned=50)
    )
    one_pass = job_health(
        write_job(
            tmp_path,
            name="pass",
            trials=trials(9, "fail", **failed) + trials(1, "pass"),
            planned=50,
        )
    )

    eleven = job_health(
        write_job(tmp_path, name="eleven", trials=trials(11, "fail", **failed), planned=50)
    )

    assert problems(ten) == ["10 ended and none passed"]
    assert problems(eleven) == ["11 ended and none passed"]
    assert problems(nine) == []
    assert problems(one_pass) == []


def test_the_report_shows_counts_classes_three_reasons_and_each_problem():
    health = JobHealth(
        name="made-up-job",
        planned=40,
        running=5,
        passed=1,
        failed=2,
        cannot_count=[f"reason {index}" for index in range(4)],
    )
    health.lost["ApiRateLimitError"] = 2
    health.lost["AgentSetupTimeoutError"] = 1
    health.exceptions["ApiRateLimitError"] = 2
    health.exceptions["AgentSetupTimeoutError"] = 1

    assert report(health) == [
        "made-up-job: 10 of 40 ended, 5 running, 0 cancelled for the resume",
        "  passed 1, failed 2, lost 3, can't count 4",
        "  exceptions: ApiRateLimitError 2, AgentSetupTimeoutError 1",
        "  lost by class: ApiRateLimitError 2, AgentSetupTimeoutError 1",
        "  can't count: reason 0",
        "  can't count: reason 1",
        "  can't count: reason 2",
        "  PROBLEM: 4 ended trials can't be counted",
        "  PROBLEM: 3 lost of 40 planned, over 1 in 40",
    ]


def test_a_healthy_batch_exits_zero(tmp_path: Path, capsys: pytest.CaptureFixture[str]):
    write_job(tmp_path, trials(3, "pass"), planned=10, name="first-job")
    write_job(tmp_path, trials(1, "fail", rewards={"reward": 0}), planned=10, name="second-job")

    assert main([str(tmp_path)]) == 0
    output = capsys.readouterr().out
    assert "first-job: 3 of 10 ended, 0 running, 0 cancelled for the resume" in output
    assert "second-job: 1 of 10 ended, 0 running, 0 cancelled for the resume" in output
    assert output.endswith("healthy: 2 jobs, no problem found\n")


def test_one_job_with_a_problem_makes_the_batch_exit_one(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    write_job(tmp_path, trials(3, "pass"), planned=10, name="first-job")
    write_job(
        tmp_path, trials(1, "crash", rewards=None, exception="RuntimeError"), name="second-job"
    )

    assert main([str(tmp_path)]) == 1
    output = capsys.readouterr().out
    assert "  PROBLEM: 1 ended trials can't be counted" in output
    assert output.endswith("PROBLEM in 1 of 2 jobs: second-job\n")


def test_a_batch_with_no_job_yet_exits_one(tmp_path: Path, capsys: pytest.CaptureFixture[str]):
    (tmp_path / ".hidden").mkdir()

    assert main([str(tmp_path)]) == 1
    assert capsys.readouterr().out == "PROBLEM: no job has started yet\n"


def test_a_jobs_path_that_is_not_a_folder_exits_one(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    assert main([str(tmp_path / "missing")]) == 1
    assert "is not a folder" in capsys.readouterr().err
