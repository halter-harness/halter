"""Sort the trials of an experiment's Harbor jobs by task and arm, refusing what wasn't planned.

Each job runs one benchmark with both arms, and each trial names its arm by the agent's name.
"""

from collections import Counter, defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass

from halter_harness.job_folder import Job, Trial
from halter_harness.paired_tasks import Arm
from halter_harness.planned_tasks import PlannedTask


@dataclass(frozen=True)
class JobBenchmark:
    """One job and the benchmark its tasks belong to."""

    job: Job
    benchmark: str


@dataclass(frozen=True)
class SortedTrials:
    """Every trial of an experiment under its task and arm, and the jobs they came from."""

    by_task_and_arm: Mapping[tuple[PlannedTask, Arm], tuple[Trial, ...]]
    jobs: tuple[JobBenchmark, ...]
    harbor_version: str


def sorted_trials(
    jobs: Sequence[Job],
    tasks: Sequence[PlannedTask],
    agent_arms: Mapping[str, Arm],
    tries_per_task: int,
) -> SortedTrials | list[str]:
    """Sort the jobs' trials by planned task and arm, or list every reason they can't be counted.

    A trial is refused when its task is not one of the plan's, its digest differs from the split
    file's, or its agent is neither arm's. A job is refused when its tasks span two benchmarks or
    another job already ran its benchmark. Every planned task must have exactly the planned
    number of tries in each arm of `agent_arms`, and every job must name the same Harbor version.
    """
    task_of = {task.name: task for task in tasks}
    problems = [
        f"the plan's tasks share the name {name} across benchmarks"
        for name, count in Counter(task.name for task in tasks).items()
        if count > 1
    ]
    found: defaultdict[tuple[PlannedTask, Arm], list[Trial]] = defaultdict(list)
    for job in jobs:
        for trial in job.trials:
            placed = _place(trial, task_of, agent_arms)
            if isinstance(placed, str):
                problems.append(f"{job.name}: {placed}")
            else:
                found[placed].append(trial)
    benchmarks = _benchmarks_of_jobs(jobs, task_of)
    problems += [problem for problem in benchmarks if isinstance(problem, str)]
    arms = [arm for arm in Arm if arm in agent_arms.values()]
    problems += _missing_tries(found, tasks, arms, tries_per_task)
    version = _harbor_version(jobs)
    if isinstance(version, list) or problems:
        return problems + (version if isinstance(version, list) else [])
    return SortedTrials(
        by_task_and_arm={key: tuple(trials) for key, trials in found.items()},
        jobs=tuple(entry for entry in benchmarks if isinstance(entry, JobBenchmark)),
        harbor_version=version,
    )


def _place(
    trial: Trial, task_of: Mapping[str, PlannedTask], agent_arms: Mapping[str, Arm]
) -> tuple[PlannedTask, Arm] | str:
    """Return the planned task and arm of a trial, or why it has none."""
    task = task_of.get(trial.task_name)
    if task is None:
        return f"{trial.trial_name} ran {trial.task_name}, which is not one of the plan's tasks"
    if trial.task_digest != task.digest:
        return f"{trial.trial_name} ran {trial.task_name} with another digest than the split file's"
    arm = agent_arms.get(trial.agent_name)
    if arm is None:
        names = ", ".join(sorted(agent_arms))
        return f"{trial.trial_name} ran agent {trial.agent_name}, which is neither arm ({names})"
    return task, arm


def _benchmarks_of_jobs(
    jobs: Sequence[Job], task_of: Mapping[str, PlannedTask]
) -> list[JobBenchmark | str]:
    """Return each job with its one benchmark, or why it has none."""
    entries: list[JobBenchmark | str] = []
    ran: dict[str, str] = {}
    for job in jobs:
        benchmarks = sorted(
            {task_of[t.task_name].benchmark for t in job.trials if t.task_name in task_of}
        )
        if len(benchmarks) != 1:
            entries.append(f"{job.name}: holds tasks of {len(benchmarks)} benchmarks, not one")
            continue
        (benchmark,) = benchmarks
        if benchmark in ran:
            entries.append(f"{job.name}: ran {benchmark}, which {ran[benchmark]} ran as well")
            continue
        ran[benchmark] = job.name
        entries.append(JobBenchmark(job, benchmark))
    return entries


def _missing_tries(
    found: Mapping[tuple[PlannedTask, Arm], Sequence[Trial]],
    tasks: Sequence[PlannedTask],
    arms: Sequence[Arm],
    tries_per_task: int,
) -> list[str]:
    """Name each planned task and arm with another number of tries than the plan's."""
    return [
        f"{task.benchmark}/{task.name} has {len(found.get((task, arm), ()))} tries of the {arm}, "
        f"the plan {tries_per_task}"
        for task in tasks
        for arm in arms
        if len(found.get((task, arm), ())) != tries_per_task
    ]


def _harbor_version(jobs: Sequence[Job]) -> str | list[str]:
    """Return the one Harbor version every job ran, or why there isn't one."""
    unnamed = [
        f"{job.name}: its lock names no Harbor version" for job in jobs if not job.harbor_version
    ]
    if unnamed:
        return unnamed
    versions = sorted({job.harbor_version for job in jobs if job.harbor_version})
    if len(versions) != 1:
        return [f"the jobs ran Harbor versions {', '.join(versions)}, not one"]
    return versions[0]
