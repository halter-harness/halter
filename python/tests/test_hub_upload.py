"""Tests for uploading a job to Harbor Hub with an archive that holds no trial.

Harbor's own uploader runs here against a stand-in for Harbor Hub that keeps Hub's two rules
seen on real uploads: it refuses a job archive over a size limit, and once it has refused one,
it refuses any other archive for that job.
"""

import asyncio
import random
import tarfile
import uuid
from collections.abc import AsyncIterator
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
from harbor.models.job.config import JobConfig
from harbor.models.job.lock import TrialLock
from harbor.models.job.result import JobResult
from harbor.models.task.id import LocalTaskId
from harbor.models.trial.config import AgentConfig, TaskConfig, TrialConfig
from harbor.models.trial.result import AgentInfo, TrialResult
from harbor.upload import uploader as harbor_uploader
from harbor.upload.uploader import Uploader
from harbor_client.errors import ApiError, NotFoundError
from harbor_client.transfers import UploadFile

from halter_harness.hub_upload import TrialsAloneUploader, main

JOB_ID = "00000000-0000-4000-8000-000000000001"
# Far below Hub's real limit of about 100 MB, so a made-up job can pass it with a few trials.
ARCHIVE_LIMIT_BYTES = 40_000
TRIAL_BYTES = 30_000


class StandInHub:
    """A stand-in for Harbor Hub's client, as Harbor's uploader calls it."""

    def __init__(self) -> None:
        self.job: SimpleNamespace | None = None
        self.trials_held: dict[str, bool] = {}
        self.job_archive: list[str] | None = None
        self.job_archive_sends = 0
        self.open_request: str | None = None
        self.archive_failures = 0
        self.failing_trials: set[str] = set()
        self.jobs = SimpleNamespace(
            get=self._get_job,
            import_results=self._import_results,
            get_sharing=self._get_sharing,
            get_artifact_download=self._job_archive,
        )
        self.organizations = SimpleNamespace(get=self._organization)
        self.trials = SimpleNamespace(
            list=self._list_trials, get=self._get_trial, create=self._create_trial
        )
        self.transfers = SimpleNamespace(upload=self._upload, resume_urls={})

    async def _get_job(self, *, job_id: str) -> SimpleNamespace:
        if self.job is None:
            raise NotFoundError()
        return SimpleNamespace(job=self.job)

    async def _import_results(self, **fields: Any) -> None:
        self.job = SimpleNamespace(
            id=fields["job_id"],
            name=fields["job_name"],
            config=fields["config"],
            started_at=fields["started_at"],
        )

    async def _get_sharing(self, *, job_id: str) -> SimpleNamespace:
        return SimpleNamespace(
            owner_organization=SimpleNamespace(id="made-up-org"), visibility="private"
        )

    async def _organization(self, *, organization_id: str) -> SimpleNamespace:
        return made_up_organization()

    async def _job_archive(self, *, job_id: str, artifact_type: str) -> object:
        if self.job_archive is None:
            raise NotFoundError()
        return object()

    async def _list_trials(self, *, job_id: str) -> AsyncIterator[SimpleNamespace]:
        for trial_id in self.trials_held:
            yield SimpleNamespace(id=trial_id)

    async def _get_trial(self, *, trial_id: str) -> SimpleNamespace:
        if trial_id not in self.trials_held:
            raise NotFoundError()
        archive = "trial.tar.gz" if self.trials_held[trial_id] else None
        return SimpleNamespace(trial=SimpleNamespace(id=trial_id, artifacts={"archive": archive}))

    async def _create_trial(self, **metadata: Any) -> None:
        self.trials_held.setdefault(metadata["trial_id"], False)

    async def _upload(
        self,
        *,
        kind: str,
        resource_id: str,
        request_id: str,
        metadata: dict[str, Any],
        files: list[UploadFile],
        protocol: str,
    ) -> None:
        archive = next(file.source for file in files if file.role == "archive")
        if kind == "trial":
            if resource_id in self.failing_trials:
                raise ApiError(status=500, status_code=500)
            self.trials_held[resource_id] = True
            return
        # Hub opens an upload per job and request, and only the same request may finish it.
        if self.open_request is not None and request_id != self.open_request:
            raise ApiError(status=409, status_code=409)
        if self.job_archive is not None:
            raise ApiError(status=409, status_code=409)
        self.open_request = request_id
        if self.archive_failures:
            self.archive_failures -= 1
            raise ApiError(status=500, status_code=500)
        if archive.stat().st_size > ARCHIVE_LIMIT_BYTES:
            raise ApiError(status=546, status_code=546)
        with tarfile.open(archive) as packed:
            self.job_archive = sorted(packed.getnames())
        self.job_archive_sends += 1
        self.open_request = None


def made_up_organization() -> SimpleNamespace:
    return SimpleNamespace(
        id="made-up-org",
        model_dump=lambda **_: {"id": "made-up-org", "name": "made-up", "kind": "personal"},
    )


@pytest.fixture
def hub(monkeypatch: pytest.MonkeyPatch) -> StandInHub:
    stand_in = StandInHub()

    async def resolve_owner_organization(api: object, org: str | None) -> SimpleNamespace:
        return made_up_organization()

    monkeypatch.setattr(harbor_uploader, "create_client", lambda **_: stand_in)
    monkeypatch.setattr(harbor_uploader, "require_api_credential", lambda: None)
    monkeypatch.setattr(harbor_uploader, "resolve_owner_organization", resolve_owner_organization)
    return stand_in


def write_job(root: Path, trials: int) -> Path:
    """A made-up job folder with its job files and `trials` ended trials of random-looking bytes."""
    job = root / "made-up-job"
    job.mkdir()
    (job / "config.json").write_text(JobConfig(job_name=job.name).model_dump_json())
    (job / "result.json").write_text(
        JobResult(
            id=uuid.UUID(JOB_ID),
            started_at="2027-01-02T03:04:05Z",  # type: ignore[arg-type]
            n_total_trials=trials,
            stats={},  # type: ignore[arg-type]
        ).model_dump_json()
    )
    (job / "lock.json").write_text('{"made-up": "lock"}')
    (job / "job.log").write_text("made-up log\n")
    for number in range(trials):
        write_trial(job, f"task-{number}__aaaaaaa", uuid.UUID(int=number + 16))
    (job / "task-9__running").mkdir()
    return job


def write_trial(job: Path, name: str, trial_id: uuid.UUID) -> None:
    trial = job / name
    (trial / "agent").mkdir(parents=True)
    task = Path("tasks") / "made-up-task"
    (trial / "result.json").write_text(
        TrialResult(
            id=trial_id,
            task_name="made-up-task",
            trial_name=name,
            trial_uri=f"file:///jobs/made-up-job/{name}",
            task_id=LocalTaskId(path=task),
            task_checksum="unused",
            config=TrialConfig(
                task=TaskConfig(path=task), agent=AgentConfig(name="oracle"), trial_name=name
            ),
            agent_info=AgentInfo(name="oracle", version="0.1.0"),
        ).model_dump_json()
    )
    (trial / "lock.json").write_text(
        TrialLock.model_validate(
            {
                "task": {"name": "made-up-task", "type": "local", "digest": "sha256:" + "0" * 64},
                "agent": {"name": "oracle"},
                "environment": {"type": "docker"},
                "verifier": {},
            }
        ).model_dump_json()
    )
    # Bytes that don't compress, so the job's archive grows with its trials as a real one does.
    (trial / "agent" / "output.bin").write_bytes(random.Random(trial_id.int).randbytes(TRIAL_BYTES))


def upload(uploader: Uploader, job: Path) -> Any:
    return asyncio.run(uploader.upload_job(job, visibility="private"))


def test_the_stand_in_refuses_harbors_own_archive_of_a_large_job(tmp_path: Path, hub: StandInHub):
    job = write_job(tmp_path, trials=3)

    with pytest.raises(ApiError) as refused:
        upload(Uploader(), job)

    assert refused.value.status_code == 546
    assert hub.job_archive is None


def test_a_large_job_goes_up_with_an_archive_of_its_own_files_only(tmp_path: Path, hub: StandInHub):
    job = write_job(tmp_path, trials=3)

    result = upload(TrialsAloneUploader(), job)

    assert result.n_trials_failed == 0
    assert hub.trials_held == {str(uuid.UUID(int=number + 16)): True for number in range(3)}
    assert hub.job_archive == [
        "made-up-job/config.json",
        "made-up-job/job.log",
        "made-up-job/lock.json",
        "made-up-job/result.json",
    ]


def test_the_job_folder_gains_only_the_record_of_its_archive(tmp_path: Path, hub: StandInHub):
    job = write_job(tmp_path, trials=1)
    before = {
        str(path.relative_to(job)): path.read_bytes() for path in job.rglob("*") if path.is_file()
    }

    upload(TrialsAloneUploader(), job)

    after = {
        str(path.relative_to(job)): path.read_bytes() for path in job.rglob("*") if path.is_file()
    }
    assert after.pop(".halter-job-archive.json")
    assert after == before


def test_a_job_whose_archive_hub_refused_cant_go_up_another_way(tmp_path: Path, hub: StandInHub):
    job = write_job(tmp_path, trials=3)
    with pytest.raises(ApiError):
        upload(Uploader(), job)

    with pytest.raises(ApiError) as refused:
        upload(TrialsAloneUploader(), job)

    assert refused.value.status_code == 409


def test_the_command_exits_0_once_every_trial_and_the_job_are_up(tmp_path: Path, hub: StandInHub):
    assert main([str(write_job(tmp_path, trials=2))]) == 0
    assert hub.job_archive is not None


def test_the_command_names_the_job_and_sends_no_archive_when_a_trial_fails(
    tmp_path: Path, hub: StandInHub, capsys: pytest.CaptureFixture[str]
):
    job = write_job(tmp_path, trials=2)
    hub.failing_trials.add(str(uuid.UUID(int=17)))

    assert main([str(job)]) == 1
    assert hub.job_archive is None
    assert capsys.readouterr().out == (
        "halter-hub-upload: made-up-job: 1 trials failed to upload\n"
    )


def test_the_command_names_the_job_and_the_error_when_hub_refuses_it(
    tmp_path: Path, hub: StandInHub, capsys: pytest.CaptureFixture[str]
):
    job = write_job(tmp_path, trials=3)
    hub.open_request = "an-earlier-upload"

    assert main([str(job)]) == 1
    assert capsys.readouterr().out == "halter-hub-upload: made-up-job: ApiError, status 409\n"


def test_a_second_run_sends_neither_the_trials_nor_the_archive_again(
    tmp_path: Path, hub: StandInHub
):
    job = write_job(tmp_path, trials=2)
    assert main([str(job)]) == 0
    hub.failing_trials.update(hub.trials_held)

    assert main([str(job)]) == 0
    assert hub.job_archive_sends == 1


def test_an_archive_upload_cut_off_once_finishes_on_the_next_run(tmp_path: Path, hub: StandInHub):
    job = write_job(tmp_path, trials=2)
    hub.archive_failures = 1

    assert main([str(job)]) == 1
    assert main([str(job)]) == 0
    assert hub.job_archive is not None
    assert not (job / ".harbor-upload").exists()


def test_job_files_changed_since_hub_took_the_archive_keep_the_job_unfinished(
    tmp_path: Path, hub: StandInHub, capsys: pytest.CaptureFixture[str]
):
    job = write_job(tmp_path, trials=1)
    assert main([str(job)]) == 0
    (job / "job.log").write_text("made-up log, with a line added later\n")

    assert main([str(job)]) == 1
    assert capsys.readouterr().out == (
        "halter-hub-upload: made-up-job: its job files changed since Harbor Hub took its "
        "archive, which can't be replaced, so they must be copied by hand\n"
    )


def test_an_archive_on_hub_with_no_record_of_what_was_sent_keeps_the_job_unfinished(
    tmp_path: Path, hub: StandInHub
):
    job = write_job(tmp_path, trials=1)
    assert main([str(job)]) == 0
    (job / ".halter-job-archive.json").unlink()

    assert main([str(job)]) == 1


def test_state_harbor_keeps_beside_the_archive_copy_is_left_in_place(
    tmp_path: Path, hub: StandInHub
):
    job = write_job(tmp_path, trials=1)
    (job / ".harbor-upload").mkdir()
    (job / ".harbor-upload" / "made-up-state").write_text("kept")

    assert main([str(job)]) == 0
    assert (job / ".harbor-upload" / "made-up-state").read_text() == "kept"
    assert not (job / ".harbor-upload" / "job-files").exists()
