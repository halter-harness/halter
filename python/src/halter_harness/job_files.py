"""The Harbor job files of a plan: one per benchmark it runs, or one per dataset for checks.

Each file is checked by Harbor's own config model before it is returned, so a file Harbor would
refuse is never written.
"""

import math
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from harbor.models.job.config import JobConfig
from harbor.models.trial.error_policy import ERROR_POLICIES

from halter_harness.error_classes import COUNTED_FOR_CLASS, Counted
from halter_harness.kept_work import KeptAs

# Halter's own time cap is two hours, below DeepSWE's three, so the adapter's cap sits this far
# above the longest task limit in the job. Harbor then stops the adapter at each task's own
# limit, and the record closes as cancelled.
SECONDS_ABOVE_LONGEST_LIMIT = 600

# The board retries a lost try up to twice.
MOST_RETRIES = 2

# A DeepSWE trial takes 2 CPUs and 8 GB. Docker runs on a rented server with 24 threads and
# 128 GB, which fits 12 DeepSWE trials with room for the system.
TRIALS_AT_ONCE = {"daytona": 16, "docker": 12, "modal": 16}

# The adapter's named form for each arm of a comparison. Harbor stores the name with every trial
# and the eval tool reads the arm from it.
HALTER_FORM = {
    "baseline": "halter_harness.harbor_agent:HalterBaseline",
    "candidate": "halter_harness.harbor_agent:HalterCandidate",
}

# The adapter's form for the arms of a measurement, which are told apart by their profiles.
MEASURED_FORM = "halter_harness.harbor_agent:HalterAgent"

# Harbor's agents that do nothing and that run the task's own solution.
CHECK_AGENTS = ("nop", "oracle")
# The agent that inspects finished tries.
INSPECTOR = "halter-inspector"
# The agent that carries on the sessions of finished tries.
CARRIED_ON = "halter-carried-on"

# With retries on, Harbor also retries any class it doesn't know, so the file names the classes
# to retry: those the eval tool counts as lost and Harbor's own table marks as worth a retry.
RETRIED_CLASSES = tuple(
    sorted(
        name
        for name, counted in COUNTED_FOR_CLASS.items()
        if counted is Counted.LOST and name in ERROR_POLICIES and ERROR_POLICIES[name].should_retry
    )
)

# The trials the one resume a job may get runs again: every lost class that Harbor itself names,
# and the cancelled trials of a job that was stopped. Harbor's resume runs only cancelled trials
# again by default, and naming any class replaces that default, so cancelled is named too.
RESUMED_CLASSES = tuple(
    sorted(
        name
        for name, counted in COUNTED_FOR_CLASS.items()
        if counted in (Counted.LOST, Counted.UNFINISHED) and name in ERROR_POLICIES
    )
)


@dataclass(frozen=True)
class HalterArm:
    """A Halter build and its profile, with the host its model is reached on."""

    binaries: Path
    profile: Path
    model_host: str


@dataclass(frozen=True)
class ReferenceArm:
    """Another harness that Harbor ships an adapter for."""

    agent: str
    version: str
    model: str


@dataclass(frozen=True)
class BenchmarkTasks:
    """The tasks of one benchmark that a comparison runs, in the split file's order."""

    benchmark: str
    dataset_name: str
    dataset_version: str
    task_names: tuple[str, ...]
    longest_limit_seconds: float
    graded_by: KeptAs | None
    """What every task's grader looks at, or None when that differs or can't be kept."""


@dataclass(frozen=True)
class RunSettings:
    """What every job of a plan shares."""

    experiment: str
    jobs_dir: Path
    tries: int
    sandbox: str


def comparison_job(
    run: RunSettings,
    tasks: BenchmarkTasks,
    baseline: HalterArm | ReferenceArm,
    candidate: HalterArm | ReferenceArm,
    trial_cost_cap_usd: float,
) -> dict[str, Any]:
    """The job of one benchmark with both arms, so the two arms of a task start side by side."""
    max_seconds = _most_seconds(tasks)
    agents = [
        _agent(arm_name, arm, max_seconds, trial_cost_cap_usd)
        for arm_name, arm in (("baseline", baseline), ("candidate", candidate))
    ]
    return _checked_job(run, tasks.benchmark, agents, {"datasets": [_dataset(tasks)]})


def measurement_job(
    run: RunSettings, tasks: BenchmarkTasks, arms: Sequence[HalterArm], trial_cost_cap_usd: float
) -> dict[str, Any]:
    """The job of a measurement with all its arms, so the last tries of one don't run alone."""
    max_seconds = _most_seconds(tasks)
    agents = [_halter_agent(MEASURED_FORM, arm, max_seconds, trial_cost_cap_usd) for arm in arms]
    return _checked_job(run, tasks.benchmark, agents, {"datasets": [_dataset(tasks)]})


def graded_twice_job(
    run: RunSettings,
    tasks: BenchmarkTasks,
    addition: HalterArm,
    alternative: HalterArm | None,
    trial_cost_cap_usd: float,
) -> dict[str, Any]:
    """The job of one benchmark whose tries each save their work at the first "done".

    The addition runs under the candidate's name and the alternative, when there is one, under
    the baseline's, so the tools that read a trial's arm from its agent's name read these too.
    """
    arms = [("baseline", alternative)] if alternative is not None else []
    agents = []
    for arm_name, arm in [*arms, ("candidate", addition)]:
        agent = _agent(arm_name, arm, _most_seconds(tasks), trial_cost_cap_usd)
        agent["kwargs"]["save_first_done"] = tasks.graded_by
        agents.append(agent)
    job = _checked_job(run, tasks.benchmark, agents, {"datasets": [_dataset(tasks)]})
    # Without it Harbor copies a try's record out only once the try is over.
    job["environment"]["kwargs"] = {"auto_mounting": True}
    return job


def task_check_job(run: RunSettings, dataset_name: str, dataset_version: str) -> dict[str, Any]:
    """The job of the do-nothing agent and the reference solutions on every task of a dataset."""
    agents = [{"name": name} for name in CHECK_AGENTS]
    dataset = {"name": dataset_name, "version": dataset_version}
    return _checked_job(run, dataset_name.replace("/", "-"), agents, {"datasets": [dataset]})


def inspection_job(
    run: RunSettings, part: str, agents: list[dict[str, Any]], tasks: Sequence[tuple[str, str]]
) -> dict[str, Any]:
    """The job of `agents` that inspect finished tries of `tasks`, each a name and a digest, so
    every try is rebuilt in the version of the task it was made for."""
    named = [{"name": name, "ref": digest} for name, digest in tasks]
    return _checked_job(run, part, agents, {"tasks": named})


def _most_seconds(tasks: BenchmarkTasks) -> int:
    """The adapter's time cap for every trial of the benchmark's job."""
    return math.ceil(tasks.longest_limit_seconds) + SECONDS_ABOVE_LONGEST_LIMIT


def _dataset(tasks: BenchmarkTasks) -> dict[str, Any]:
    """The benchmark's planned tasks, as Harbor names them."""
    return {
        "name": tasks.dataset_name,
        "version": tasks.dataset_version,
        "task_names": list(tasks.task_names),
    }


def job_name(run: RunSettings, part: str) -> str:
    """The job's folder name under the jobs folder: the experiment, then the benchmark."""
    return f"{run.experiment}-{part}"


def run_command(job_file: Path) -> list[str]:
    """The command that starts a job from its file.

    No plugin is passed: a plugin that fails stops the whole job and cuts off its running trials,
    and the job folder already holds every trial's record.
    """
    return ["harbor", "run", "--config", str(job_file)]


def resume_command(job_folder: Path) -> list[str]:
    """The command that runs a job's lost and cancelled trials again, each class named."""
    removed = [flag for name in RESUMED_CLASSES for flag in ("--filter-error-type", name)]
    return ["harbor", "job", "resume", "--job-path", str(job_folder), *removed]


def second_grades_command(job_folder: Path, tasks: Path) -> list[str]:
    """The command that grades a finished job's tries again, at the first "done" and the end."""
    return ["halter-second-grades", str(job_folder), "--tasks", str(tasks)]


def _agent(
    arm_name: str, arm: HalterArm | ReferenceArm, max_seconds: int, trial_cost_cap_usd: float
) -> dict[str, Any]:
    """One arm as a Harbor agent."""
    match arm:
        case HalterArm():
            return _halter_agent(HALTER_FORM[arm_name], arm, max_seconds, trial_cost_cap_usd)
        case ReferenceArm():
            # Harbor works out the model's host from the model name itself.
            return {"name": arm.agent, "model_name": arm.model, "kwargs": {"version": arm.version}}


def _halter_agent(
    form: str, arm: HalterArm, max_seconds: int, trial_cost_cap_usd: float
) -> dict[str, Any]:
    """A Halter arm as a Harbor agent, run by the adapter's `form`."""
    return {
        "import_path": form,
        "kwargs": {
            "binaries": str(arm.binaries),
            "profile": str(arm.profile),
            "max_seconds": max_seconds,
            "max_cost_usd": trial_cost_cap_usd,
        },
        # A sealed task lets through only the model's host, which Harbor can't work out from a
        # profile.
        "extra_allowed_hosts": [arm.model_host],
    }


def _checked_job(
    run: RunSettings, part: str, agents: list[dict[str, Any]], tasks: dict[str, Any]
) -> dict[str, Any]:
    """The job on `tasks` as Harbor's config model reads it back, so a wrong field fails here."""
    job = {
        "schema_version": 2,
        "job_name": job_name(run, part),
        "jobs_dir": str(run.jobs_dir),
        "n_samples": run.tries,
        "n_concurrent_trials": TRIALS_AT_ONCE[run.sandbox],
        "retry": {"max_retries": MOST_RETRIES, "include_exceptions": list(RETRIED_CLASSES)},
        "environment": {"type": run.sandbox, "delete": True},
        "agents": agents,
        **tasks,
    }
    config = JobConfig.model_validate(job)
    return config.model_dump(mode="json", exclude_unset=True)
