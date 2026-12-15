"""Check every experiment folder against the plan and result schemas."""

import hashlib
import json
import sys
import tomllib
from pathlib import Path

from jsonschema import Draft202012Validator, FormatChecker


def load_validator(schema_path: Path) -> Draft202012Validator:
    """Build a validator that also checks formats such as date-time and uri."""
    schema = json.loads(schema_path.read_text())
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema, format_checker=FormatChecker())


def schema_errors(validator: Draft202012Validator, document: object, label: str) -> list[str]:
    """List each schema error with the file and the path to the bad field."""
    return [
        f"{label}: {'/'.join(map(str, error.absolute_path)) or '(top)'}: {error.message}"
        for error in validator.iter_errors(document)
    ]


def check_folder(
    folder: Path, plan_validator: Draft202012Validator, result_validator: Draft202012Validator
) -> list[str]:
    """Return every problem found in one experiment folder."""
    plan_path = folder / "plan.toml"
    if not plan_path.is_file():
        return [f"{folder}: missing plan.toml"]

    plan_bytes = plan_path.read_bytes()
    try:
        plan = tomllib.loads(plan_bytes.decode())
    except tomllib.TOMLDecodeError as error:
        return [f"{plan_path}: not valid TOML: {error}"]
    problems = schema_errors(plan_validator, plan, str(plan_path))

    result_path = folder / "result.json"
    if not result_path.is_file():
        return problems

    try:
        result = json.loads(result_path.read_text())
    except json.JSONDecodeError as error:
        return [*problems, f"{result_path}: not valid JSON: {error}"]
    problems += schema_errors(result_validator, result, str(result_path))

    # The plan is frozen once a result exists: a change after the run would hide what was promised.
    plan_hash = hashlib.sha256(plan_bytes).hexdigest()
    if isinstance(result, dict) and result.get("plan_sha256") != plan_hash:
        problems.append(f"{plan_path}: changed after its result was recorded")
    return problems


def check_experiments(experiments_dir: Path) -> list[str]:
    """Return every problem found under the experiments folder."""
    schema_dir = experiments_dir / "schema"
    plan_validator = load_validator(schema_dir / "plan.schema.json")
    result_validator = load_validator(schema_dir / "result.schema.json")
    problems: list[str] = []
    for folder in sorted(p for p in experiments_dir.iterdir() if p.is_dir() and p != schema_dir):
        problems += check_folder(folder, plan_validator, result_validator)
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
