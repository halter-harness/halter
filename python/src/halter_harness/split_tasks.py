"""Write a task split file from the task folders, the task checks, the family map and a seed.

The file is written once, committed and never edited. Every number in it comes from the
inputs, so anyone holding them can draw it again and get the same file.
"""

import argparse
import json
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from halter_harness.check_experiments import SCHEMA_FOLDER, load_validator, schema_errors
from halter_harness.job_folder import CheckTry, JobRefused, read_check_job
from halter_harness.split_draw import (
    EXPECTED_REWARD,
    DrawnTask,
    check_problems,
    draw_benchmark,
)
from halter_harness.split_rules import split_file_problems
from halter_harness.task_families import FamiliesRefused, read_families
from halter_harness.task_pool import (
    Dataset,
    PoolRefused,
    PoolTask,
    dataset_content_digest,
    read_pool,
)

SPLIT_SCHEMA = "split.schema.json"

# The share of a benchmark the checks may remove before the pool's sizes no longer hold and
# the owner has to look at it first.
MOST_REMOVED_PERCENT = 25


class Refused(Exception):
    """The inputs can't give a split file. Each line of the message is one reason."""


def main(argv: Sequence[str] | None = None) -> int:
    """Draw the split and write it to a new file, or say why it can't be drawn."""
    arguments = _parser().parse_args(argv)
    try:
        split = draw_split(
            datasets=[_dataset(values) for values in arguments.dataset],
            check_jobs=[Path(folder) for folder in arguments.checks],
            families=Path(arguments.families),
            seed=arguments.seed,
            most_removed_percent=arguments.most_removed_percent,
        )
        write_split(split, Path(arguments.out))
    except Refused as refusal:
        print(f"no split file written:\n{refusal}", file=sys.stderr)
        return 1
    print(summary(split))
    return 0


def draw_split(
    datasets: Sequence[Dataset],
    check_jobs: Sequence[Path],
    families: Path,
    seed: int,
    most_removed_percent: int,
) -> dict[str, Any]:
    """Draw every dataset's tasks and return the split file's content.

    Raises Refused when a folder can't be read, when the checks don't cover the pool, or when
    the checks remove more than `most_removed_percent` of any benchmark.
    """
    family_of = read_families(families)
    if isinstance(family_of, FamiliesRefused):
        raise Refused("\n".join(family_of.reasons))
    pools = _read_pools(datasets, family_of)
    tries = _read_checks(check_jobs)
    problems = check_problems([task for pool in pools for task in pool], tries)
    problems += _families_outside_pool(family_of, pools)
    if problems:
        raise Refused("\n".join(problems))

    drawn = [draw_benchmark(pool, tries, seed) for pool in pools]
    too_many = [
        message
        for dataset, tasks in zip(datasets, drawn, strict=True)
        if (message := _too_many_removed(dataset, tasks, most_removed_percent)) is not None
    ]
    if too_many:
        raise Refused("\n".join(too_many))
    return {
        "schema_version": 1,
        "seed": seed,
        "datasets": [
            {
                "benchmark": dataset.benchmark,
                "name": dataset.name,
                "version": dataset.version,
                "content_digest": dataset_content_digest(dataset, pool),
            }
            for dataset, pool in zip(datasets, pools, strict=True)
        ],
        "tasks": [_task_line(task) for tasks in drawn for task in tasks],
    }


def write_split(split: dict[str, Any], out: Path) -> None:
    """Check the split against its schema and rules, then write it to a file that is new.

    The schema is the one in the experiments folder that holds `out`'s folder. Raises Refused
    when the split breaks the schema or a rule, or when the file already exists.
    """
    schema = out.parent.parent / SCHEMA_FOLDER / SPLIT_SCHEMA
    if not schema.is_file():
        raise Refused(f"{out}: no {SPLIT_SCHEMA} in {schema.parent}, so it is not a splits folder")
    problems = schema_errors(load_validator(schema), split, str(out))
    problems += split_file_problems(split, str(out))
    if problems:
        raise Refused("\n".join(problems))
    try:
        with out.open("x") as file:
            file.write(json.dumps(split, indent=2) + "\n")
    except FileExistsError:
        raise Refused(f"{out}: already exists, and a split file is never written over") from None


def summary(split: dict[str, Any]) -> str:
    """One line per benchmark with the count in each split."""
    lines: list[str] = []
    for dataset in split["datasets"]:
        splits = [
            task["split"] for task in split["tasks"] if task["benchmark"] == dataset["benchmark"]
        ]
        lines.append(
            f"{dataset['benchmark']}: {splits.count('dev')} dev, "
            f"{splits.count('held-out')} held-out, {splits.count('removed')} removed"
        )
    return "\n".join(lines)


def _read_pools(
    datasets: Sequence[Dataset], family_of: dict[tuple[str, str], str]
) -> list[tuple[PoolTask, ...]]:
    """Read each dataset's tasks, or raise Refused with every reason found."""
    reasons: list[str] = []
    pools: list[tuple[PoolTask, ...]] = []
    for dataset in datasets:
        pool = read_pool(dataset, family_of)
        if isinstance(pool, PoolRefused):
            reasons.extend(pool.reasons)
        else:
            pools.append(pool)
    benchmarks = [dataset.benchmark for dataset in datasets]
    if len(set(benchmarks)) != len(benchmarks):
        reasons.append(f"a benchmark is named twice: {', '.join(benchmarks)}")
    # A check try names its task but not its benchmark, so a task name must be in one pool.
    benchmark_of: dict[str, str] = {}
    for pool in pools:
        for task in pool:
            earlier = benchmark_of.setdefault(task.name, task.benchmark)
            if earlier != task.benchmark:
                reasons.append(f"task {task.name} is in both {earlier} and {task.benchmark}")
    if reasons:
        raise Refused("\n".join(reasons))
    return pools


def _read_checks(check_jobs: Sequence[Path]) -> list[CheckTry]:
    """Read the tries of every check job, or raise Refused with every reason found.

    A job given twice and a trial found in two jobs, as in a copied job folder, are refused.
    """
    reasons: list[str] = []
    tries: list[CheckTry] = []
    seen: set[Path] = set()
    for folder in check_jobs:
        # The same job given twice would count one run of a check as two.
        if folder.resolve() in seen:
            reasons.append(f"{folder}: given more than once")
            continue
        seen.add(folder.resolve())
        read = read_check_job(folder)
        if isinstance(read, JobRefused):
            reasons.extend(f"{folder}: {reason}" for reason in read.reasons)
        else:
            tries.extend(read)
    trial_names = [check.trial_name for check in tries]
    for name in sorted({name for name in trial_names if trial_names.count(name) > 1}):
        reasons.append(f"trial {name} is in more than one check job")
    if reasons:
        raise Refused("\n".join(reasons))
    return tries


def _families_outside_pool(
    family_of: dict[tuple[str, str], str], pools: Sequence[tuple[PoolTask, ...]]
) -> list[str]:
    """Name each task of the family map that no pool holds, since it is likely misspelled."""
    in_pools = {(task.benchmark, task.name) for pool in pools for task in pool}
    return [
        f"family {family!r} names {name} of {benchmark}, which is not in the pool"
        for (benchmark, name), family in sorted(family_of.items())
        if (benchmark, name) not in in_pools
    ]


def _too_many_removed(dataset: Dataset, tasks: list[DrawnTask], most_percent: int) -> str | None:
    """Say so when the checks removed more than `most_percent` of a benchmark's tasks."""
    removed = sum(task.split == "removed" for task in tasks)
    if removed * 100 <= most_percent * len(tasks):
        return None
    return (
        f"{dataset.benchmark}: the checks removed {removed} of {len(tasks)} tasks, more than "
        f"{most_percent}%, so the pool's sizes no longer hold. Show the owner before any draw."
    )


def _task_line(drawn: DrawnTask) -> dict[str, Any]:
    """The split file's line for one task."""
    line: dict[str, Any] = {
        "benchmark": drawn.task.benchmark,
        "name": drawn.task.name,
        "digest": drawn.task.digest,
        "project": drawn.task.project,
        "split": drawn.split,
    }
    if drawn.removed_because is not None:
        line["removed_because"] = drawn.removed_because
    line["checks"] = {
        agent: [
            {"error": check.error} if check.error is not None else {"reward": check.reward}
            for check in drawn.checks[agent]
        ]
        for agent in EXPECTED_REWARD
    }
    return line


def _dataset(values: list[str]) -> Dataset:
    """A dataset from the four values of one --dataset option."""
    benchmark, name, version, tasks_folder = values
    return Dataset(benchmark, name, version, Path(tasks_folder))


def _parser() -> argparse.ArgumentParser:
    """The command's options."""
    parser = argparse.ArgumentParser(prog="halter-split-tasks", description=__doc__)
    parser.add_argument(
        "--dataset",
        nargs=4,
        action="append",
        required=True,
        metavar=("BENCHMARK", "NAME", "VERSION", "TASKS_FOLDER"),
        help="a dataset's short name, its name and version on Harbor Hub, and its task folders",
    )
    parser.add_argument(
        "--checks",
        action="append",
        required=True,
        metavar="JOB_FOLDER",
        help="a finished Harbor job of the nop and oracle agents; give each job folder",
    )
    parser.add_argument("--families", required=True, help="the map of task families, in TOML")
    parser.add_argument("--seed", type=int, required=True, help="the draw's seed, 0 or more")
    parser.add_argument(
        "--most-removed-percent",
        type=int,
        default=MOST_REMOVED_PERCENT,
        help=f"the share of a benchmark the checks may remove (default {MOST_REMOVED_PERCENT})",
    )
    parser.add_argument("--out", required=True, help="the new file in experiments/splits/")
    return parser
