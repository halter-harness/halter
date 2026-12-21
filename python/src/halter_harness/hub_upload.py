"""Upload one job folder to Harbor Hub with a job archive that holds no trial.

Harbor uploads each trial of a job on its own, then packs the job's files and every trial again
into one job archive. Harbor Hub refuses that archive once it passes about 100 MB, and a job of
240 DeepSWE trials packs to about 160 MB. The refused upload stays open on Harbor Hub and blocks
any other archive for that job. So the job archive sent here holds only the job's own files,
which stay small however many trials the job has, and `harbor jobs download` fetches each trial
on its own beside it.
"""

import argparse
import asyncio
import shutil
import sys
import tempfile
from collections.abc import Sequence
from pathlib import Path

from harbor.models.job.config import JobConfig
from harbor.models.job.result import JobResult
from harbor.upload.uploader import Uploader

# The job-level files Harbor puts in a job's archive beside its trials.
JOB_FILES = ("config.json", "lock.json", "result.json", "analysis.md", "job.log")


class TrialsAloneUploader(Uploader):
    """Harbor's uploader, except that the job archive it sends holds only the job's own files."""

    async def finalize_job(
        self,
        job_dir: Path,
        *,
        job_result: JobResult,
        job_config: JobConfig,
        revision: str | None = None,
    ) -> None:
        """Send an archive of a copy of the job's own files, named as the job folder is."""
        with tempfile.TemporaryDirectory(prefix="halter-job-files-") as scratch:
            alone = Path(scratch) / job_dir.name
            alone.mkdir()
            for name in JOB_FILES:
                if (job_dir / name).is_file():
                    shutil.copy2(job_dir / name, alone / name)
            await super().finalize_job(
                alone, job_result=job_result, job_config=job_config, revision=revision
            )


def upload_job(job: Path) -> int:
    """Upload the job folder as a private job, and return how many of its trials failed.

    Trials Harbor Hub already holds are skipped, so a second run only adds what is missing. The
    job archive is sent only when no trial failed. Raises whatever Harbor raises when Harbor Hub
    can't be reached or refuses the job.
    """
    result = asyncio.run(TrialsAloneUploader().upload_job(job, visibility="private"))
    return result.n_trials_failed


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.hub_upload JOB`. Exit 0 once every trial and the job are up."""
    parser = argparse.ArgumentParser(prog="halter-hub-upload", description=__doc__)
    parser.add_argument("job", type=Path, help="the job folder Harbor wrote")
    arguments = parser.parse_args(argv)
    try:
        failed = upload_job(arguments.job)
    # Harbor raises its own errors and its transport's; each one leaves the job unfinished on
    # Harbor Hub, and the caller keeps the server for it.
    except Exception as error:  # noqa: BLE001
        print(f"halter-hub-upload: {arguments.job.name}: {type(error).__name__}: {error}")
        return 1
    if failed:
        print(f"halter-hub-upload: {arguments.job.name}: {failed} trials failed to upload")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
