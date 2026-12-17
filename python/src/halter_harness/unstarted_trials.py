"""Clear the trials of a job whose sandbox failed to start, so the job's resume runs them again.

Harbor ends a trial with a bare RuntimeError when its sandbox can't start, as when the image
registry answers a pull with a server error. The same class also covers failures after the agent
started, such as a command in the sandbox that timed out, and those tries must stay as they are.
So a trial is cleared only when it ended with that class before its agent was set up. Harbor's
resume runs every planned trial that has no folder, so a cleared trial runs again there.
"""

import argparse
import shutil
import sys
from collections.abc import Sequence
from pathlib import Path

from harbor.models.trial.result import TrialResult
from pydantic import ValidationError

# Harbor writes this file in a trial's folder when the trial ends.
RESULT_FILE = "result.json"

# The class Harbor gives a sandbox that failed to start, among other failures.
SANDBOX_FAILURE_CLASS = "RuntimeError"


def failed_to_start(result: TrialResult) -> bool:
    """Say whether a trial ended with a sandbox failure before its agent was set up."""
    return (
        result.exception_info is not None
        and result.exception_info.exception_type == SANDBOX_FAILURE_CLASS
        and result.agent_setup is None
        and result.agent_execution is None
    )


def unstarted_trials(job: Path) -> list[Path]:
    """Return the trial folders of a job whose sandbox failed to start, by name."""
    found: list[Path] = []
    for trial in sorted(path for path in job.iterdir() if path.is_dir()):
        try:
            result = TrialResult.model_validate_json((trial / RESULT_FILE).read_text())
        except (OSError, UnicodeDecodeError, ValidationError):
            # A trial without a readable result has no class to judge, and the eval tool's
            # reader names it when the job is counted.
            continue
        if failed_to_start(result):
            found.append(trial)
    return found


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.unstarted_trials JOB...` and clear each unstarted trial."""
    parser = argparse.ArgumentParser(prog="unstarted_trials", description=__doc__)
    parser.add_argument("jobs", type=Path, nargs="+", help="job folders Harbor wrote")
    arguments = parser.parse_args(argv)
    for job in arguments.jobs:
        if not job.is_dir():
            print(f"unstarted_trials: {job} is not a folder", file=sys.stderr)
            return 1
        for trial in unstarted_trials(job):
            shutil.rmtree(trial)
            print(f"unstarted_trials: cleared {job.name}/{trial.name}, its sandbox failed to start")
    return 0


if __name__ == "__main__":
    sys.exit(main())
