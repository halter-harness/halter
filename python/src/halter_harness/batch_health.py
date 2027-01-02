"""Count how each job of a batch is going, while it runs or after, so a failing batch is seen early.

For each job folder it counts the trials that ended and how each counts by the eval tool's own
table: passed, failed, lost, or one the table can't count. It also counts every exception class
Harbor recorded, since a session that ends at once is graded as a fail and looks healthy
otherwise. A trial whose result can't be read yet is still running, and one cancelled when its
job stopped waits for the job's resume. A comparison job is a problem when:

- any ended trial can't be counted, such as a class the table does not list;
- more than 1 in 40 of its planned trials were lost, or of its ended ones while its lock can't
  be read. A run is void past 1 in 20 of one arm's tries, and two arms share a job, so 1 in 40
  of the job is that limit if every lost try falls in the same arm. A job with more arms has a
  tighter limit for the same reason, such as 1 in 60 for three;
- 10 or more trials ended and none passed. A job of inspectors is never a problem for this, since
  it rebuilds work that failed.

A task-check job is shown with its counts and never a problem, since any reward or class is an
outcome of the check.
"""

import argparse
import sys
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass, field
from pathlib import Path

from halter_harness.error_classes import COUNTED_FOR_CLASS, Counted
from halter_harness.job_files import CARRIED_ON, CHECK_AGENTS, INSPECTOR
from halter_harness.job_folder import planned_trials, read_trial, trial_end

# One lost try in this many of an arm's own is the most a run can hold and not be void.
LOST_ONE_IN_OF_AN_ARM = 20
# The arms a job is taken to have when it has fewer, or when its lock can't be read.
FEWEST_ARMS = 2
# Ended trials after which a job with no pass is a problem rather than bad luck.
ENDED_BEFORE_A_PASS = 10
# Reasons shown for trials that can't be counted, so one bad class doesn't flood the output.
REASONS_SHOWN = 3


@dataclass
class JobHealth:
    """What one job's trials have done so far."""

    name: str
    planned: int | None
    arms: int = FEWEST_ARMS
    running: int = 0
    cancelled: int = 0
    task_check: bool = False
    begins_finished: bool = False
    """Whether its trials begin from finished tries. All of those may have failed before."""
    passed: int = 0
    failed: int = 0
    lost: Counter[str] = field(default_factory=Counter)
    exceptions: Counter[str] = field(default_factory=Counter)
    cannot_count: list[str] = field(default_factory=list)

    @property
    def ended(self) -> int:
        """Trials that wrote their result, counted or not."""
        return self.passed + self.failed + self.lost.total() + len(self.cannot_count)


def job_health(folder: Path) -> JobHealth:
    """Count one job folder's trials, ended or still running."""
    planned = planned_trials(folder)
    if planned is None:
        health = JobHealth(name=folder.name, planned=None)
    else:
        arms = max(planned.arms, FEWEST_ARMS)
        health = JobHealth(name=folder.name, planned=planned.trials, arms=arms)
    for trial_folder in sorted(folder.iterdir()):
        # Harbor keeps its own state in dot folders and never names a trial so.
        if not trial_folder.is_dir() or trial_folder.name.startswith("."):
            continue
        end = trial_end(trial_folder)
        if end is None:
            health.running += 1
            continue
        if end.agent_name in CHECK_AGENTS:
            health.task_check = True
        if end.agent_name in (INSPECTOR, CARRIED_ON):
            health.begins_finished = True
        if end.exception_class is not None:
            health.exceptions[end.exception_class] += 1
            if COUNTED_FOR_CLASS.get(end.exception_class) is Counted.UNFINISHED:
                health.cancelled += 1
                continue
        _count_ended(health, folder.name, trial_folder)
    return health


def _count_ended(health: JobHealth, job_name: str, trial_folder: Path) -> None:
    """Count one ended trial as passed, failed, lost, or one that can't be counted."""
    trial = read_trial(job_name, trial_folder)
    if isinstance(trial, str):
        # A result read a moment ago that is gone or torn now belongs to a trial starting over.
        if trial_end(trial_folder) is None:
            health.running += 1
        else:
            health.cannot_count.append(trial)
    elif trial.lost_class is not None:
        health.lost[trial.lost_class] += 1
    elif trial.reward == 1:
        health.passed += 1
    else:
        health.failed += 1


def problems(health: JobHealth) -> list[str]:
    """Why a job needs a look now, or nothing when it is going as a run should."""
    found: list[str] = []
    if health.task_check:
        return found
    if health.cannot_count:
        found.append(f"{len(health.cannot_count)} ended trials can't be counted")
    lost = health.lost.total()
    if health.planned is not None:
        base, of = health.planned, "planned"
    else:
        base, of = health.ended, "ended"
    lost_one_in = LOST_ONE_IN_OF_AN_ARM * health.arms
    if lost * lost_one_in > base:
        found.append(f"{lost} lost of {base} {of}, over 1 in {lost_one_in}")
    none_passed = health.ended >= ENDED_BEFORE_A_PASS and health.passed == 0
    if none_passed and not health.begins_finished:
        found.append(f"{health.ended} ended and none passed")
    return found


def report(health: JobHealth) -> list[str]:
    """The lines that show one job's counts and its problems."""
    planned = "?" if health.planned is None else str(health.planned)
    if health.task_check:
        return [
            f"{health.name}: task-check job, {health.ended} of {planned} ended, "
            f"{health.running} running, {health.cancelled} cancelled for the resume"
        ]
    lines = [
        f"{health.name}: {health.ended} of {planned} ended, {health.running} running, "
        f"{health.cancelled} cancelled for the resume",
        f"  passed {health.passed}, failed {health.failed}, lost {health.lost.total()}, "
        f"can't count {len(health.cannot_count)}",
    ]
    if health.exceptions:
        lines.append("  exceptions: " + _counts(health.exceptions))
    if health.lost:
        lines.append("  lost by class: " + _counts(health.lost))
    lines.extend(f"  can't count: {reason}" for reason in health.cannot_count[:REASONS_SHOWN])
    lines.extend(f"  PROBLEM: {problem}" for problem in problems(health))
    return lines


def _counts(counts: Counter[str]) -> str:
    """Classes with their counts, the most common first."""
    return ", ".join(f"{name} {count}" for name, count in counts.most_common())


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.batch_health JOBS` and print each job's counts.

    Exit 0 when no job has a problem, and 1 when one does or there is no job yet.
    """
    parser = argparse.ArgumentParser(prog="batch_health", description=__doc__)
    parser.add_argument("jobs", type=Path, help="the folder that holds the batch's job folders")
    arguments = parser.parse_args(argv)
    if not arguments.jobs.is_dir():
        print(f"batch_health: {arguments.jobs} is not a folder", file=sys.stderr)
        return 1
    folders = sorted(
        path for path in arguments.jobs.iterdir() if path.is_dir() and not path.name.startswith(".")
    )
    healths = [job_health(folder) for folder in folders]
    for health in healths:
        print("\n".join(report(health)))
    troubled = [health.name for health in healths if problems(health)]
    if not healths:
        print("PROBLEM: no job has started yet")
        return 1
    if troubled:
        print(f"PROBLEM in {len(troubled)} of {len(healths)} jobs: {', '.join(troubled)}")
        return 1
    print(f"healthy: {len(healths)} jobs, no problem found")
    return 0


if __name__ == "__main__":
    sys.exit(main())
