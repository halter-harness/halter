"""Clear the trials a crashed job run cut off, so the job's resume runs them again.

When `harbor run` itself dies part way, as when Harbor raised from inside its own loop, every
trial still running ends with a bare RuntimeError at that moment: its agent may have run, but
its grader never did. Harbor then leaves the job's result without an end time, which a run that
ended normally always writes. Those tries say nothing about the harness, so the batch clears them
before the job's resume, which runs every planned trial that has no folder.

A trial is cleared only when its RuntimeError came during this run and within a short time of
the last one, so a trial an earlier run ended is never touched, and nor is one a RuntimeError
ended well before the crash, such as a command in the sandbox that timed out. A cleared trial's
folder goes, with its record of what the agent did: Harbor's resume deletes any trial folder in
the job that has no result, so there is nowhere in the job to keep it.
"""

import argparse
import shutil
import sys
from collections.abc import Sequence
from datetime import UTC, datetime, timedelta
from pathlib import Path

from harbor.models.job.result import JobResult
from harbor.models.trial.result import TrialResult
from pydantic import ValidationError

# Harbor writes this file in a job's folder as it runs, and in a trial's folder when it ends.
RESULT_FILE = "result.json"

# The class Harbor gives a trial that a dying run ended.
CUT_OFF_CLASS = "RuntimeError"

# The trials a crash cut off all fail within this time of the last of them.
CRASH_WINDOW = timedelta(minutes=2)


def _ungraded_failures(job: Path, since: datetime) -> list[tuple[Path, datetime]]:
    """Each trial that a RuntimeError ended ungraded at or after `since`, with when, by name."""
    found: list[tuple[Path, datetime]] = []
    for trial in sorted(job.iterdir()):
        # Harbor keeps its own state in dot folders and never names a trial so.
        if not trial.is_dir() or trial.name.startswith("."):
            continue
        try:
            result = TrialResult.model_validate_json((trial / RESULT_FILE).read_text())
        except (OSError, UnicodeDecodeError, ValidationError):
            # A trial with no result is run again by the resume anyway, and a torn one is named
            # by the eval tool's reader when the job is counted.
            continue
        failure = result.exception_info
        if (
            failure is not None
            and failure.exception_type == CUT_OFF_CLASS
            and result.verifier_result is None
            and failure.occurred_at >= since
        ):
            found.append((trial, failure.occurred_at))
    return found


def run_died(job: Path) -> bool:
    """Say whether the job's last run started and ended without writing its end time."""
    try:
        return JobResult.model_validate_json((job / RESULT_FILE).read_text()).finished_at is None
    except (OSError, UnicodeDecodeError, ValidationError):
        # A run that died before its result was written started no trial.
        return False


def cut_off_trials(job: Path, since: datetime) -> list[Path]:
    """Return the trial folders a run that started at `since` and died part way cut off."""
    if not run_died(job):
        return []
    failures = _ungraded_failures(job, since)
    if not failures:
        return []
    crash = max(when for _, when in failures)
    return [trial for trial, when in failures if when >= crash - CRASH_WINDOW]


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.cut_off_trials JOB --since SECONDS` after its run failed."""
    parser = argparse.ArgumentParser(prog="cut_off_trials", description=__doc__)
    parser.add_argument("job", type=Path, help="the folder of the job whose run failed")
    parser.add_argument(
        "--since", type=int, required=True, help="when the run started, in Unix seconds"
    )
    arguments = parser.parse_args(argv)
    job: Path = arguments.job
    if not job.is_dir():
        print(f"cut_off_trials: {job} is not a folder", file=sys.stderr)
        return 1
    for trial in cut_off_trials(job, datetime.fromtimestamp(arguments.since, UTC)):
        shutil.rmtree(trial)
        print(f"cut_off_trials: cleared {job.name}/{trial.name}, the crashed run cut it off")
    return 0


if __name__ == "__main__":
    sys.exit(main())
