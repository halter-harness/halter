"""halter-graded-twice: count a run whose tries were graded at the first "done" and at the end.

It is the only writer of graded-twice.json. It reads the merged plan, the finished jobs and, beside
each, the jobs that graded its tries again, and never talks to Harbor, a model or the network. When
any check fails it writes nothing and says why.
"""

import argparse
import hashlib
import json
import sys
import tomllib
from collections.abc import Mapping, Sequence, Set
from dataclasses import dataclass
from importlib.metadata import version
from pathlib import Path
from typing import Any

from halter_harness.arm_reading import ArmReading, read_halter_arm, trial_record
from halter_harness.check_experiments import (
    GRADED_TWICE_NAME,
    SCHEMA_FOLDER,
    Validators,
    alternative_gain,
    check_graded_twice,
    check_plan,
    load_validators,
)
from halter_harness.container_copies import DOES_NOTHING, GRADINGS_OF_AN_END
from halter_harness.decision import Split
from halter_harness.first_state import (
    GRADED_PATCH,
    MOST_PATCH_BYTES,
    Changed,
    Copied,
    NotSaved,
    Unchanged,
    first_state,
)
from halter_harness.graded_twice_numbers import (
    ADDITION,
    ALTERNATIVE,
    DIFFERING_ONE_IN,
    GradedTwiceSettings,
    graded_twice_numbers,
    grades_differ_too_often,
    same_state,
)
from halter_harness.halter_result import (
    HALTER_AGENT_NAMES,
    PLAN_NAME,
    VOID_ONE_IN,
    dataset_names,
    read_jobs,
    write_new_result,
)
from halter_harness.job_folder import Job, Trial
from halter_harness.job_trials import SortedTrials, sorted_trials
from halter_harness.judge_verdicts import (
    NOT_CHOSEN,
    VERDICTS_NAME,
    JudgedTry,
    judge_warnings,
    read_verdicts,
    verdict_problems,
)
from halter_harness.judged_passes import UNEARNED
from halter_harness.merged_plan import merged_file, merged_split
from halter_harness.paired_tasks import Arm
from halter_harness.planned_tasks import planned_tasks
from halter_harness.result_settings import BOOTSTRAP_DRAWS, bootstrap_seed
from halter_harness.second_grades import END_JOB, FIRST_JOB
from halter_harness.trial_files import unreadable_reason
from halter_harness.try_rows import HARBOR_SOURCE_MARKS, price_table, try_row

# A kept state of a try: the bytes of its patch, or the image that holds its container.
type _State = bytes | str

ARM_OF_NAME = {ADDITION: Arm.CANDIDATE, ALTERNATIVE: Arm.BASELINE}


class Refused(Exception):
    """The run can't be counted. Each line of the message is one reason."""


@dataclass(frozen=True)
class _Plan:
    """A merged plan with the files it names."""

    plan: dict[str, Any]
    sha256: str
    split_file: dict[str, Any]
    split_sha256: str
    profiles: Mapping[str, dict[str, Any]]


@dataclass(frozen=True)
class _SecondGrades:
    """The trials that graded a job's tries again, by the name of the try they graded."""

    ends: Mapping[str, Sequence[Trial]]
    firsts: Mapping[str, Sequence[Trial]]
    locks: Mapping[str, str]


def count_graded_twice(experiment: Path, job_folders: Sequence[Path]) -> dict[str, Any]:
    """Check the finished jobs and their second gradings against the plan and work out the result.

    The experiment folder sits in the repository's `experiments` folder, and the jobs that graded
    a job's tries again lie beside it under the names halter-second-grades gave them. Raises
    Refused with every reason the run can't be counted, among them that the grades of one saved
    state differ too often for a difference to mean anything.
    """
    experiment = experiment.resolve()
    experiments_dir = experiment.parent
    if (experiment / GRADED_TWICE_NAME).exists():
        raise Refused(f"{experiment / GRADED_TWICE_NAME} exists, and it is never written over")
    validators = load_validators(experiments_dir / SCHEMA_FOLDER)
    read = _read_plan(experiment)
    jobs = _or_refused(read_jobs(job_folders))
    tasks = planned_tasks(
        read.split_file, read.plan["tasks"]["split"], read.plan["tasks"].get("tasks_per_benchmark")
    )
    agent_arms = {
        HALTER_AGENT_NAMES[arm]: arm for name, arm in ARM_OF_NAME.items() if name in read.plan
    }
    trials = _or_refused(sorted_trials(jobs, tasks, agent_arms, read.plan["tries_per_task"]))
    readings = _read_arms(trials, read)
    second = {
        job.name: _second_grades(job, folder) for job, folder in zip(jobs, job_folders, strict=True)
    }
    verdicts = _read_verdicts(experiment, read.plan, trials)
    rows = _task_rows(trials, read, second, verdicts)
    _refuse_a_void_run(rows)
    settings = GradedTwiceSettings(
        split=Split(read.plan["tasks"]["split"]),
        bootstrap_seed=bootstrap_seed(read.sha256),
        bootstrap_draws=BOOTSTRAP_DRAWS,
        alternative_gain=_earlier_gain(read.plan, experiments_dir, validators),
    )
    try:
        numbers = graded_twice_numbers(rows, settings)
    except ValueError as error:
        raise Refused(f"the task rows can't be counted: {error}") from error
    document = _document(read, trials, readings, second, numbers, rows)
    problems = check_graded_twice(document, read.plan, experiments_dir, validators)
    if problems:
        bug = "the result would be invalid, which is a bug in halter-graded-twice: "
        raise Refused("\n".join(bug + problem for problem in problems))
    return document


def _earlier_gain(
    plan: Mapping[str, Any], experiments_dir: Path, validators: Validators
) -> float | None:
    """The alternative's gain from the earlier result a plan names, which must be merged too."""
    name = plan.get("alternative_result")
    if name is not None:
        for file in (PLAN_NAME, GRADED_TWICE_NAME):
            _merged(experiments_dir.parent, f"{experiments_dir.name}/{name}/{file}")
    return _or_refused(alternative_gain(plan, experiments_dir, validators))


def _warnings(document: Mapping[str, Any]) -> list[str]:
    """Say which passes the judge should have read and has not."""
    judged_rows = [
        {**row, "tries": [{**one, "reward": one.get("live_reward")} for one in row["tries"]]}
        for row in document["task_rows"]
    ]
    warnings = judge_warnings(judged_rows)
    unlike_live = document["same_state"]["copies_unlike_live"]
    if unlike_live:
        warnings.append(
            "a copy of a container holds no running processes, and these tries were graded "
            "otherwise in the run than from their copies, so read their harm from the run's "
            f"grades: {', '.join(unlike_live)}"
        )
    broken = [name for arm in document["arms"].values() for name in arm["broken"]]
    if broken and document["split"]["split"] == Split.HELD_OUT:
        warnings.append(
            "the judge reads only tries that passed at their end, so read these yourself, which "
            f"passed at the first done and then failed: {', '.join(broken)}"
        )
    return warnings


def _or_refused[Read](read: Read | list[str]) -> Read:
    """What was read, or Refused with the reasons that came instead."""
    if isinstance(read, list):
        raise Refused("\n".join(read))
    return read


def _read_plan(experiment: Path) -> _Plan:
    """Read the merged plan with its split file and its arms' profiles, all as merged."""
    repo_root, folder = experiment.parent.parent, experiment.parent.name
    validators = load_validators(experiment.parent / SCHEMA_FOLDER)
    plan_path = f"{folder}/{experiment.name}/{PLAN_NAME}"
    plan_bytes = _merged(repo_root, plan_path)
    plan = _toml(plan_bytes, plan_path)
    problems = check_plan(plan, plan_path, validators)
    if problems:
        raise Refused("\n".join(problems))
    if plan["kind"] != "graded-twice":
        raise Refused(f"{plan_path} is not the plan of a run graded twice")
    split_file, split_sha256 = _or_refused(
        merged_split(repo_root, f"{folder}/{plan['tasks']['split_file']}", validators.split)
    )
    profiles = {
        name: _toml(_merged(repo_root, plan[name]["profile"]), plan[name]["profile"])
        for name in ARM_OF_NAME
        if name in plan
    }
    return _Plan(plan, hashlib.sha256(plan_bytes).hexdigest(), split_file, split_sha256, profiles)


def _merged(repo_root: Path, path_in_repo: str) -> bytes:
    read = merged_file(repo_root, path_in_repo)
    if isinstance(read, str):
        raise Refused(read)
    return read


def _toml(content: bytes, path: str) -> dict[str, Any]:
    try:
        return tomllib.loads(content.decode())
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise Refused(f"{path} can't be read: {error}") from error


def _read_arms(trials: SortedTrials, read: _Plan) -> dict[str, ArmReading]:
    """Check each arm's session records against the plan's build and profile."""
    readings = {}
    problems: list[str] = []
    for name, profile in read.profiles.items():
        found = [
            trial
            for (_, arm), of_task in trials.by_task_and_arm.items()
            if arm is ARM_OF_NAME[name]
            for trial in of_task
        ]
        reading = read_halter_arm(found, read.plan[name], profile)
        if isinstance(reading, list):
            problems += [f"{name}: {problem}" for problem in reading]
        else:
            readings[name] = reading
    if problems:
        raise Refused("\n".join(problems))
    return readings


def _second_grades(job: Job, folder: Path) -> _SecondGrades:
    """Read the jobs that graded a job's tries again, and check that they graded what they should.

    Every graded try that has a first state must have been graded again as it ended, and every
    try whose work changed as it stood at the first "done", each from the very state that the
    first run kept.
    """
    folder = folder.resolve()
    ends: dict[str, _State] = {}
    firsts: dict[str, _State] = {}
    not_saved: set[str] = set()
    for trial in job.trials:
        if trial.reward is None:
            continue
        name = trial.trial_name
        match first_state(trial.agent_dir.parent):
            case NotSaved():
                # Its grade at the end stands alone, and without a patch it could not get one.
                not_saved.add(name)
            case Unchanged():
                ends[name] = _graded_patch(trial)
            case Changed(patch=patch):
                ends[name] = _graded_patch(trial)
                firsts[name] = patch
            case Copied() as copied:
                ends[name] = copied.end
                if copied.changed:
                    firsts[name] = copied.first
    end_folder = folder.with_name(END_JOB.format(job=job.name))
    end_grades, end_lock = _regraded(end_folder, job, ends, GRADINGS_OF_AN_END, not_saved)
    locks = {"end_lock_sha256": end_lock}
    first_grades: Mapping[str, list[Trial]] = {}
    if firsts:
        first_folder = folder.with_name(FIRST_JOB.format(job=job.name))
        first_grades, locks["first_lock_sha256"] = _regraded(first_folder, job, firsts, 1)
    return _SecondGrades(end_grades, first_grades, locks)


def _regraded(
    folder: Path,
    job: Job,
    states: Mapping[str, _State],
    gradings_of_a_copy: int,
    passed_over: Set[str] = frozenset(),
) -> tuple[dict[str, list[Trial]], str]:
    """Return a second grading's trials by the try each graded, with the hash of its lock.

    A patch is graded once. `passed_over` names the tries that may be there and are not counted.
    """
    (regrade,) = _or_refused(read_jobs([folder]))
    digests = {trial.trial_name: trial.task_digest for trial in job.trials}
    found: dict[str, list[Trial]] = {name: [] for name in states}
    problems = []
    for trial in sorted(regrade.trials, key=lambda trial: trial.trial_name):
        name = trial.graded_again
        if name in passed_over:
            continue
        if name is None or name not in states:
            problems.append(f"{folder}: {trial.trial_name} grades {name}, which it should not")
            continue
        found[name].append(trial)
        problem = _graded_other_work(trial, name, states[name], digests[name])
        if problem is not None:
            problems.append(f"{folder}: {trial.trial_name} {problem}")
    for name, state in sorted(states.items()):
        gradings = gradings_of_a_copy if isinstance(state, str) else 1
        if len(found[name]) != gradings:
            problems.append(f"{folder}: grades {name} {len(found[name])} times, not {gradings}")
    if problems:
        raise Refused("\n".join(problems))
    return found, regrade.lock_sha256


def _graded_other_work(trial: Trial, name: str, state: _State, digest: str) -> str | None:
    """Say how a second grading's trial graded something else than the kept state of a try."""
    if isinstance(state, str):
        if trial.agent_name != DOES_NOTHING:
            return f"ran {trial.agent_name} on the copy of {name} before it was graded"
        return None if trial.graded_image == state else f"graded another copy than {name} kept"
    if trial.reward is None:
        # Harbor may have given up before it had a patch to grade. The try is lost by it.
        return None
    if trial.task_digest != digest:
        return f"graded {name} with another task digest"
    return None if _graded_patch(trial) == state else f"graded another patch than {name} saved"


def _graded_patch(trial: Trial) -> bytes:
    """The patch a trial's grader was given."""
    folder = trial.agent_dir.parent
    reason = unreadable_reason(folder / GRADED_PATCH, folder, MOST_PATCH_BYTES)
    if reason is not None:
        raise Refused(f"{trial.job_name}/{trial.trial_name}: its patch {reason}")
    return (folder / GRADED_PATCH).read_bytes()


def _read_verdicts(
    experiment: Path, plan: Mapping[str, Any], trials: SortedTrials
) -> Mapping[tuple[str, str], JudgedTry]:
    """Read the judge's verdicts on the run's passing tries, which a held-out run needs."""
    path = experiment / VERDICTS_NAME
    if not path.exists():
        if plan["tasks"]["split"] == Split.HELD_OUT:
            raise Refused(f"{path} is missing, and a held-out run is counted with the judge")
        return {}
    verdicts = _or_refused(read_verdicts(path))
    every_trial = [trial for found in trials.by_task_and_arm.values() for trial in found]
    problems = verdict_problems(every_trial, verdicts)
    if problems:
        raise Refused("\n".join(problems))
    return verdicts


def _task_rows(
    trials: SortedTrials,
    read: _Plan,
    second: Mapping[str, _SecondGrades],
    verdicts: Mapping[tuple[str, str], JudgedTry],
) -> list[dict[str, Any]]:
    """Return a row for each task and arm, its tries in the order of Harbor's trial names."""
    prices = price_table(read.profiles[ADDITION])
    if prices is None:
        raise Refused(f"{read.plan[ADDITION]['profile']} has no full price table")
    name_of = {arm: name for name, arm in ARM_OF_NAME.items()}
    rows = []
    for (task, arm), found in trials.by_task_and_arm.items():
        marks = (*HARBOR_SOURCE_MARKS, *dataset_names(read.split_file, task.benchmark))
        tries = [
            _try(
                trial,
                second[trial.job_name],
                verdicts.get((trial.job_name, trial.trial_name)),
                prices,
                marks,
            )
            for trial in sorted(found, key=lambda trial: trial.trial_name)
        ]
        row = {"benchmark": task.benchmark, "task": task.name, "project": task.project}
        rows.append({**row, "arm": name_of[arm], "tries": tries})
    return sorted(rows, key=lambda row: (row["benchmark"], row["task"], row["arm"]))


def _try(
    trial: Trial,
    second: _SecondGrades,
    judged: JudgedTry | None,
    prices: Mapping[str, float],
    marks: Sequence[str],
) -> dict[str, Any]:
    """One try with its grades at the first "done" and at the end, or why it has none.

    The two grades come from the same kind of grading. When nothing changed in between there is
    one state, so its second grade counts for both.
    """
    named = {"trial_name": trial.trial_name, "result_sha256": trial.result_sha256}
    if trial.reward is None:
        return {**named, "lost_class": trial.lost_class}
    state = first_state(trial.agent_dir.parent)
    if isinstance(state, NotSaved):
        return {**named, "lost_class": "FirstDoneNotSaved", "lost_reason": state.reason}
    ends = second.ends[trial.trial_name]
    end, first = ends[0], second.firsts.get(trial.trial_name, ends)[0]
    for graded in (*ends, first):
        if graded.reward is None:
            return {**named, "lost_class": graded.lost_class}
    whole = _row_through(trial, None, prices, marks)
    row = {
        **named,
        "live_reward": trial.reward,
        "first_reward": first.reward,
        "end_reward": end.reward,
        **({"end_again_reward": ends[1].reward} if isinstance(state, Copied) else {}),
        "changed": trial.trial_name in second.firsts,
        "said_done": state.done_seq is not None,
        "first_cost_usd": _row_through(trial, state.done_seq, prices, marks)["cost_usd"],
        "end_cost_usd": whole["cost_usd"],
        "minutes": trial.minutes,
        "fetched_task_source": whole["fetched_task_source"],
        **({"end_reason": whole["end_reason"]} if "end_reason" in whole else {}),
    }
    if judged is not None:
        row["judge_verdict"] = judged.verdict or NOT_CHOSEN
    if judged is not None and judged.verdict == UNEARNED:
        row["judge_reason"] = judged.reason
    return row


def _row_through(
    trial: Trial, through_seq: int | None, prices: Mapping[str, float], marks: Sequence[str]
) -> dict[str, Any]:
    """The try's own row, counted through one line of its record or to its end."""
    record = trial_record(trial, through_seq)
    if record is None or isinstance(record, str):
        raise Refused(record or f"{trial.trial_name} left no session record")
    return try_row(trial, record, prices, marks)


def _refuse_a_void_run(rows: Sequence[Mapping[str, Any]]) -> None:
    """Raise Refused when an arm lost too many tries or the grades of one state differ too often."""
    reasons = []
    for name in ARM_OF_NAME:
        tries = [one for row in rows if row["arm"] == name for one in row["tries"]]
        lost = sum("lost_class" in one for one in tries)
        if lost * VOID_ONE_IN > len(tries):
            reasons.append(
                f"the run is void: the {name} lost {lost} of its {len(tries)} planned tries, "
                f"more than 1 in {VOID_ONE_IN}"
            )
    compared = same_state(rows)
    if grades_differ_too_often(compared):
        names = ", ".join(compared["differing"])
        reasons.append(
            f"grading twice is not ready: {len(compared['differing'])} of {compared['tries']} "
            f"tries got two grades for one state, more than 1 in {DIFFERING_ONE_IN}: {names}"
        )
    if reasons:
        raise Refused("\n".join(reasons))


def _document(
    read: _Plan,
    trials: SortedTrials,
    readings: Mapping[str, ArmReading],
    second: Mapping[str, _SecondGrades],
    numbers: dict[str, Any],
    rows: list[dict[str, Any]],
) -> dict[str, Any]:
    """Assemble the result: where it came from, the numbers its rows give, and the rows."""
    every_trial = [trial for found in trials.by_task_and_arm.values() for trial in found]
    return {
        "schema_version": 1,
        "plan_sha256": read.sha256,
        "split": {
            "file": read.plan["tasks"]["split_file"],
            "sha256": read.split_sha256,
            "split": read.plan["tasks"]["split"],
        },
        "started_at": min(trial.started_at for trial in every_trial).isoformat(),
        "finished_at": max(trial.finished_at for trial in every_trial).isoformat(),
        "harbor": {
            "version": trials.harbor_version,
            "jobs": [
                {
                    "name": entry.job.name,
                    "benchmark": entry.benchmark,
                    "lock_sha256": entry.job.lock_sha256,
                    **second[entry.job.name].locks,
                }
                for entry in trials.jobs
            ],
        },
        "tool": {
            "version": version("halter-harness"),
            "bootstrap_seed": bootstrap_seed(read.sha256),
            "bootstrap_draws": BOOTSTRAP_DRAWS,
        },
        "manifests": {
            name: {**reading.manifest, "recorded_usd": reading.recorded_usd}
            for name, reading in readings.items()
        },
        **numbers,
        "task_rows": rows,
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Count the jobs named on the command line and write the experiment's graded-twice.json."""
    parser = argparse.ArgumentParser(prog="halter-graded-twice", description=__doc__)
    parser.add_argument("experiment", type=Path, help="the experiment's folder")
    parser.add_argument("jobs", type=Path, nargs="+", help="the finished jobs of the run itself")
    arguments = parser.parse_args(argv)
    path = arguments.experiment / GRADED_TWICE_NAME
    try:
        document = count_graded_twice(arguments.experiment, arguments.jobs)
    except Refused as refusal:
        print(refusal, file=sys.stderr)
        return 1
    failure = write_new_result(path, document)
    if failure is not None:
        print(failure, file=sys.stderr)
        return 1
    for warning in _warnings(document):
        print(f"warning: {warning}")
    print(f"wrote {path}: {json.dumps(document['decision'])}")
    return 0
