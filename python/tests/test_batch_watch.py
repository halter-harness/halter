"""Tests for the batch's own watch, which stops a batch whose running job shows a broken setup."""

from pathlib import Path

import pytest
from test_batch_health import trials
from test_job_folder import write_job, write_trial

from halter_harness.batch_watch import STOP, main, watch

REFUSED = {"rewards": None, "exception": "AgentAuthenticationError"}
NO_SANDBOX = {"rewards": None, "exception": "RuntimeError"}


def running(tmp_path: Path, job: Path) -> Path:
    """The file the batch writes to name `job` as the one it runs now."""
    current = tmp_path / "current-job"
    current.write_text(f"{job}\n")
    return current


def test_a_first_problem_is_noted_and_a_second_in_a_row_stops_the_batch(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    job = write_job(tmp_path, trials(5, "lost", **REFUSED), planned=40, name="refused-key")
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    first = capsys.readouterr().out
    assert "refused-key: 5 of 40 ended" in first
    assert first.endswith(
        "PROBLEM: refused-key: 5 lost or can't be counted of 40 planned, over 1 in 10. "
        "The batch stops if the next check finds one too\n"
    )
    assert earlier.exists()

    assert watch(current, earlier) == STOP
    assert capsys.readouterr().out.endswith(
        "STOP: refused-key: 5 lost or can't be counted of 40 planned, over 1 in 10, "
        "on two checks in a row\n"
    )


def test_trials_the_eval_tool_cant_count_stop_the_batch_like_lost_ones(tmp_path: Path):
    job = write_job(tmp_path, trials(3, "pull", **NO_SANDBOX) + trials(2, "lost", **REFUSED))
    (job / "lock.json").unlink()
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    assert watch(current, earlier) == STOP


def test_one_in_ten_go_on_since_the_resume_runs_them_again(tmp_path: Path):
    job = write_job(
        tmp_path,
        trials(34, "pass") + trials(3, "lost", **REFUSED) + trials(1, "cut", **NO_SANDBOX),
        planned=40,
    )
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    assert watch(current, earlier) == 0
    assert not earlier.exists()


@pytest.mark.parametrize(("broken", "second"), [(1, 0), (2, STOP)])
def test_in_a_small_job_one_broken_trial_goes_on_and_two_stop_it(
    tmp_path: Path, broken: int, second: int
):
    job = write_job(tmp_path, trials(broken, "pull", **NO_SANDBOX), planned=8)
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    assert watch(current, earlier) == second


def test_a_job_that_fails_every_graded_try_is_left_to_run(tmp_path: Path):
    job = write_job(tmp_path, trials(20, "fail", rewards={"reward": 0}), planned=40)
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    assert watch(current, earlier) == 0


def test_a_task_check_job_never_stops_the_batch(tmp_path: Path):
    job = write_job(tmp_path, trials(5, "crash", agent="oracle", **NO_SANDBOX), planned=10)
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    assert watch(current, earlier) == 0


def test_a_problem_that_clears_before_the_next_check_is_forgotten(tmp_path: Path):
    job = write_job(tmp_path, trials(5, "cut", **NO_SANDBOX), planned=40)
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    for trial in job.glob("cut-*"):
        for file in trial.iterdir():
            file.unlink()
        trial.rmdir()
    assert watch(current, earlier) == 0
    assert not earlier.exists()
    for trial in trials(5, "cut", **NO_SANDBOX):
        write_trial(job, trial)
    assert watch(current, earlier) == 0
    assert earlier.exists()


def test_only_the_running_job_counts_not_one_that_has_ended(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    write_job(tmp_path, trials(10, "lost", **REFUSED), planned=40, name="ended-job")
    now = write_job(tmp_path, trials(3, "pass"), planned=40, name="running-job")
    current, earlier = running(tmp_path, now), tmp_path / "watch-problem"

    assert watch(current, earlier) == 0
    assert watch(current, earlier) == 0
    output = capsys.readouterr().out
    assert "ended-job" not in output
    assert output.endswith("going on: running-job has no setup problem\n")


@pytest.mark.parametrize("named", [None, "", "missing-job"], ids=["no-file", "empty", "gone"])
def test_with_no_job_running_the_watch_waits_and_forgets_an_earlier_problem(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], named: str | None
):
    current, earlier = tmp_path / "current-job", tmp_path / "watch-problem"
    if named is not None:
        current.write_text(str(tmp_path / named) if named else "")
    earlier.write_text("a problem\n")

    assert watch(current, earlier) == 0
    assert not earlier.exists()
    assert watch(current, earlier) == 0
    assert capsys.readouterr().out == "waiting: no job is running\n" * 2


def test_the_command_reads_its_two_paths_and_stops_with_the_status_the_batch_script_reads(
    tmp_path: Path,
):
    job = write_job(tmp_path, trials(5, "lost", **REFUSED), planned=40)
    current, earlier = running(tmp_path, job), tmp_path / "watch-problem"

    assert main([str(current), str(earlier)]) == 0
    # scripts/run-batch.sh ends the batch on this status and on no other.
    assert main([str(current), str(earlier)]) == STOP == 3
