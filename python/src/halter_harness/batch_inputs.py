"""Say what a batch server must fetch or build before it can plan an experiment's jobs.

A comparison needs a static Linux build of each Halter commit its arms name, and the task folders
of each dataset its split file was drawn from. A task-check plan needs neither, since Harbor reads
its datasets by name. Each need is printed as one line for the batch script to act on:

    build COMMIT
    dataset BENCHMARK NAME VERSION
"""

import argparse
import json
import re
import sys
import tomllib
from collections.abc import Sequence
from pathlib import Path

PLAN_FILE = "plan.toml"

# The batch script makes folder names and command words from these, so each is held to a shape
# that is safe as both.
COMMIT_SHAPE = re.compile(r"[0-9a-f]{40}")
BENCHMARK_SHAPE = re.compile(r"[a-z0-9][a-z0-9.-]*")
DATASET_SHAPE = re.compile(r"[a-z0-9][a-z0-9._-]*/[a-z0-9][a-z0-9._-]*")
VERSION_SHAPE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*")


class Refused(Exception):
    """The plan or its split file can't say what the batch needs."""


def batch_inputs(experiment: Path) -> list[str]:
    """Return one line per build and dataset the experiment's jobs need, builds first."""
    try:
        plan = tomllib.loads((experiment / PLAN_FILE).read_text())
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise Refused(f"{experiment / PLAN_FILE}: can't be read: {error}") from None
    if plan.get("kind") != "comparison":
        return []
    lines: list[str] = []
    for name in ("baseline", "candidate"):
        arm = plan.get(name, {})
        if arm.get("kind") != "halter":
            continue
        commit = str(arm.get("commit"))
        if not COMMIT_SHAPE.fullmatch(commit):
            raise Refused(f"{name}: {commit!r} is not a full commit id")
        line = f"build {commit}"
        if line not in lines:
            lines.append(line)
    split_path = experiment.parent / str(plan.get("tasks", {}).get("split_file"))
    try:
        split = json.loads(split_path.read_text())
    except (OSError, ValueError) as error:
        raise Refused(f"{split_path}: can't be read: {error}") from None
    for dataset in split.get("datasets", []):
        fields = (dataset.get("benchmark"), dataset.get("name"), dataset.get("version"))
        shapes = (BENCHMARK_SHAPE, DATASET_SHAPE, VERSION_SHAPE)
        if not all(
            isinstance(field, str) and shape.fullmatch(field)
            for field, shape in zip(fields, shapes, strict=True)
        ):
            raise Refused(f"{split_path}: a dataset's benchmark, name or version is malformed")
        lines.append("dataset " + " ".join(fields))
    return lines


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.batch_inputs EXPERIMENT` and print what the batch needs."""
    parser = argparse.ArgumentParser(prog="batch_inputs", description=__doc__)
    parser.add_argument("experiment", type=Path, help="the experiment's folder")
    arguments = parser.parse_args(argv)
    try:
        lines = batch_inputs(arguments.experiment)
    except Refused as error:
        print(f"batch_inputs: {error}", file=sys.stderr)
        return 1
    for line in lines:
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main())
