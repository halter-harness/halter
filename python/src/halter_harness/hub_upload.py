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
import hashlib
import json
import shutil
import sys
from collections.abc import Sequence
from pathlib import Path

from harbor.models.job.config import JobConfig
from harbor.models.job.result import JobResult
from harbor.upload.uploader import Uploader

from halter_harness.hub_trials import has_job_archive

# The job-level files Harbor puts in a job's archive beside its trials.
JOB_FILES = ("config.json", "lock.json", "result.json", "analysis.md", "job.log")
# Harbor keeps its own upload state in this dot folder of the job, and uploads nothing from it.
# The copy of the job's files is built here, so a retry finds the archive and the resume state
# Harbor left beside it, and asks Harbor Hub for the same upload again.
ARCHIVE_FOLDER = Path(".harbor-upload") / "job-files"
# Written in the job folder once Harbor Hub holds its archive, with each job file's sha256.
# Harbor Hub can't replace that archive, so a later upload can tell when it went stale.
ARCHIVED_MARK = ".halter-job-archive.json"


class StaleJobArchive(Exception):
    """Harbor Hub holds an archive of the job whose files differ from the job folder's."""


def job_file_hashes(job: Path) -> dict[str, str]:
    """Return the sha256 of each job-level file the job folder has, by name."""
    return {
        name: hashlib.sha256((job / name).read_bytes()).hexdigest()
        for name in JOB_FILES
        if (job / name).is_file()
    }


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
        """Send an archive of the job's own files once, and refuse a stale archive after that.

        Raises StaleJobArchive when Harbor Hub already holds an archive of the job and the job's
        files changed since it was sent, or no record of what was sent is left.
        """
        hashes = job_file_hashes(job_dir)
        if await has_job_archive(self._api, str(job_result.id)):
            mark = job_dir / ARCHIVED_MARK
            if not mark.is_file() or json.loads(mark.read_text()) != hashes:
                raise StaleJobArchive(job_dir.name)
            return
        alone = job_dir / ARCHIVE_FOLDER / job_dir.name
        alone.mkdir(parents=True, exist_ok=True)
        for name in JOB_FILES:
            if (job_dir / name).is_file():
                shutil.copy2(job_dir / name, alone / name)
        await super().finalize_job(
            alone, job_result=job_result, job_config=job_config, revision=revision
        )
        (job_dir / ARCHIVED_MARK).write_text(json.dumps(hashes))
        shutil.rmtree(job_dir / ARCHIVE_FOLDER)
        try:
            (job_dir / ARCHIVE_FOLDER.parent).rmdir()
        # Harbor may still keep state of its own there, and then the folder stays.
        except OSError:
            pass


def upload_job(job: Path) -> int:
    """Upload the job folder as a private job, and return how many of its trials failed.

    Trials Harbor Hub already holds are skipped, so a second run only adds what is missing. The
    job archive is sent only when no trial failed. Raises StaleJobArchive as finalize_job does,
    and whatever Harbor raises when Harbor Hub can't be reached or refuses the job.
    """
    result = asyncio.run(TrialsAloneUploader().upload_job(job, visibility="private"))
    return result.n_trials_failed


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.hub_upload JOB`. Exit 0 once every trial and the job are up."""
    parser = argparse.ArgumentParser(prog="halter-hub-upload", description=__doc__)
    parser.add_argument("job", type=Path, help="the job folder Harbor wrote")
    arguments = parser.parse_args(argv)
    name = arguments.job.name
    try:
        failed = upload_job(arguments.job)
    except StaleJobArchive:
        print(
            f"halter-hub-upload: {name}: its job files changed since Harbor Hub took its "
            "archive, which can't be replaced, so they must be copied by hand"
        )
        return 1
    # Harbor raises its own errors and its transport's; each one leaves the job unfinished on
    # Harbor Hub, and the caller keeps the server for it. Only the class and status are printed,
    # since an error's text can hold a signed upload address.
    except Exception as error:  # noqa: BLE001
        status = getattr(error, "status_code", None)
        print(f"halter-hub-upload: {name}: {type(error).__name__}, status {status}")
        return 1
    if failed:
        print(f"halter-hub-upload: {name}: {failed} trials failed to upload")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
