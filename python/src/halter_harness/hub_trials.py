"""Ask Harbor Hub whether a job whose archive it refused lacks only its job-level files.

Harbor uploads each trial of a job on its own, then the job's archive. Harbor Hub can refuse a
large job's archive after every trial is in, so the end of a batch asks Harbor Hub which trials
it holds, and whether it kept any archive of the job, before it decides what is still missing.
"""

import asyncio
from pathlib import Path

from harbor.api.client import create_client
from harbor.models.job.result import JobResult
from harbor.models.trial.result import TrialResult
from harbor_client.errors import ApiError

# Harbor writes this file in a job's folder and in each trial's folder when it ends.
RESULT_FILE = "result.json"


def local_trial_ids(job: Path) -> set[str]:
    """The ids of the trials in a job folder that have a result, the ones Harbor uploads.

    Raises OSError or ValueError when a result can't be read.
    """
    ids: set[str] = set()
    for trial in job.iterdir():
        # Harbor keeps its own state in dot folders and never names a trial so.
        if not trial.is_dir() or trial.name.startswith(".") or not (trial / RESULT_FILE).is_file():
            continue
        ids.add(str(TrialResult.model_validate_json((trial / RESULT_FILE).read_text()).id))
    return ids


async def _uploaded_ids(job_id: str) -> set[str]:
    """The ids of the job's trials whose archive Harbor Hub holds."""
    client = create_client(require_auth=True)
    ids: set[str] = set()
    async for summary in client.trials.list(job_id=job_id):
        trial = (await client.trials.get(trial_id=summary.id)).trial
        # A trial without its archive is a reservation an upload left part way.
        if trial.artifacts.get("archive"):
            ids.add(str(trial.id))
    return ids


async def _has_job_archive(job_id: str) -> bool:
    """Say whether Harbor Hub holds an archive of the job, as Harbor's own uploader asks."""
    client = create_client(require_auth=True)
    try:
        await client.jobs.get_artifact_download(job_id=job_id, artifact_type="archive")
    except ApiError as error:
        if error.status_code == 404:
            return False
        raise
    return True


def lacks_only_its_job_files(job: Path) -> bool:
    """Say whether Harbor Hub holds every trial the job folder has a result for, and no archive.

    Then an archive of the job's own files is all it lacks. An archive Harbor Hub kept from a
    refused upload can't be replaced, so a second upload would end without storing anything.
    False too when the job's result can't be read or Harbor Hub can't be asked, so a doubt
    keeps the server.
    """
    try:
        job_id = str(JobResult.model_validate_json((job / RESULT_FILE).read_text()).id)
        wanted = local_trial_ids(job)
        uploaded = asyncio.run(_uploaded_ids(job_id))
        has_archive = asyncio.run(_has_job_archive(job_id))
    # Any failure to read or to ask is a doubt, and a doubt keeps the server, so every kind is
    # caught: an unreadable file, Harbor Hub's own errors and its transport's.
    except Exception as error:  # noqa: BLE001
        print(f"halter-end-batch: {job.name}: Harbor Hub's trials not read: {type(error).__name__}")
        return False
    missing = wanted - uploaded
    if missing:
        print(f"halter-end-batch: {job.name}: {len(missing)} trials are not on Harbor Hub")
        return False
    if has_archive:
        print(
            f"halter-end-batch: {job.name}: Harbor Hub kept an archive of it that can't be replaced"
        )
        return False
    return True
