"""Say what a batch server must fetch or build before it can plan an experiment's jobs.

A comparison, or a run graded twice, needs the key each arm reads, a static Linux build of each
Halter commit its arms name, and the task folders of each dataset its split file was drawn from. So
does a measurement whose plan names arms, with the one dataset it runs. A Halter arm reads the key
its profile names. A reference harness reads the one Harbor names for its model's provider. A
measurement of inspectors needs its arms' keys, its judge's if it has one, and one build. A
task-check plan needs none of these, since Harbor reads its datasets by name and calls no model. A
run on the held-out split is a confirm, and a confirm also needs the judge, which reads every
passing try once the jobs end. Its line gives the seed of the judge's draw, taken from the plan's
hash like every other draw of a result. Each need is printed as one line for the batch script to act
on, keys and the judge first, so the script asks for their keys before the builds take their
minutes:

    key VARIABLE
    judge SEED
    build COMMIT
    dataset BENCHMARK NAME VERSION
"""

import argparse
import hashlib
import json
import re
import sys
import tomllib
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from harbor.agents.agent_auth_resolution import PROVIDERS, provider_aliases

from halter_harness.decision import Split
from halter_harness.finding_judge import KEY_VARIABLE
from halter_harness.inspector_plan import (
    ARMS_FILE,
    BadInspectorPlan,
    has_arms,
    profiles_of,
    read_arms,
)
from halter_harness.result_settings import bootstrap_seed

PLAN_FILE = "plan.toml"

# The tables that hold the arms of each kind of plan that compares them.
ARMS_OF_KIND = {
    "comparison": ("baseline", "candidate"),
    "graded-twice": ("addition", "alternative"),
}

# The batch script makes folder names and command words from these, so each is held to a shape
# that is safe as both.
COMMIT_SHAPE = re.compile(r"[0-9a-f]{40}")
BENCHMARK_SHAPE = re.compile(r"[a-z0-9][a-z0-9.-]*")
DATASET_SHAPE = re.compile(r"[a-z0-9][a-z0-9._-]*/[a-z0-9][a-z0-9._-]*")
VERSION_SHAPE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]*")
# The batch hands every key it holds to each of its processes through the environment, so a name
# such as PATH or LD_PRELOAD would change how the batch itself runs. Only a key's name is taken.
KEY_SHAPE = re.compile(r"[A-Z][A-Z0-9_]*_API_KEY")


class Refused(Exception):
    """The plan or its split file can't say what the batch needs."""


def named_arms(plan: dict[str, Any]) -> list[tuple[str, dict[str, Any]]]:
    """Each arm the plan runs with what to call it, or none for a plan that runs no arm.

    A measurement's arms are called after their profiles. Those of inspectors are not in the plan.
    """
    if plan.get("kind") == "measurement":
        return [(str(arm.get("profile")), arm) for arm in plan.get("arms", [])]
    return [(name, plan.get(name, {})) for name in ARMS_OF_KIND.get(str(plan.get("kind")), ())]


def batch_inputs(experiment: Path) -> list[str]:
    """Return one line per key, judge, build and dataset the experiment's jobs need, in that
    order."""
    try:
        plan_bytes = (experiment / PLAN_FILE).read_bytes()
        plan = tomllib.loads(plan_bytes.decode())
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise Refused(f"{experiment / PLAN_FILE}: can't be read: {error}") from None
    if plan.get("kind") == "measurement" and has_arms(experiment):
        return _inspector_inputs(experiment)
    arms = named_arms(plan)
    if not arms:
        return []
    builds: list[str] = []
    keys: list[str] = []
    for name, arm in arms:
        if arm.get("kind") == "reference":
            variable = reference_key_variable(str(arm.get("model")), name)
            if f"key {variable}" not in keys:
                keys.append(f"key {variable}")
        if arm.get("kind") != "halter":
            continue
        commit = str(arm.get("commit"))
        if not COMMIT_SHAPE.fullmatch(commit):
            raise Refused(f"{name}: {commit!r} is not a full commit id")
        if f"build {commit}" not in builds:
            builds.append(f"build {commit}")
        variable = profile_key_variable(experiment.parent.parent / str(arm.get("profile")), name)
        if variable is not None and f"key {variable}" not in keys:
            keys.append(f"key {variable}")
    judge = []
    if plan.get("tasks", {}).get("split") == Split.HELD_OUT:
        judge.append(f"judge {bootstrap_seed(hashlib.sha256(plan_bytes).hexdigest())}")
    lines = keys + judge + builds
    split_path = experiment.parent / str(plan.get("tasks", {}).get("split_file"))
    try:
        split = json.loads(split_path.read_text())
    except (OSError, ValueError) as error:
        raise Refused(f"{split_path}: can't be read: {error}") from None
    only = plan.get("tasks", {}).get("benchmark")
    for dataset in split.get("datasets", []):
        if only is not None and dataset.get("benchmark") != only:
            continue
        fields = (dataset.get("benchmark"), dataset.get("name"), dataset.get("version"))
        shapes = (BENCHMARK_SHAPE, DATASET_SHAPE, VERSION_SHAPE)
        if not all(
            isinstance(field, str) and shape.fullmatch(field)
            for field, shape in zip(fields, shapes, strict=True)
        ):
            raise Refused(f"{split_path}: a dataset's benchmark, name or version is malformed")
        lines.append("dataset " + " ".join(fields))
    return lines


def _inspector_inputs(experiment: Path) -> list[str]:
    """What a measurement of inspectors needs: the arms' keys, its judge's when it has one and one
    build. The judge works between the jobs, so it reads its key where the arms' keys are."""
    try:
        profiles = profiles_of(experiment)
        written = read_arms(experiment)
    except BadInspectorPlan as error:
        raise Refused(str(error)) from None
    commit = str(written.get("commit"))
    if not COMMIT_SHAPE.fullmatch(commit):
        raise Refused(f"{ARMS_FILE}: {commit!r} is not a full commit id")
    keys = [profile_key_variable(profile, name) for name, profile in profiles]
    if "judge" in written:
        keys.append(KEY_VARIABLE)
    return [f"key {key}" for key in dict.fromkeys(keys) if key] + [f"build {commit}"]


def profile_key_variable(profile_path: Path, arm: str) -> str | None:
    """The variable the arm's profile reads its key from, or None when it names none."""
    try:
        profile = tomllib.loads(profile_path.read_text())
    except (OSError, tomllib.TOMLDecodeError) as error:
        raise Refused(f"{arm}: profile {profile_path} can't be read: {error}") from None
    model = profile.get("model")
    variable = model.get("api_key_env") if isinstance(model, dict) else None
    if variable is None:
        return None
    return _checked_key_variable(variable, f"profile {profile_path}", arm)


def reference_key_variable(model: str, arm: str) -> str:
    """The variable Harbor hands a reference harness its key from, for the model's provider."""
    provider = model.split("/", 1)[0] if "/" in model else ""
    access = PROVIDERS.get(provider_aliases().get(provider, provider))
    if access is None or not access.api_key_candidate_names:
        raise Refused(f"{arm}: Harbor names no key for the provider of model {model!r}")
    return _checked_key_variable(access.api_key_candidate_names[0], f"model {model!r}", arm)


def _checked_key_variable(variable: object, source: str, arm: str) -> str:
    """The key's variable name, refused unless the batch can hold it safely."""
    if not isinstance(variable, str) or not KEY_SHAPE.fullmatch(variable):
        raise Refused(
            f"{arm}: {source} reads its key from {variable!r}, and a batch takes only a name "
            "of capital letters, digits and '_' that ends in _API_KEY"
        )
    return variable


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
