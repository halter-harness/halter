"""Tests for clearing trials whose sandbox failed to start, and only those."""

from datetime import UTC, datetime
from pathlib import Path

import pytest
from harbor.models.task.id import LocalTaskId
from harbor.models.trial.config import AgentConfig, TaskConfig, TrialConfig
from harbor.models.trial.result import AgentInfo, ExceptionInfo, TimingInfo, TrialResult

from halter_harness.unstarted_trials import main, unstarted_trials

START = datetime(2027, 1, 2, 3, 4, tzinfo=UTC)


def write_trial(
    job: Path, name: str, exception: str | None, agent_set_up: bool, agent_ran: bool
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
                occurred_at=START,
            )
            if exception
            else None
        ),
        agent_setup=TimingInfo(started_at=START) if agent_set_up else None,
        agent_execution=TimingInfo(started_at=START) if agent_ran else None,
    )
    folder = job / name
    folder.mkdir(parents=True)
    (folder / "result.json").write_text(result.model_dump_json())
    return folder


def test_only_a_sandbox_failure_before_the_agent_was_set_up_is_cleared(tmp_path: Path):
    job = tmp_path / "job"
    unstarted = write_trial(job, "a__pull-failed", "RuntimeError", False, False)
    write_trial(job, "b__timed-out-in-setup", "RuntimeError", True, False)
    write_trial(job, "c__timed-out-while-running", "RuntimeError", True, True)
    write_trial(job, "d__agent-failed", "NonZeroAgentExitCodeError", False, False)
    write_trial(job, "e__environment-timed-out", "EnvironmentStartTimeoutError", False, False)
    write_trial(job, "f__verifier-timed-out", "VerifierTimeoutError", False, False)
    write_trial(job, "g__solved", None, True, True)
    (job / "h__still-running").mkdir()
    (job / "i__torn").mkdir()
    (job / "i__torn" / "result.json").write_text("{not json")
    late = write_trial(job, "j__pull-failed", "RuntimeError", False, False)

    assert unstarted_trials(job) == [unstarted, late]


@pytest.mark.parametrize("agent_set_up, agent_ran", [(True, False), (False, True)])
def test_a_sandbox_failure_after_the_agent_began_is_kept(
    tmp_path: Path, agent_set_up: bool, agent_ran: bool
):
    job = tmp_path / "job"
    write_trial(job, "a__late-failure", "RuntimeError", agent_set_up, agent_ran)

    assert unstarted_trials(job) == []


def test_the_command_clears_unstarted_trials_and_keeps_the_rest(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    job = tmp_path / "job"
    write_trial(job, "a__pull-failed", "RuntimeError", False, False)
    kept = write_trial(job, "b__solved", None, True, True)

    status = main([str(job)])

    assert status == 0
    assert [path.name for path in job.iterdir()] == [kept.name]
    assert capsys.readouterr().out == (
        "unstarted_trials: cleared job/a__pull-failed, its sandbox failed to start\n"
    )


def test_the_command_refuses_a_missing_job_folder(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    status = main([str(tmp_path / "missing")])

    assert status == 1
    assert "is not a folder" in capsys.readouterr().err
