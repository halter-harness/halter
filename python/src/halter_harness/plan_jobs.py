"""Write the Harbor job files of an experiment's plan, and print the commands that run them.

A comparison gets one job per benchmark of its split, with both arms in each, and so does a run
whose tries are graded twice. A measurement whose plan names arms gets one job with all of them, on
its one benchmark. A task-check plan gets one job per dataset with Harbor's do-nothing and
reference-solution agents. A measurement of inspectors gets the jobs of each half of its tasks, and
after them, when the plan names a judge, the command that judges them and chooses the instructions
for the other half.

The files go to a folder git ignores, since they follow from the plan and the split and can be
written again.
"""

import argparse
import json
import shlex
import sys
import tomllib
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

from harbor.models.agent.name import AgentName
from harbor.models.task.task import Task

from halter_harness.check_experiments import (
    PLAN_SCHEMAS,
    SCHEMA_FOLDER,
    load_validator,
    schema_errors,
)
from halter_harness.held_tasks import graded_by, held_tasks
from halter_harness.inspected_tries import CHOOSE, READ, NotChosen
from halter_harness.inspector_plan import (
    BadInspectorPlan,
    has_arms,
    inspection_jobs,
    read_inspector_plan,
)
from halter_harness.job_files import (
    BenchmarkTasks,
    HalterArm,
    ReferenceArm,
    RunSettings,
    comparison_job,
    graded_twice_job,
    job_name,
    measurement_job,
    resume_command,
    run_command,
    second_grades_command,
    task_check_job,
)
from halter_harness.split_rules import split_file_problems

PLAN_FILE = "plan.toml"
SPLIT_SCHEMA = "split.schema.json"

# Harbor reads a job's task names as glob patterns, so a name holding one of these would pick
# other tasks too.
GLOB_CHARACTERS = frozenset("*?[")

# Where a profile that names no endpoint sends its requests, by provider.
DEFAULT_HOSTS = {"anthropic": "api.anthropic.com", "openai-responses": "api.openai.com"}


class Refused(Exception):
    """The plan can't become job files. Each line of the message is one reason."""


@dataclass(frozen=True)
class WrittenJob:
    """A job file that was written, with the commands that run it."""

    path: Path
    run: list[str]
    resume: list[str]
    grade: list[str] | None
    """Grades the job's tries a second time, or judges what the inspectors of a half found. Only
    those runs have one."""


def main(argv: Sequence[str] | None = None) -> int:
    """Write the job files and print their commands, or say why the plan can't be run."""
    arguments = _parser().parse_args(argv)
    experiment = Path(arguments.experiment).resolve()
    try:
        jobs = write_job_files(
            experiment=experiment,
            task_folders={benchmark: Path(folder) for benchmark, folder in arguments.tasks},
            builds=Path(arguments.builds).resolve() if arguments.builds else None,
            out=Path(arguments.out).resolve() if arguments.out else None,
        )
    except Refused as refusal:
        print(f"no job files written:\n{refusal}", file=sys.stderr)
        return 1
    for job in jobs:
        print(f"{job.path}\n  run:    {shlex.join(job.run)}\n  resume: {shlex.join(job.resume)}")
        if job.grade is not None:
            print(f"  grade:  {shlex.join(job.grade)}")
    return 0


def write_job_files(
    experiment: Path, task_folders: dict[str, Path], builds: Path | None, out: Path | None
) -> list[WrittenJob]:
    """Write one job file for each job of the plan in the experiment's folder.

    The experiment's folder sits in the experiments folder, whose parent is the repository. The
    files go to `out`, by default `job-files/<experiment>` in the repository, and a file left
    from an earlier write is written over. Raises Refused when the plan, the split, a profile, a
    build or a task folder doesn't fit, and then writes nothing. A write that fails is refused
    too, and names the files of the set written before it.
    """
    experiments_dir = experiment.parent
    repository = experiments_dir.parent
    plan = _read_plan(experiment / PLAN_FILE, experiments_dir / SCHEMA_FOLDER)
    if plan["kind"] == "measurement" and has_arms(experiment):
        return _write_inspections(experiment, builds, out)
    run = RunSettings(
        experiment=experiment.name,
        jobs_dir=repository / "jobs",
        tries=plan["tries_per_check" if plan["kind"] == "task-checks" else "tries_per_task"],
        sandbox=plan["sandbox"],
    )
    grades: dict[str, list[str]] = {}
    if plan["kind"] == "comparison":
        jobs = _comparison_jobs(plan, run, experiments_dir, task_folders, builds)
    elif plan["kind"] == "measurement":
        jobs = [_measurement_job(plan, run, experiments_dir, task_folders, builds)]
    elif plan["kind"] == "graded-twice":
        jobs = _graded_twice_jobs(plan, run, experiments_dir, task_folders, builds)
        for benchmark, tasks in task_folders.items():
            name = job_name(run, benchmark)
            grades[name] = second_grades_command(run.jobs_dir / name, tasks.resolve())
    else:
        jobs = [task_check_job(run, d["name"], d["version"]) for d in plan["datasets"]]
    names = [job["job_name"] for job in jobs]
    repeated = sorted({name for name in names if names.count(name) > 1})
    if repeated:
        raise Refused("\n".join(f"two jobs of the plan would both be named {n}" for n in repeated))
    return _write(jobs, grades, run, out or repository / "job-files" / experiment.name)


def _write(
    jobs: list[dict[str, Any]], grades: dict[str, list[str]], run: RunSettings, folder: Path
) -> list[WrittenJob]:
    """Write each job's file in `folder`. `grades` holds what grades a job's tries, by its name."""
    written = []
    try:
        folder.mkdir(parents=True, exist_ok=True)
        for job in jobs:
            path = folder / f"{job['job_name']}.json"
            path.write_text(json.dumps(job, indent=2) + "\n")
            written.append(
                WrittenJob(
                    path=path,
                    run=run_command(path),
                    resume=resume_command(run.jobs_dir / job["job_name"]),
                    grade=grades.get(job["job_name"]),
                )
            )
    except OSError as error:
        done = "".join(f"\n{job.path} was written before it" for job in written)
        raise Refused(f"{folder}: a job file can't be written: {error}{done}") from None
    return written


def _write_inspections(experiment: Path, builds: Path | None, out: Path | None) -> list[WrittenJob]:
    """Write the jobs of a measurement of inspectors, the half that chooses first."""
    repository = experiment.parent.parent
    try:
        plan = read_inspector_plan(experiment)
    except (BadInspectorPlan, NotChosen) as error:
        raise Refused(str(error)) from None
    problems: list[str] = []
    halters = {}
    for arm in plan.arms:
        named = {"commit": plan.commit, "profile": arm.profile}
        halter = _halter_arm(named, arm.name, None, repository, builds, problems)
        if halter is not None:
            halters[arm.name] = halter
    if problems:
        raise Refused("\n".join(problems))
    run = RunSettings(experiment.name, jobs_dir=repository / "jobs", tries=1, sandbox="docker")
    jobs = []
    grades = {}
    for half in [half for half in (CHOOSE, READ) if plan.of_half(half)]:
        jobs += inspection_jobs(plan, half, run, halters)
        if plan.judge is not None:
            judged = ["halter-inspector-results", str(experiment), "--half", half]
            grades[jobs[-1]["job_name"]] = judged
    return _write(jobs, grades, run, out or repository / "job-files" / experiment.name)


def planned_tasks(
    split: dict[str, Any], split_name: str, per_benchmark: int | None
) -> dict[str, list[dict[str, Any]]]:
    """Each benchmark's tasks in the named split, in the split file's order.

    A pilot names a count, and gets the first that many of each benchmark.
    """
    tasks: dict[str, list[dict[str, Any]]] = {d["benchmark"]: [] for d in split["datasets"]}
    for task in split["tasks"]:
        if task["split"] == split_name:
            tasks[task["benchmark"]].append(task)
    return {benchmark: rows[:per_benchmark] for benchmark, rows in tasks.items()}


def longest_limit(tasks: Mapping[str, Task]) -> float | list[str]:
    """The longest agent time limit among the tasks, by name, or which of them has none.

    A task with no time limit is refused, since the adapter's cap is set from the limits.
    """
    limits = {name: task.config.agent.timeout_sec for name, task in tasks.items()}
    given = [limit for limit in limits.values() if limit is not None]
    if len(given) < len(limits):
        return [
            f"{name} names no agent time limit" for name, limit in limits.items() if limit is None
        ]
    return max(given)


def model_host(profile: dict[str, Any]) -> str | None:
    """The host a profile's model is reached on, or None when the profile names none."""
    model = profile.get("model", {})
    base_url = model.get("base_url")
    if base_url is None:
        return DEFAULT_HOSTS.get(model.get("provider"))
    return urlsplit(base_url).hostname


def _read_plan(path: Path, schema_dir: Path) -> dict[str, Any]:
    """The plan, checked against the version 2 schema."""
    try:
        plan = tomllib.loads(path.read_text())
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise Refused(f"{path}: can't be read: {error}") from None
    if plan.get("schema_version") != 2:
        raise Refused(f"{path}: job files need a version 2 plan")
    problems = schema_errors(load_validator(schema_dir / PLAN_SCHEMAS[2]), plan, str(path))
    if problems:
        raise Refused("\n".join(problems))
    if plan["kind"] == "measurement" and "arms" not in plan and not has_arms(path.parent):
        raise Refused(f"{path}: the measurement names no arms, so it has no job files")
    return plan


def _read_split(path: Path, schema_dir: Path) -> dict[str, Any]:
    """The split file, checked against its schema and rules."""
    try:
        split = json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise Refused(f"{path}: the plan's split file can't be read: {error}") from None
    problems = schema_errors(load_validator(schema_dir / SPLIT_SCHEMA), split, str(path))
    problems = problems or split_file_problems(split, str(path))
    if problems:
        raise Refused("\n".join(problems))
    return split


def _comparison_jobs(
    plan: dict[str, Any],
    run: RunSettings,
    experiments_dir: Path,
    task_folders: dict[str, Path],
    builds: Path | None,
) -> list[dict[str, Any]]:
    """One job per benchmark of the plan's split."""
    split_path = experiments_dir / plan["tasks"]["split_file"]
    split = _read_split(split_path, experiments_dir / SCHEMA_FOLDER)
    repository = experiments_dir.parent
    problems: list[str] = []
    arms = [
        _arm(plan[name], name, _arm_model_id(plan, name), repository, builds, problems)
        for name in ("baseline", "candidate")
    ]
    baseline, candidate = arms
    if (
        isinstance(baseline, ReferenceArm)
        and isinstance(candidate, ReferenceArm)
        and baseline.agent == candidate.agent
    ):
        # The eval tool and Harbor's resume tell the arms apart by the agent's name.
        problems.append("baseline and candidate are the same reference harness")
    tasks = _benchmark_tasks(plan, split, split_path, task_folders, problems)
    if problems or baseline is None or candidate is None:
        raise Refused("\n".join(problems))
    return [
        comparison_job(run, benchmark, baseline, candidate, plan["trial_cost_cap_usd"])
        for benchmark in tasks
    ]


def _measurement_job(
    plan: dict[str, Any],
    run: RunSettings,
    experiments_dir: Path,
    task_folders: dict[str, Path],
    builds: Path | None,
) -> dict[str, Any]:
    """The one job of a measurement, with every arm on the tasks of its benchmark."""
    split_path = experiments_dir / plan["tasks"]["split_file"]
    split = _read_split(split_path, experiments_dir / SCHEMA_FOLDER)
    wanted = plan["tasks"]["benchmark"]
    for rows in ("datasets", "tasks"):
        split[rows] = [row for row in split[rows] if row["benchmark"] == wanted]
    if not split["datasets"]:
        raise Refused(f"{split_path}: holds no benchmark named {wanted!r}")
    profiles = [arm["profile"] for arm in plan["arms"]]
    problems = [
        f"two arms run the profile {profile}, so their tries can't be told apart"
        for profile in sorted({name for name in profiles if profiles.count(name) > 1})
    ]
    arms = [
        _halter_arm(arm, arm["profile"], None, experiments_dir.parent, builds, problems)
        for arm in plan["arms"]
    ]
    tasks = _benchmark_tasks(plan, split, split_path, task_folders, problems)
    if problems:
        raise Refused("\n".join(problems))
    halters = [arm for arm in arms if arm is not None]
    return measurement_job(run, tasks[0], halters, plan["trial_cost_cap_usd"])


def _graded_twice_jobs(
    plan: dict[str, Any],
    run: RunSettings,
    experiments_dir: Path,
    task_folders: dict[str, Path],
    builds: Path | None,
) -> list[dict[str, Any]]:
    """One job per benchmark of the plan's split, whose tries save their work at the first done."""
    split_path = experiments_dir / plan["tasks"]["split_file"]
    split = _read_split(split_path, experiments_dir / SCHEMA_FOLDER)
    problems: list[str] = []
    arms = {
        name: _halter_arm(
            plan[name], name, plan["model"]["id"], experiments_dir.parent, builds, problems
        )
        for name in ("addition", "alternative")
        if name in plan
    }
    tasks = _benchmark_tasks(plan, split, split_path, task_folders, problems)
    problems += [
        f"{benchmark.benchmark}: its tries can't be graded twice, since not every task is graded "
        "by its patch, nor every one by its only container"
        for benchmark in tasks
        if benchmark.graded_by is None
    ]
    addition = arms["addition"]
    if problems or addition is None:
        raise Refused("\n".join(problems))
    cap = plan["trial_cost_cap_usd"]
    return [
        graded_twice_job(run, benchmark, addition, arms.get("alternative"), cap)
        for benchmark in tasks
    ]


def _benchmark_tasks(
    plan: dict[str, Any],
    split: dict[str, Any],
    split_path: Path,
    task_folders: dict[str, Path],
    problems: list[str],
) -> list[BenchmarkTasks]:
    """Each benchmark's planned tasks with their longest limit, adding each problem found."""
    split_name = plan["tasks"]["split"]
    per_benchmark = plan["tasks"].get("tasks_per_benchmark")
    tasks_of = planned_tasks(split, split_name, per_benchmark)
    found = []
    for dataset in split["datasets"]:
        benchmark, tasks = dataset["benchmark"], tasks_of[dataset["benchmark"]]
        if not tasks or len(tasks) < (per_benchmark or 1):
            problems.append(f"{split_path}: {benchmark} has {len(tasks)} {split_name} tasks")
            continue
        patterns = [task["name"] for task in tasks if GLOB_CHARACTERS & set(task["name"])]
        if patterns:
            problems += [
                f"{split_path}: task name {name!r} reads as a pattern" for name in patterns
            ]
            continue
        if benchmark not in task_folders:
            problems.append(f"no task folder given for {benchmark}: add --tasks {benchmark} DIR")
            continue
        folder = task_folders[benchmark]
        held, unusable = held_tasks(folder, {task["name"]: task["digest"] for task in tasks})
        if unusable:
            problems += unusable
            continue
        limit = longest_limit(held)
        if isinstance(limit, list):
            problems += [f"{folder}: {reason}" for reason in limit]
            continue
        ways = {graded_by(task) for task in held.values()}
        found.append(
            BenchmarkTasks(
                benchmark=benchmark,
                dataset_name=dataset["name"],
                dataset_version=dataset["version"],
                task_names=tuple(task["name"] for task in tasks),
                longest_limit_seconds=limit,
                graded_by=ways.pop() if len(ways) == 1 else None,
            )
        )
    return found


def _arm_model_id(plan: dict[str, Any], name: str) -> str:
    """The model id an arm runs: a Halter candidate's own model when it names one, else the plan's.

    The schema refuses a model table on a Halter baseline, so the plan's model is the
    baseline's.
    """
    own = plan[name].get("model")
    return own["id"] if isinstance(own, dict) else plan["model"]["id"]


def _arm(
    arm: dict[str, Any],
    name: str,
    model_id: str,
    repository: Path,
    builds: Path | None,
    problems: list[str],
) -> HalterArm | ReferenceArm | None:
    """The plan's arm, or None after adding why it can't run."""
    if arm["kind"] == "reference":
        if arm["agent"] not in {agent.value for agent in AgentName}:
            problems.append(f"{name}: Harbor has no agent named {arm['agent']!r}")
            return None
        # Harbor's model names put the provider first, as in example-provider/example-model-1.
        if arm["model"] != model_id and not arm["model"].endswith(f"/{model_id}"):
            problems.append(f"{name}: model {arm['model']!r} is not the plan's {model_id!r}")
            return None
        return ReferenceArm(agent=arm["agent"], version=arm["version"], model=arm["model"])
    return _halter_arm(arm, name, model_id, repository, builds, problems)


def _halter_arm(
    arm: dict[str, Any],
    name: str,
    model_id: str | None,
    repository: Path,
    builds: Path | None,
    problems: list[str],
) -> HalterArm | None:
    """A Halter arm with its build folder and its profile's host, or None after a problem.

    With no `model_id` the profile alone says which model runs."""
    if builds is None:
        problems.append(f"{name}: a Halter arm needs --builds, the folder of builds by commit")
        return None
    binaries = builds / arm["commit"]
    if not any(binaries.glob("halter-linux-*")):
        problems.append(f"{name}: {binaries} holds no halter-linux-* build")
        return None
    profile_path = repository / arm["profile"]
    try:
        profile = tomllib.loads(profile_path.read_text())
    except (OSError, tomllib.TOMLDecodeError) as error:
        problems.append(f"{name}: profile {profile_path} can't be read: {error}")
        return None
    host = model_host(profile)
    if host is None:
        problems.append(f"{name}: profile {profile_path} names no host for its model")
        return None
    if model_id is not None and profile.get("model", {}).get("id") != model_id:
        problems.append(f"{name}: profile {profile_path} names another model than {model_id!r}")
        return None
    return HalterArm(binaries=binaries, profile=profile_path, model_host=host)


def _parser() -> argparse.ArgumentParser:
    """The command's options."""
    parser = argparse.ArgumentParser(prog="halter-plan-jobs", description=__doc__)
    parser.add_argument("experiment", help="the experiment's folder, which holds plan.toml")
    parser.add_argument(
        "--tasks",
        nargs=2,
        action="append",
        default=[],
        metavar=("BENCHMARK", "TASKS_FOLDER"),
        help="a benchmark of the plan's split and its task folders, to check them and read limits",
    )
    parser.add_argument(
        "--builds",
        help="the folder holding one folder of static Linux builds per commit",
    )
    parser.add_argument("--out", help="where the job files go (default job-files/<experiment>)")
    return parser
