"""Decide, every few minutes while a batch runs, whether the batch should stop itself and end.

A timer on the batch server runs this, so a batch that fails while nobody is awake ends itself
instead of billing the server for hours. It counts only the job the batch is running now, named
in a file the batch writes before each job command, since stopping the batch can't help a job
that has ended, nor one an earlier batch left on the server.

It stops a batch only for trials that say the setup is broken: lost ones, such as a key the
model host refuses, and ones the eval tool can't count, such as a sandbox that failed to start.
When two or more of them pass 1 in 10 of the job's planned trials, the job is a problem. One alone
never is, since in a job of fewer than ten it says nothing of the setup. That is looser than
batch_health's limit for a person to look, since the job's resume runs lost tries again, and a
crashed job's cut-off trials are cleared for that resume. A job that fails every try it grades
is left to run: a hard task is not a broken batch.

One check with a problem only notes it. The batch stops when the next check finds a problem too,
so a moment that clears by itself never ends a batch. A check with no problem forgets an earlier
one.

Exit 0 to let the batch go on and 3 to stop it and end it.
"""

import argparse
import sys
from collections.abc import Sequence
from pathlib import Path

from halter_harness.batch_health import JobHealth, job_health, report

# One lost or uncountable trial in this many planned ones is the most a job may hold and go on.
WATCH_LOST_ONE_IN = 10
# The exit status that tells the timer to stop the batch and end it.
STOP = 3


def setup_problem(health: JobHealth) -> str | None:
    """Why the job's trials say the batch's setup is broken, or None when they don't."""
    if health.task_check:
        return None
    broken = health.lost.total() + len(health.cannot_count)
    if health.planned is not None:
        base, of = health.planned, "planned"
    else:
        base, of = health.ended, "ended"
    if broken <= 1 or broken * WATCH_LOST_ONE_IN <= base:
        return None
    return f"{broken} lost or can't be counted of {base} {of}, over 1 in {WATCH_LOST_ONE_IN}"


def running_job(current_job: Path) -> Path | None:
    """The job folder the batch runs now, or None between jobs and before the first starts."""
    try:
        named = current_job.read_text().strip()
    except FileNotFoundError:
        return None
    if not named or not Path(named).is_dir():
        return None
    return Path(named)


def watch(current_job: Path, earlier_problem: Path) -> int:
    """Check the running job once and say whether the batch should stop.

    `current_job` is the file that names the running job, and `earlier_problem` the file that
    remembers a problem from the last check.
    """
    job = running_job(current_job)
    if job is None:
        earlier_problem.unlink(missing_ok=True)
        print("waiting: no job is running")
        return 0
    health = job_health(job)
    print("\n".join(report(health)))
    problem = setup_problem(health)
    if problem is None:
        earlier_problem.unlink(missing_ok=True)
        print(f"going on: {health.name} has no setup problem")
        return 0
    if earlier_problem.exists():
        print(f"STOP: {health.name}: {problem}, on two checks in a row")
        return STOP
    earlier_problem.write_text(f"{health.name}: {problem}\n")
    print(f"PROBLEM: {health.name}: {problem}. The batch stops if the next check finds one too")
    return 0


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.batch_watch CURRENT_JOB EARLIER_PROBLEM` and say go or stop."""
    parser = argparse.ArgumentParser(prog="batch_watch", description=__doc__)
    parser.add_argument("current_job", type=Path, help="the file that names the running job")
    parser.add_argument(
        "earlier_problem", type=Path, help="the file that remembers a problem between checks"
    )
    arguments = parser.parse_args(argv)
    return watch(arguments.current_job, arguments.earlier_problem)


if __name__ == "__main__":
    sys.exit(main())
