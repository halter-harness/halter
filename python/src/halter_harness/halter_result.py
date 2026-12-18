"""halter-result: count an experiment's finished Harbor jobs and write its result.json.

It is the only writer of result.json. It reads the plan, the split file, the profile files and
the job folders, and never talks to Harbor, a model or the network. When any check fails it
writes nothing and says why.
"""

import argparse
import hashlib
import json
import os
import sys
import tomllib
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from importlib.metadata import version
from pathlib import Path
from typing import Any

from halter_harness.arm_reading import ArmReading, read_halter_arm, read_reference_arm
from halter_harness.check_experiments import (
    SCHEMA_FOLDER,
    Validators,
    check_plan,
    check_result_against_plan,
    load_validators,
    schema_errors,
)
from halter_harness.decision import Split
from halter_harness.job_folder import Job, read_job
from halter_harness.job_trials import SortedTrials, sorted_trials
from halter_harness.judge_verdicts import (
    VERDICTS_NAME,
    JudgedTry,
    judge_warnings,
    judged_row,
    read_verdicts,
    verdict_problems,
)
from halter_harness.merged_plan import MAIN_BRANCH, merged_copy
from halter_harness.paired_tasks import Arm
from halter_harness.planned_tasks import planned_tasks
from halter_harness.result_numbers import result_numbers
from halter_harness.result_settings import BOOTSTRAP_DRAWS, bootstrap_seed, result_settings
from halter_harness.split_rules import split_file_problems
from halter_harness.try_rows import HARBOR_SOURCE_MARKS, PRICE_KEYS, try_row

RESULT_NAME = "result.json"
PLAN_NAME = "plan.toml"
# A run is void when more than one in twenty of an arm's planned tries were lost.
VOID_ONE_IN = 20
# Above this score a baseline leaves little room to show a gain.
CROWDED_BASELINE_PERCENT = 95
# The agent names of the Harbor adapter's two forms, one for each arm.
HALTER_AGENT_NAMES = {Arm.BASELINE: "halter-baseline", Arm.CANDIDATE: "halter-candidate"}


@dataclass(frozen=True)
class Counted:
    """A result ready to write, and what its reader should be warned of."""

    document: dict[str, Any]
    warnings: tuple[str, ...]


@dataclass(frozen=True)
class _Plan:
    """A plan that passed its checks, with the facts read alongside it."""

    plan: dict[str, Any]
    sha256: str
    split_file: dict[str, Any]
    split_sha256: str
    profiles: Mapping[Arm, dict[str, Any]]
    prices: Mapping[str, float]


def count_experiment(
    experiment: Path, job_folders: Sequence[Path], hub_urls: Mapping[str, str]
) -> Counted | list[str]:
    """Check an experiment's finished jobs against its plan and work out its result.

    The experiment folder sits in the repository's `experiments` folder. Returns every reason
    the jobs can't be counted, or the result document, which fits the result schema and agrees
    with the plan and the split file.
    """
    experiment = experiment.resolve()
    experiments_dir = experiment.parent
    if (experiment / RESULT_NAME).exists():
        return [f"{experiment / RESULT_NAME} exists, and a result is never written over"]
    validators = load_validators(experiments_dir / SCHEMA_FOLDER)
    read = _read_plan(experiment, validators)
    if isinstance(read, list):
        return read
    jobs = _read_jobs(job_folders)
    if isinstance(jobs, list):
        return jobs
    unknown = sorted(set(hub_urls) - {job.name for job in jobs})
    if unknown:
        return [f"--hub-url names {name}, which is none of the jobs" for name in unknown]
    tasks = planned_tasks(
        read.split_file, read.plan["tasks"]["split"], read.plan["tasks"].get("tasks_per_benchmark")
    )
    trials = sorted_trials(jobs, tasks, _agent_arms(read.plan), read.plan["tries_per_task"])
    if isinstance(trials, list):
        return trials
    verdicts = _read_verdicts(experiment, read.plan, trials)
    if isinstance(verdicts, list):
        return verdicts
    readings = _read_arms(trials, read)
    if isinstance(readings, list):
        return readings
    rows = _task_rows(trials, readings, read, verdicts)
    void = _void_reasons(rows)
    if void:
        return void
    try:
        settings = result_settings(
            read.sha256,
            read.plan["claim"],
            read.plan["tasks"]["split"],
            {arm: readings[arm].manifest for arm in Arm},
        )
        numbers = result_numbers(rows, settings)
    except ValueError as error:
        return [f"the task rows can't be counted: {error}"]
    document = _document(read, trials, readings, numbers, rows, hub_urls)
    problems = schema_errors(validators.result, document, RESULT_NAME)
    problems = problems or check_result_against_plan(
        document, read.plan, experiments_dir, validators
    )
    if problems:
        return [
            f"the result would be invalid, which is a bug in halter-result: {p}" for p in problems
        ]
    return Counted(document, _warnings(document))


def _read_plan(experiment: Path, validators: Validators) -> _Plan | list[str]:
    """Read a merged comparison plan, its split file and its Halter arms' profiles.

    The plan, the split file and each profile must be the copies on the main branch, so
    nothing that decides the result changed after the plan merged.
    """
    repo_root = experiment.parent.parent
    plan_path = f"{experiment.parent.name}/{experiment.name}/{PLAN_NAME}"
    plan_bytes = _merged_file(repo_root, plan_path)
    if isinstance(plan_bytes, str):
        return [plan_bytes]
    try:
        plan = tomllib.loads(plan_bytes.decode())
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        return [f"{plan_path} can't be read: {error}"]
    problems = check_plan(plan, plan_path, validators)
    if problems:
        return problems
    if plan["schema_version"] != 2 or plan["kind"] != "comparison":
        return [f"{plan_path} is not a version 2 comparison, and only those have a result"]
    split_path = f"{experiment.parent.name}/{plan['tasks']['split_file']}"
    split = _read_split(repo_root, split_path, validators)
    profiles = _read_profiles(repo_root, plan)
    if isinstance(split, list) or isinstance(profiles, list):
        return (split if isinstance(split, list) else []) + (
            profiles if isinstance(profiles, list) else []
        )
    prices = _prices(plan, profiles)
    if isinstance(prices, str):
        return [prices]
    return _Plan(
        plan=plan,
        sha256=hashlib.sha256(plan_bytes).hexdigest(),
        split_file=split[0],
        split_sha256=split[1],
        profiles=profiles,
        prices=prices,
    )


def _merged_file(repo_root: Path, path_in_repo: str) -> bytes | str:
    """Return a file's bytes when the working copy is the main branch's, or why it is not."""
    try:
        working = (repo_root / path_in_repo).read_bytes()
    except OSError as error:
        return f"{path_in_repo} can't be read: {error}"
    merged = merged_copy(repo_root, path_in_repo)
    if isinstance(merged, str):
        return merged
    if merged != working:
        return f"{path_in_repo} differs from the copy on {MAIN_BRANCH}, so it is not the merged one"
    return working


def _read_split(
    repo_root: Path, path_in_repo: str, validators: Validators
) -> tuple[dict[str, Any], str] | list[str]:
    """Read a merged split file that fits its schema and rules, with the hash of its bytes."""
    split_bytes = _merged_file(repo_root, path_in_repo)
    if isinstance(split_bytes, str):
        return [split_bytes]
    try:
        split = json.loads(split_bytes)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        return [f"{path_in_repo} can't be read: {error}"]
    problems = schema_errors(validators.split, split, path_in_repo)
    problems = problems or split_file_problems(split, path_in_repo)
    return problems or (split, hashlib.sha256(split_bytes).hexdigest())


def _read_profiles(
    repo_root: Path, plan: Mapping[str, Any]
) -> dict[Arm, dict[str, Any]] | list[str]:
    """Read the merged profile file of each Halter arm."""
    profiles: dict[Arm, dict[str, Any]] = {}
    problems = []
    for arm in Arm:
        if plan[arm]["kind"] != "halter":
            continue
        profile_bytes = _merged_file(repo_root, plan[arm]["profile"])
        if isinstance(profile_bytes, str):
            problems.append(f"the {arm}'s profile: {profile_bytes}")
            continue
        try:
            profiles[arm] = tomllib.loads(profile_bytes.decode())
        except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
            problems.append(f"the {arm}'s profile {plan[arm]['profile']} can't be read: {error}")
    return problems or profiles


def _prices(
    plan: Mapping[str, Any], profiles: Mapping[Arm, dict[str, Any]]
) -> dict[str, float] | str:
    """Return the price table of the baseline's profile, or the candidate's for another harness.

    One table prices both arms, so a cost difference comes from the tokens alone. Harbor's
    counts for another harness hold cache writes inside the uncached input, so when an arm is
    another harness, Halter's cache writes are priced as uncached input too.
    """
    arm = Arm.BASELINE if Arm.BASELINE in profiles else Arm.CANDIDATE
    if arm not in profiles:
        return "neither arm is a Halter build, so no profile gives the prices"
    table = profiles[arm].get("price_usd_per_million_tokens")
    if not isinstance(table, dict) or not all(
        isinstance(table.get(key), int | float) and not isinstance(table.get(key), bool)
        for key in PRICE_KEYS
    ):
        return f"the {arm}'s profile {plan[arm]['profile']} has no full price table"
    prices = {key: float(table[key]) for key in PRICE_KEYS}
    if len(profiles) < len(Arm):
        prices["cache_write"] = prices["input"]
    return prices


def _agent_arms(plan: Mapping[str, Any]) -> dict[str, Arm]:
    """Map the agent name each arm's trials carry to the arm."""
    names = {}
    for arm in Arm:
        planned = plan[arm]
        names[HALTER_AGENT_NAMES[arm] if planned["kind"] == "halter" else planned["agent"]] = arm
    return names


def _read_jobs(job_folders: Sequence[Path]) -> tuple[Job, ...] | list[str]:
    """Read every job folder, or list every reason any of them can't be counted."""
    jobs: list[Job] = []
    problems: list[str] = []
    for folder in job_folders:
        read = read_job(folder)
        if isinstance(read, Job):
            jobs.append(read)
        else:
            problems += [f"{read.folder}: {reason}" for reason in read.reasons]
    names = [job.name for job in jobs]
    problems += [
        f"job {name} is named twice" for name in sorted(set(names)) if names.count(name) > 1
    ]
    return problems or tuple(jobs)


def _read_arms(trials: SortedTrials, read: _Plan) -> dict[Arm, ArmReading] | list[str]:
    """Check each arm's trials against the plan, and read what each arm was."""
    readings: dict[Arm, ArmReading] = {}
    problems: list[str] = []
    for arm in Arm:
        arm_trials = [
            trial
            for (_, trial_arm), found in trials.by_task_and_arm.items()
            if trial_arm is arm
            for trial in found
        ]
        planned = read.plan[arm]
        reading = (
            read_halter_arm(arm_trials, planned, read.profiles[arm])
            if planned["kind"] == "halter"
            else read_reference_arm(arm_trials, planned)
        )
        if isinstance(reading, list):
            problems += [f"{arm}: {problem}" for problem in reading]
        else:
            readings[arm] = reading
    return problems or readings


def _read_verdicts(
    experiment: Path, plan: Mapping[str, Any], trials: SortedTrials
) -> dict[tuple[str, str], JudgedTry] | list[str]:
    """Read the judge's verdicts on the run's passing tries, or say why they can't be used.

    A run on the held-out split needs them, since the judge runs at each confirm. A run on the
    development split is counted without them when the folder holds none.
    """
    path = experiment / VERDICTS_NAME
    if not path.exists():
        if plan["tasks"]["split"] == Split.HELD_OUT:
            return [f"{path} is missing, and a run on the held-out split is counted with the judge"]
        return {}
    verdicts = read_verdicts(path)
    if isinstance(verdicts, list):
        return verdicts
    every_trial = [trial for found in trials.by_task_and_arm.values() for trial in found]
    return verdict_problems(every_trial, verdicts) or verdicts


def _task_rows(
    trials: SortedTrials,
    readings: Mapping[Arm, ArmReading],
    read: _Plan,
    verdicts: Mapping[tuple[str, str], JudgedTry],
) -> list[dict[str, Any]]:
    """Return a row for each task and arm, its tries in Harbor's trial-name order, with the
    judge's verdict on each passing try that has one."""
    rows = []
    for (task, arm), found in trials.by_task_and_arm.items():
        marks = (*HARBOR_SOURCE_MARKS, *_dataset_names(read.split_file, task.benchmark))
        records = readings[arm].records
        tries = [
            judged_row(
                try_row(trial, records.get(trial.trial_name), read.prices, marks),
                verdicts.get((trial.job_name, trial.trial_name)),
            )
            for trial in sorted(found, key=lambda trial: trial.trial_name)
        ]
        rows.append(
            {
                "benchmark": task.benchmark,
                "task": task.name,
                "project": task.project,
                "arm": arm.value,
                "tries": tries,
            }
        )
    return sorted(rows, key=lambda row: (row["benchmark"], row["task"], row["arm"]))


def _dataset_names(split_file: Mapping[str, Any], benchmark: str) -> list[str]:
    """Return the Harbor Hub names of a benchmark's datasets in the split file."""
    return [
        dataset["name"] for dataset in split_file["datasets"] if dataset["benchmark"] == benchmark
    ]


def _void_reasons(rows: Sequence[Mapping[str, Any]]) -> list[str]:
    """Name each arm that lost more than one in twenty of its planned tries."""
    reasons = []
    for arm in Arm:
        tries = [one for row in rows if row["arm"] == arm.value for one in row["tries"]]
        lost = sum("lost_class" in one for one in tries)
        if lost * VOID_ONE_IN > len(tries):
            reasons.append(
                f"the run is void: the {arm} lost {lost} of its {len(tries)} planned tries, "
                f"more than 1 in {VOID_ONE_IN}"
            )
    return reasons


def _document(
    read: _Plan,
    trials: SortedTrials,
    readings: Mapping[Arm, ArmReading],
    numbers: dict[str, Any],
    rows: list[dict[str, Any]],
    hub_urls: Mapping[str, str],
) -> dict[str, Any]:
    """Assemble the result: where it came from, the numbers its rows give, and the rows."""
    plan = read.plan
    for arm in Arm:
        card = numbers["arms"][arm.value]
        recorded = readings[arm].recorded_usd
        if recorded is not None:
            card["cost"]["recorded_usd"] = recorded
        numbers["arms"][arm.value] = {"manifest": readings[arm].manifest, **card}
    every_trial = [trial for found in trials.by_task_and_arm.values() for trial in found]
    return {
        "schema_version": 2,
        "plan_sha256": read.sha256,
        "split": {
            "file": plan["tasks"]["split_file"],
            "sha256": read.split_sha256,
            "split": plan["tasks"]["split"],
        },
        "claim": plan["claim"],
        "started_at": min(trial.started_at for trial in every_trial).isoformat(),
        "finished_at": max(trial.finished_at for trial in every_trial).isoformat(),
        "harbor": {
            "version": trials.harbor_version,
            "jobs": [
                {
                    "name": entry.job.name,
                    "benchmark": entry.benchmark,
                    "lock_sha256": entry.job.lock_sha256,
                    **({"hub_url": hub_urls[entry.job.name]} if entry.job.name in hub_urls else {}),
                }
                for entry in trials.jobs
            ],
        },
        "tool": {
            "version": version("halter-harness"),
            "bootstrap_seed": bootstrap_seed(read.sha256),
            "bootstrap_draws": BOOTSTRAP_DRAWS,
        },
        **numbers,
        "task_rows": rows,
    }


def _warnings(document: Mapping[str, Any]) -> tuple[str, ...]:
    """Say when the baseline scores so high that little room is left to show a gain, and when
    the judge gave no verdict on too many of an arm's passing tries."""
    warnings = judge_warnings(document["task_rows"])
    score = document["arms"]["baseline"]["score"]["percent"]
    if score > CROWDED_BASELINE_PERCENT:
        warnings.insert(
            0, f"the baseline scores {score:.1f}%, which leaves little room to show a gain"
        )
    return tuple(warnings)


def _hub_urls(pairs: Sequence[str]) -> dict[str, str] | str:
    """Read the JOB=URL pairs of --hub-url."""
    urls: dict[str, str] = {}
    for pair in pairs:
        job, separator, url = pair.partition("=")
        if not separator or not job or not url:
            return f"--hub-url takes JOB=URL, not {pair!r}"
        urls[job] = url
    return urls


def write_new_result(path: Path, document: Mapping[str, Any]) -> str | None:
    """Write a result whole or not at all, never over a file that exists, or say why not.

    The text goes to a temporary file in the same folder, reaches the disk, and is then linked
    in under the result's name, which fails if a result is already there. A kill or a full disk
    part way leaves no result.
    """
    try:
        text = json.dumps(document, indent=2, allow_nan=False) + "\n"
    except ValueError as error:
        return (
            f"the result holds a number JSON can't hold, which is a bug in halter-result: {error}"
        )
    temporary = path.with_name(f".{path.name}.{os.getpid()}.new")
    try:
        with temporary.open("w") as file:
            file.write(text)
            file.flush()
            os.fsync(file.fileno())
        os.link(temporary, path)
    except FileExistsError:
        return f"{path} exists, and a result is never written over"
    except OSError as error:
        return f"{path} could not be written: {error}"
    finally:
        temporary.unlink(missing_ok=True)
    return None


def main(argv: Sequence[str] | None = None) -> int:
    """Count the jobs named on the command line and write the experiment's result.json."""
    parser = argparse.ArgumentParser(
        prog="halter-result", description="Count an experiment's finished Harbor jobs."
    )
    parser.add_argument("experiment", type=Path, help="the experiment's folder")
    parser.add_argument("jobs", type=Path, nargs="+", help="the finished Harbor job folders")
    parser.add_argument(
        "--hub-url", action="append", default=[], metavar="JOB=URL",
        help="where a job's private copy on Harbor Hub is",
    )  # fmt: skip
    arguments = parser.parse_args(argv)
    urls = _hub_urls(arguments.hub_url)
    if isinstance(urls, str):
        parser.error(urls)
    counted = count_experiment(arguments.experiment, arguments.jobs, urls)
    if isinstance(counted, list):
        for problem in counted:
            print(problem, file=sys.stderr)
        return 1
    path = arguments.experiment / RESULT_NAME
    failure = write_new_result(path, counted.document)
    if failure is not None:
        print(failure, file=sys.stderr)
        return 1
    for warning in counted.warnings:
        print(f"warning: {warning}", file=sys.stderr)
    decision = counted.document["decision"]
    print(f"wrote {path}: {decision['outcome']} ({decision['decided_by']})")
    return 0
