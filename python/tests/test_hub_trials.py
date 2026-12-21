"""Tests for reading which trials of a job Harbor Hub holds, with Harbor Hub stood in for."""

import uuid
from collections.abc import AsyncIterator
from pathlib import Path
from types import SimpleNamespace

import pytest
from harbor.models.task.id import LocalTaskId
from harbor.models.trial.config import AgentConfig, TaskConfig, TrialConfig
from harbor.models.trial.result import AgentInfo, TrialResult
from harbor_client.errors import ApiError, NotFoundError

from halter_harness import hub_trials
from halter_harness.hub_trials import holds_whole_job, local_trial_ids

JOB_ID = "00000000-0000-4000-8000-000000000001"
TRIAL_A = "00000000-0000-4000-8000-00000000000a"
TRIAL_B = "00000000-0000-4000-8000-00000000000b"


def write_job(root: Path) -> Path:
    """A job folder whose result names its id, with two ended trials and one still running."""
    job = root / "made-up-job"
    job.mkdir()
    (job / "result.json").write_text(
        f'{{"id": "{JOB_ID}", "started_at": "2027-01-02T03:04:05Z", "n_total_trials": 3, '
        '"stats": {}}'
    )
    for name, trial_id in (("task-a__aaaaaaa", TRIAL_A), ("task-b__bbbbbbb", TRIAL_B)):
        (job / name).mkdir()
        (job / name / "result.json").write_text(trial_result(name, trial_id))
    (job / "task-c__ccccccc").mkdir()
    (job / ".harbor-upload").mkdir()
    return job


def trial_result(name: str, trial_id: str) -> str:
    return TrialResult(
        id=uuid.UUID(trial_id),
        task_name="made-up-task",
        trial_name=name,
        trial_uri=f"file:///jobs/made-up-job/{name}",
        task_id=LocalTaskId(path=Path("tasks") / "made-up-task"),
        task_checksum="unused",
        config=TrialConfig(
            task=TaskConfig(path=Path("tasks") / "made-up-task"),
            agent=AgentConfig(name="oracle"),
            trial_name=name,
        ),
        agent_info=AgentInfo(name="oracle", version="0.1.0"),
    ).model_dump_json()


class StandInHub:
    """A stand-in for Harbor Hub's client: the trials it lists, and the archives it holds.

    `job_archive` is True, False, or an error to raise when asked for the job's archive.
    """

    def __init__(self, trials: dict[str, bool], job_archive: bool | Exception = False) -> None:
        self.held = trials
        self.job_archive = job_archive
        self.asked: list[str] = []
        self.trials = SimpleNamespace(list=self._list, get=self._get)
        self.jobs = SimpleNamespace(get_artifact_download=self._job_archive)

    async def _list(self, *, job_id: str) -> AsyncIterator[SimpleNamespace]:
        self.asked.append(job_id)
        for trial_id in self.held:
            yield SimpleNamespace(id=trial_id)

    async def _get(self, *, trial_id: str) -> SimpleNamespace:
        archive = "trials/archive.tar.gz" if self.held[trial_id] else None
        return SimpleNamespace(trial=SimpleNamespace(id=trial_id, artifacts={"archive": archive}))

    async def _job_archive(self, *, job_id: str, artifact_type: str) -> object:
        assert (job_id, artifact_type) == (JOB_ID, "archive")
        if isinstance(self.job_archive, Exception):
            raise self.job_archive
        if not self.job_archive:
            raise NotFoundError()
        return object()


def hub_holding(monkeypatch: pytest.MonkeyPatch, hub: StandInHub) -> StandInHub:
    def create_client(*, require_auth: bool) -> StandInHub:
        assert require_auth
        return hub

    monkeypatch.setattr(hub_trials, "create_client", create_client)
    return hub


def test_the_local_trials_are_those_with_a_result(tmp_path: Path):
    assert local_trial_ids(write_job(tmp_path)) == {TRIAL_A, TRIAL_B}


def test_a_job_whose_every_ended_trial_and_archive_are_on_hub_is_held_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    other = "00000000-0000-4000-8000-0000000000ff"
    hub = StandInHub({TRIAL_A: True, TRIAL_B: True, other: True}, job_archive=True)
    hub_holding(monkeypatch, hub)

    assert holds_whole_job(write_job(tmp_path))
    assert hub.asked == [JOB_ID]


def test_a_trial_hub_holds_without_its_archive_is_not_on_hub(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    hub_holding(monkeypatch, StandInHub({TRIAL_A: True, TRIAL_B: False}, job_archive=True))

    assert not holds_whole_job(write_job(tmp_path))
    assert capsys.readouterr().out == (
        "halter-end-batch: made-up-job: 1 trials are not on Harbor Hub\n"
    )


def test_a_trial_hub_does_not_list_is_not_on_hub(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    hub_holding(monkeypatch, StandInHub({TRIAL_A: True}, job_archive=True))

    assert not holds_whole_job(write_job(tmp_path))
    assert capsys.readouterr().out == (
        "halter-end-batch: made-up-job: 1 trials are not on Harbor Hub\n"
    )


def test_a_job_with_every_trial_but_no_archive_is_not_held_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    hub_holding(monkeypatch, StandInHub({TRIAL_A: True, TRIAL_B: True}))

    assert not holds_whole_job(write_job(tmp_path))
    assert capsys.readouterr().out == (
        "halter-end-batch: made-up-job: Harbor Hub holds no archive of the job\n"
    )


@pytest.mark.parametrize(
    "error", [ConnectionError("made-up"), ApiError(status=401, status_code=401)], ids=str
)
def test_a_hub_that_cant_be_asked_is_a_doubt(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    error: Exception,
):
    hub_holding(monkeypatch, StandInHub({TRIAL_A: True, TRIAL_B: True}, job_archive=error))

    assert not holds_whole_job(write_job(tmp_path))
    assert capsys.readouterr().out == (
        f"halter-end-batch: made-up-job: Harbor Hub not asked: {type(error).__name__}\n"
    )


def test_a_job_result_that_cant_be_read_is_a_doubt(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    hub_holding(monkeypatch, StandInHub({TRIAL_A: True, TRIAL_B: True}, job_archive=True))
    job = write_job(tmp_path)
    (job / "result.json").write_text("{")

    assert not holds_whole_job(job)


def test_a_trial_result_that_cant_be_read_is_a_doubt(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    hub_holding(monkeypatch, StandInHub({TRIAL_A: True, TRIAL_B: True}, job_archive=True))
    job = write_job(tmp_path)
    (job / "task-b__bbbbbbb" / "result.json").write_text("{")

    assert not holds_whole_job(job)
