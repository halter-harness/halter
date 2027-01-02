"""Check the experiment folders and split files against their schemas and each other."""

import hashlib
import json
import sys
import tomllib
from collections import Counter
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from functools import cache
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator, FormatChecker

from halter_harness.decision import Split
from halter_harness.graded_twice_numbers import (
    ALTERNATIVE,
    ARMS,
    GradedTwiceSettings,
    graded_twice_numbers,
)
from halter_harness.planned_tasks import PlannedTask, planned_tasks
from halter_harness.result_recompute import differences, recomputed_problems
from halter_harness.result_settings import BOOTSTRAP_DRAWS, bootstrap_seed
from halter_harness.split_rules import rows_outside_split, split_file_problems

SCHEMA_FOLDER = "schema"
SPLITS_FOLDER = "splits"
GRADED_TWICE_NAME = "graded-twice.json"

# Each plan version keeps its own schema, so a plan written before a new version stays valid.
PLAN_SCHEMAS = {1: "plan-v1.schema.json", 2: "plan.schema.json"}

# The fields of a plan's arm that its result's manifest repeats, for each kind of arm.
MANIFEST_KEYS_FROM_PLAN = {
    "halter": ("kind", "commit"),
    "reference": ("kind", "agent", "version", "model"),
}


@dataclass(frozen=True)
class Validators:
    """One validator for each kind of file the experiments folder holds."""

    plans: dict[int, Draft202012Validator]
    result: Draft202012Validator
    graded_twice: Draft202012Validator
    split: Draft202012Validator


def load_validator(schema_path: Path) -> Draft202012Validator:
    """Build a validator that also checks formats such as date-time and uri."""
    return _validator(schema_path.read_text())


# Checking a schema takes longer than checking a document against it, and one count needs each
# schema several times.
@cache
def _validator(schema_text: str) -> Draft202012Validator:
    schema = json.loads(schema_text)
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema, format_checker=FormatChecker())


def load_validators(schema_dir: Path) -> Validators:
    """Load the plan schema of every version and the schemas of the results and the split."""
    return Validators(
        plans={
            version: load_validator(schema_dir / name) for version, name in PLAN_SCHEMAS.items()
        },
        result=load_validator(schema_dir / "result.schema.json"),
        graded_twice=load_validator(schema_dir / "graded-twice.schema.json"),
        split=load_validator(schema_dir / "split.schema.json"),
    )


def schema_errors(validator: Draft202012Validator, document: object, label: str) -> list[str]:
    """List each schema error with the file and the path to the bad field."""
    return [
        f"{label}: {'/'.join(map(str, error.absolute_path)) or '(top)'}: {error.message}"
        for error in validator.iter_errors(document)
    ]


def sha256_of(path: Path) -> str:
    """The hex sha256 of a file's bytes."""
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check_plan(plan: dict[str, Any], label: str, validators: Validators) -> list[str]:
    """Check a plan against the schema of the version it names."""
    version = plan.get("schema_version")
    validator = validators.plans.get(version) if isinstance(version, int) else None
    if validator is None:
        known = ", ".join(str(v) for v in sorted(validators.plans))
        return [f"{label}: schema_version {version!r} is not one this checker knows ({known})"]
    return schema_errors(validator, plan, label)


def measurement_problems(plan: dict[str, Any], label: str) -> list[str]:
    """Check that a measurement names each input once and counts only over its inputs.

    The plan must already fit its schema.
    """
    names = [entry["name"] for entry in plan["inputs"]]
    problems = [
        f"{label}: names the input {name!r} more than once"
        for name in sorted({name for name in names if names.count(name) > 1})
    ]
    for count in plan["counts"]:
        problems += [
            f"{label}: counts {count['count']!r} over {name!r}, which is not one of its inputs"
            for name in count["over"]
            if name not in names
        ]
    return problems


def split_file_of(plan: dict[str, Any]) -> str | None:
    """The split file a plan names, or None for a plan that names none.

    Only a version 2 comparison, run graded twice or measurement with arms has one: any other
    version 2 plan has no tasks table, and a version 1 plan's names a dataset instead.
    """
    tasks = plan.get("tasks")
    split_file = tasks.get("split_file") if isinstance(tasks, dict) else None
    return split_file if isinstance(split_file, str) else None


def split_problems(
    result: dict[str, Any],
    plan: dict[str, Any],
    experiments_dir: Path,
    validators: Validators,
    label: str,
    arms: Sequence[str],
) -> list[str]:
    """Check that a result names the plan's split, that the file is unchanged, and its tasks."""
    split_file, split = plan["tasks"]["split_file"], result["split"]
    problems = []
    if split["file"] != split_file:
        problems.append(f"{label}: names split file {split['file']!r}, the plan {split_file!r}")
    if split["split"] != plan["tasks"]["split"]:
        problems.append(f"{label}: names split {split['split']!r}, the plan another")
    path = experiments_dir / split_file
    if not path.is_file():
        # The plan's own check has already said the file is missing.
        return problems
    if split["sha256"] != sha256_of(path):
        return [*problems, f"{label}: {split_file} changed after the result was written"]
    split_document = json.loads(path.read_text())
    if validators.split.is_valid(split_document):
        problems += rows_outside_split(result["task_rows"], split_document, split["split"], label)
        planned = planned_tasks(
            split_document, split["split"], plan["tasks"].get("tasks_per_benchmark")
        )
        problems += planned_task_problems(
            result["task_rows"], planned, plan["tries_per_task"], label, arms
        )
    return problems


def planned_task_problems(
    task_rows: list[dict[str, Any]],
    planned: Sequence[PlannedTask],
    tries_per_task: int,
    label: str,
    arms: Sequence[str],
) -> list[str]:
    """Name each planned task and arm without one row of the planned tries, and each extra task.

    A result that leaves out a task it planned, or some tries of one, could hide a failure.
    """
    counts = Counter((row["benchmark"], row["task"], row["arm"]) for row in task_rows)
    rows = set(counts)
    problems = [
        f"{label}: holds {count} rows for {benchmark}/{task} in the {arm}, not one"
        for (benchmark, task, arm), count in sorted(counts.items())
        if count != 1
    ]
    problems += [
        f"{label}: {row['benchmark']}/{row['task']} has {len(row['tries'])} tries in the "
        f"{row['arm']}, the plan {tries_per_task}"
        for row in task_rows
        if len(row["tries"]) != tries_per_task
    ]
    names = {(task.benchmark, task.name) for task in planned}
    problems += [
        f"{label}: has no row for {task.benchmark}/{task.name} in the {arm}"
        for task in planned
        for arm in arms
        if (task.benchmark, task.name, arm) not in rows
    ]
    problems += [
        f"{label}: holds {benchmark}/{task}, which the plan's count per benchmark leaves out"
        for benchmark, task in sorted({(b, t) for b, t, _ in rows} - names)
    ]
    return problems


def arm_problems(result: dict[str, Any], plan: dict[str, Any]) -> list[str]:
    """Check that each arm of a result is the arm its plan names."""
    problems = []
    for arm in ("baseline", "candidate"):
        planned, manifest = plan[arm], result["arms"][arm]["manifest"]
        # A Halter arm's profile is named by its file in the plan and by its hash in the result,
        # and halter-result compares the two before it writes anything.
        keys = MANIFEST_KEYS_FROM_PLAN[planned["kind"]]
        differing = [key for key in keys if manifest.get(key) != planned[key]]
        if differing:
            problems.append(f"result.json: {arm} differs from the plan in {', '.join(differing)}")
    return problems


def check_result_against_plan(
    result: dict[str, Any], plan: dict[str, Any], experiments_dir: Path, validators: Validators
) -> list[str]:
    """Check that a result agrees with its plan and with the plan's split file.

    Both must already fit their schemas.
    """
    if plan.get("kind") != "comparison":
        return ["result.json: only a version 2 comparison plan can have a result"]
    problems = split_problems(
        result, plan, experiments_dir, validators, "result.json", ("baseline", "candidate")
    )
    if result["claim"] != plan["claim"]:
        problems.append(f"result.json: claims {result['claim']!r}, the plan {plan['claim']!r}")
    return problems + arm_problems(result, plan) + recomputed_problems(result, "result.json")


def alternative_gain(
    plan: Mapping[str, Any], experiments_dir: Path, validators: Validators
) -> float | list[str] | None:
    """The alternative's gain from the earlier result a plan names, or None when it names none.

    The earlier run may have used the development tasks, so a held-out run need not pay for the
    alternative again. Returns why the earlier result can't stand in: it is missing or malformed,
    has no alternative, or its plan ran another model, provider or snapshot.
    """
    name = plan.get("alternative_result")
    if name is None:
        return None
    folder = experiments_dir / name
    try:
        earlier = json.loads((folder / GRADED_TWICE_NAME).read_text())
        model = tomllib.loads((folder / "plan.toml").read_text())["model"]
    except (OSError, ValueError, KeyError) as error:
        return [f"{folder}: holds no gain of the alternative: {error!r}"]
    problems = schema_errors(validators.graded_twice, earlier, f"{folder}/{GRADED_TWICE_NAME}")
    if problems:
        return problems
    if ALTERNATIVE not in earlier["arms"]:
        return [f"{folder}: holds no gain of the alternative: it had none"]
    if model != plan["model"]:
        return [f"{folder}: measured the alternative on {model}, not on {plan['model']}"]
    return float(earlier["arms"][ALTERNATIVE]["gain"]["estimate"])


def check_graded_twice(
    result: dict[str, Any], plan: dict[str, Any], experiments_dir: Path, validators: Validators
) -> list[str]:
    """Check a graded-twice result against its schema, its plan and what its own rows give."""
    label = GRADED_TWICE_NAME
    problems = schema_errors(validators.graded_twice, result, label)
    if problems:
        return problems
    if plan.get("kind") != "graded-twice":
        return [f"{label}: only the plan of a run graded twice can have it"]
    arms = [arm for arm in ARMS if arm in plan]
    problems = split_problems(result, plan, experiments_dir, validators, label, arms)
    if set(result["manifests"]) != set(arms):
        return [*problems, f"{label}: holds other arms than the plan"]
    problems += [
        f"{label}: the {arm} ran another commit than the plan's"
        for arm in arms
        if result["manifests"][arm]["commit"] != plan[arm]["commit"]
    ]
    gain = alternative_gain(plan, experiments_dir, validators)
    if isinstance(gain, list):
        return problems + gain
    settings = GradedTwiceSettings(
        split=Split(plan["tasks"]["split"]),
        bootstrap_seed=bootstrap_seed(result["plan_sha256"]),
        bootstrap_draws=BOOTSTRAP_DRAWS,
        alternative_gain=gain,
    )
    tool = result["tool"]
    if (tool["bootstrap_seed"], tool["bootstrap_draws"]) != (
        settings.bootstrap_seed,
        settings.bootstrap_draws,
    ):
        problems.append(f"{label}: its seed and draws are not the ones the plan's hash gives")
    try:
        numbers = graded_twice_numbers(result["task_rows"], settings)
    except ValueError as error:
        return [*problems, f"{label}: its task rows can't be counted: {error}"]
    written = {key: result[key] for key in numbers}
    return problems + [
        f"{label}: {path} differs from what its task rows give"
        for path in differences(written, numbers, "")
    ]


def check_folder(folder: Path, experiments_dir: Path, validators: Validators) -> list[str]:
    """Return every problem found in one experiment folder."""
    plan_path = folder / "plan.toml"
    if not plan_path.is_file():
        return [f"{folder}: missing plan.toml"]

    plan_bytes = plan_path.read_bytes()
    try:
        plan = tomllib.loads(plan_bytes.decode())
    except tomllib.TOMLDecodeError as error:
        return [f"{plan_path}: not valid TOML: {error}"]
    problems = check_plan(plan, str(plan_path), validators)
    if not problems and plan.get("kind") == "measurement":
        problems = measurement_problems(plan, str(plan_path))

    split_file = split_file_of(plan)
    if split_file is not None and not (experiments_dir / split_file).is_file():
        problems.append(f"{plan_path}: names split file {split_file}, which does not exist")

    checks = (
        ("result.json", validators.result, check_result_against_plan),
        (GRADED_TWICE_NAME, validators.graded_twice, check_graded_twice),
    )
    for name, validator, check_against_plan in checks:
        result_path = folder / name
        if not result_path.is_file():
            continue
        try:
            result = json.loads(result_path.read_text())
        except json.JSONDecodeError as error:
            problems.append(f"{result_path}: not valid JSON: {error}")
            continue
        result_errors = schema_errors(validator, result, str(result_path))
        if result_errors:
            problems += result_errors
            continue
        # The plan is frozen once a result exists: a change after the run would hide what was
        # promised.
        if result["plan_sha256"] != hashlib.sha256(plan_bytes).hexdigest():
            problems.append(f"{plan_path}: changed after its result was recorded")
        # The checks below read the plan's fields, which a plan with schema errors may lack.
        if not problems:
            found = check_against_plan(result, plan, experiments_dir, validators)
            problems += [f"{folder}/{problem}" for problem in found]
    return problems


def check_splits(splits_dir: Path, validator: Draft202012Validator) -> list[str]:
    """Check every split file in the splits folder against the split schema."""
    problems: list[str] = []
    for path in sorted(splits_dir.glob("*.json")):
        try:
            split = json.loads(path.read_text())
        except json.JSONDecodeError as error:
            problems.append(f"{path}: not valid JSON: {error}")
            continue
        errors = schema_errors(validator, split, str(path))
        problems += errors or split_file_problems(split, str(path))
    return problems


def check_experiments(experiments_dir: Path) -> list[str]:
    """Return every problem found under the experiments folder."""
    validators = load_validators(experiments_dir / SCHEMA_FOLDER)
    problems = check_splits(experiments_dir / SPLITS_FOLDER, validators.split)
    not_experiments = {SCHEMA_FOLDER, SPLITS_FOLDER}
    for folder in sorted(p for p in experiments_dir.iterdir() if p.is_dir()):
        if folder.name not in not_experiments:
            problems += check_folder(folder, experiments_dir, validators)
    return problems


def main() -> int:
    """Check the folder named on the command line and print what is wrong."""
    if len(sys.argv) != 2:
        print("usage: halter-check-experiments <experiments folder>", file=sys.stderr)
        return 2
    problems = check_experiments(Path(sys.argv[1]))
    for problem in problems:
        print(problem, file=sys.stderr)
    if problems:
        return 1
    print("experiments: all folders match their schemas")
    return 0


if __name__ == "__main__":
    sys.exit(main())
