"""Tests for clearing the trials a crashed job run cut off, and only those."""

from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest
from harbor.models.task.id import LocalTaskId
from harbor.models.trial.config import AgentConfig, TaskConfig, TrialConfig
from harbor.models.trial.result import AgentInfo, ExceptionInfo, TrialResult
from harbor.models.verifier.result import VerifierResult

from halter_harness.cut_off_trials import cut_off_trials, main

STARTED = datetime(2027, 1, 2, 3, 0, tzinfo=UTC)
DIED = datetime(2027, 1, 2, 4, 0, tzinfo=UTC)
WINDOW = timedelta(minutes=10)
SECOND = timedelta(seconds=1)


def write_job(root: Path, ended: datetime | None) -> Path:
    """A job folder whose result Harbor wrote as it ran, with its end time if the run ended."""
    job = root / "job"
    job.mkdir()
    end = f'"{ended.isoformat()}"' if ended else "null"
    (job / "result.json").write_text(
        f'{{"id": "00000000-0000-4000-8000-000000000001", "started_at": "{STARTED.isoformat()}", '
        f'"finished_at": {end}, "n_total_trials": 9, "stats": {{}}}}'
    )
    return job


def write_trial(
    job: Path,
    name: str,
    exception: str | None,
    graded: bool,
    ended: datetime,
    failed: datetime | None = None,
) -> Path:
    result = TrialResult(
        task_name="made-up-task",
        trial_name=name,
        trial_uri=f"file:///jobs/example/{name}",
        task_id=LocalTaskId(path=Path("tasks") / "made-up-task"),
        task_checksum="unused",
        config=TrialConfig(
            task=TaskConfig(path=Path("tasks") / "made-up-task"),
            agent=AgentConfig(name="oracle"),
            trial_name=name,
        ),
        agent_info=AgentInfo(name="oracle", version="0.1.0"),
        exception_info=(
            ExceptionInfo(
                exception_type=exception,
                exception_message="made up",
                exception_traceback="",
                occurred_at=failed or ended,
            )
            if exception
            else None
        ),
        verifier_result=VerifierResult(rewards={"reward": 0}) if graded else None,
        finished_at=ended,
    )
    folder = job / name
    folder.mkdir(parents=True)
    (folder / "result.json").write_text(result.model_dump_json())
    return folder


def test_only_trials_ended_ungraded_with_a_failure_near_the_death_are_cut_off(tmp_path: Path):
    job = write_job(tmp_path, ended=None)
    at_death = write_trial(job, "a__cut", "RuntimeError", False, DIED)
    at_window = write_trial(job, "b__cut-at-the-window", "RuntimeError", False, DIED - WINDOW)
    write_trial(job, "c__just-outside", "RuntimeError", False, DIED - WINDOW - SECOND)
    write_trial(job, "d__graded-then-failed", "RuntimeError", True, DIED)
    timed_out = write_trial(job, "e__agent-timed-out-then-cut", "AgentTimeoutError", False, DIED)
    write_trial(job, "f__solved", None, True, DIED)
    write_trial(job, "g__after-the-death", "RuntimeError", False, DIED + SECOND)
    write_trial(job, "g2__no-failure-no-grade", None, False, DIED)
    # Stopping a sandbox can take minutes, so a trial's end, not its failure, is what counts.
    slow_stop = write_trial(
        job, "g3__slow-stop", "RuntimeError", False, DIED, failed=DIED - 2 * WINDOW
    )
    (job / "h__still-running").mkdir()
    (job / "i__torn").mkdir()
    (job / "i__torn" / "result.json").write_text("{")
    (job / ".harbor-upload").mkdir()

    assert cut_off_trials(job, STARTED, DIED) == [at_death, at_window, timed_out, slow_stop]


def test_a_trial_an_earlier_run_ended_is_never_cut_off(tmp_path: Path):
    job = write_job(tmp_path, ended=None)
    started = DIED - timedelta(minutes=1)
    write_trial(job, "a__earlier-run", "RuntimeError", False, started - SECOND)
    at_start = write_trial(job, "b__this-run", "RuntimeError", False, started)

    assert cut_off_trials(job, started, DIED) == [at_start]
    assert cut_off_trials(job, started + SECOND, DIED) == []


def test_a_failure_long_before_a_death_with_no_cut_off_trial_is_kept(tmp_path: Path):
    job = write_job(tmp_path, ended=None)
    write_trial(
        job, "a__timed-out-an-hour-before", "RuntimeError", False, DIED - timedelta(hours=1)
    )

    assert cut_off_trials(job, STARTED, DIED) == []


@pytest.mark.parametrize("ended", [DIED, "no result"], ids=["ended", "never-started"])
def test_a_run_that_ended_or_never_started_cuts_nothing_off(tmp_path: Path, ended: datetime | str):
    job = write_job(tmp_path, ended=ended if isinstance(ended, datetime) else None)
    if ended == "no result":
        (job / "result.json").unlink()
    write_trial(job, "a__failed", "RuntimeError", False, DIED)

    assert cut_off_trials(job, STARTED, DIED) == []


def test_the_command_clears_each_cut_off_trial_and_names_it(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    job = write_job(tmp_path, ended=None)
    cut = write_trial(job, "a__cut", "RuntimeError", False, DIED)
    kept = write_trial(job, "b__solved", None, True, DIED)
    seconds = [str(int(STARTED.timestamp())), str(int(DIED.timestamp()))]

    assert main([str(job), "--started", seconds[0], "--died", seconds[1]]) == 0
    assert not cut.exists()
    assert kept.exists()
    assert capsys.readouterr().out == (
        "cut_off_trials: cleared job/a__cut, the crashed run cut it off\n"
    )


def test_the_command_refuses_a_job_that_is_not_a_folder(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    assert main([str(tmp_path / "missing"), "--started", "0", "--died", "0"]) == 1
    assert "is not a folder" in capsys.readouterr().err
