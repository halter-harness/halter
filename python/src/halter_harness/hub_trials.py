"""Ask Harbor Hub whether it holds a whole job: every ended trial and the job's archive.

An upload's exit status is Harbor's word for it. The server holds the only other copy of the
jobs, so the end of a batch asks Harbor Hub itself before the server is deleted.
"""

import asyncio
from pathlib import Path

from harbor.api.client import create_client
from harbor.models.job.result import JobResult
from harbor.models.trial.result import TrialResult
from harbor_client import AsyncHarborAPIClient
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


async def has_job_archive(client: AsyncHarborAPIClient, job_id: str) -> bool:
    """Say whether Harbor Hub holds an archive of the job, as Harbor's own uploader asks.

    Raises Harbor Hub's own errors other than not found, and its transport's.
    """
    try:
        await client.jobs.get_artifact_download(job_id=job_id, artifact_type="archive")
    except ApiError as error:
        if error.status_code == 404:
            return False
        raise
    return True


def holds_whole_job(job: Path) -> bool:
    """Say whether Harbor Hub holds every trial the job folder has a result for, and its archive.

    Only then is the job safe on Harbor Hub without the folder. False when anything is missing,
    and also when the job's result can't be read or Harbor Hub can't be asked, so a doubt keeps
    the server. Each False is explained in one printed line naming the job.
    """
    try:
        job_id = str(JobResult.model_validate_json((job / RESULT_FILE).read_text()).id)
        wanted = local_trial_ids(job)
        uploaded = asyncio.run(_uploaded_ids(job_id))
        has_archive = asyncio.run(has_job_archive(create_client(require_auth=True), job_id))
    # Any failure to read or to ask is a doubt, and a doubt keeps the server, so every kind is
    # caught: an unreadable file, Harbor Hub's own errors and its transport's.
    except Exception as error:  # noqa: BLE001
        print(f"halter-end-batch: {job.name}: Harbor Hub not asked: {type(error).__name__}")
        return False
    missing = wanted - uploaded
    if missing:
        print(f"halter-end-batch: {job.name}: {len(missing)} trials are not on Harbor Hub")
        return False
    if not has_archive:
        print(f"halter-end-batch: {job.name}: Harbor Hub holds no archive of the job")
        return False
    return True
