"""Clear the trials a crashed job run cut off, so the job's resume runs them again.

When `harbor run` itself dies part way, as when Harbor raised from inside its own loop, every
trial still running ends ungraded at that moment: its agent may have run, but its grader never
did. Most end with a bare RuntimeError, but Harbor keeps a trial's first failure, so one whose
agent had just timed out keeps that class. Harbor then leaves the job's result without an end
time, which a run that ended normally always writes. Those tries say nothing about the harness,
so the batch clears them before the job's resume, which runs every planned trial that has no
folder.

A trial is cleared only when it ended ungraded, with a failure, during this run and within a
short time of the run's own end, so a trial an earlier run ended is never touched, and nor is
one that failed well before the crash, such as a command in the sandbox that timed out. One
that failed ungraded just before the crash is cleared too and runs again. A cleared trial's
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

# The trials a crash cut off all end within this time before the run's process does, since
# each stops its sandbox first.
CRASH_WINDOW = timedelta(minutes=10)


def _ended_ungraded(job: Path, start: datetime, end: datetime) -> list[Path]:
    """Each trial that ended with a failure and no grade between `start` and `end`, by name."""
    found: list[Path] = []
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
        if failure is None or result.verifier_result is not None:
            continue
        ended = result.finished_at or failure.occurred_at
        if start <= ended <= end:
            found.append(trial)
    return found


def run_died(job: Path) -> bool:
    """Say whether the job's last run started and ended without writing its end time."""
    try:
        return JobResult.model_validate_json((job / RESULT_FILE).read_text()).finished_at is None
    except (OSError, UnicodeDecodeError, ValidationError):
        # A run that died before its result was written started no trial.
        return False


def cut_off_trials(job: Path, started: datetime, died: datetime) -> list[Path]:
    """Return the trial folders a run that started at `started` and died at `died` cut off."""
    if not run_died(job):
        return []
    return _ended_ungraded(job, max(started, died - CRASH_WINDOW), died)


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.cut_off_trials JOB --started S --died S` after a failed run."""
    parser = argparse.ArgumentParser(prog="cut_off_trials", description=__doc__)
    parser.add_argument("job", type=Path, help="the folder of the job whose run failed")
    parser.add_argument(
        "--started", type=int, required=True, help="when the run started, in Unix seconds"
    )
    parser.add_argument(
        "--died", type=int, required=True, help="when the run's process ended, in Unix seconds"
    )
    arguments = parser.parse_args(argv)
    job: Path = arguments.job
    if not job.is_dir():
        print(f"cut_off_trials: {job} is not a folder", file=sys.stderr)
        return 1
    started = datetime.fromtimestamp(arguments.started, UTC)
    died = datetime.fromtimestamp(arguments.died, UTC)
    for trial in cut_off_trials(job, started, died):
        shutil.rmtree(trial)
        print(f"cut_off_trials: cleared {job.name}/{trial.name}, the crashed run cut it off")
    return 0


if __name__ == "__main__":
    sys.exit(main())
