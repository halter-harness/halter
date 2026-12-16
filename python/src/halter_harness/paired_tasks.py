"""A result's task rows gathered into one entry per task, with the tries of both arms side by side.

A row and its tries have the shape of `result.json`'s task rows. A graded try has a `reward` of
0 or 1, and a lost try a `lost_class` instead.
"""

import math
from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

Try = dict[str, Any]


class Arm(StrEnum):
    """One side of a comparison, by the name its task rows use."""

    BASELINE = "baseline"
    CANDIDATE = "candidate"


@dataclass(frozen=True)
class PairedTask:
    """One task with every try of each arm, in the order the task rows list them."""

    benchmark: str
    task: str
    project: str
    baseline: tuple[Try, ...]
    candidate: tuple[Try, ...]

    def tries(self, arm: Arm) -> tuple[Try, ...]:
        """Return the tries of one arm."""
        match arm:
            case Arm.BASELINE:
                return self.baseline
            case Arm.CANDIDATE:
                return self.candidate

    def is_scored(self) -> bool:
        """Say whether both arms have at least one graded try, so the task counts in a score."""
        return bool(rewards(self.baseline)) and bool(rewards(self.candidate))


def paired_tasks(task_rows: Sequence[dict[str, Any]]) -> list[PairedTask]:
    """Return one entry per task, sorted by benchmark and task name.

    Raises ValueError when a task lacks a row for an arm, has two rows for one arm, names two
    projects, or has a try with a cost but no tokens or tokens but no cost. A try's cost is worked
    out from its tokens, so a try without tokens is one whose cost nobody knows.
    """
    rows_of: defaultdict[tuple[str, str], dict[str, dict[str, Any]]] = defaultdict(dict)
    for row in task_rows:
        if any(("tokens" in one_try) != ("cost_usd" in one_try) for one_try in row["tries"]):
            raise ValueError(
                f"{row['benchmark']}/{row['task']} has a try with tokens or a cost alone"
            )
        arms = rows_of[(row["benchmark"], row["task"])]
        if row["arm"] in arms:
            raise ValueError(f"{row['benchmark']}/{row['task']} has two {row['arm']} rows")
        arms[row["arm"]] = row
    tasks = []
    for (benchmark, task), arms in sorted(rows_of.items()):
        if set(arms) != set(Arm):
            raise ValueError(
                f"{benchmark}/{task} needs a row for each arm, not only {sorted(arms)}"
            )
        baseline, candidate = arms[Arm.BASELINE], arms[Arm.CANDIDATE]
        if baseline["project"] != candidate["project"]:
            raise ValueError(f"{benchmark}/{task} names a different project in each arm")
        tasks.append(
            PairedTask(
                benchmark=benchmark,
                task=task,
                project=baseline["project"],
                baseline=tuple(baseline["tries"]),
                candidate=tuple(candidate["tries"]),
            )
        )
    return tasks


def rewards(tries: Sequence[Try]) -> list[int]:
    """Return the reward of every graded try, leaving the lost tries out."""
    return [one_try["reward"] for one_try in tries if "reward" in one_try]


def pass_rate(tries: Sequence[Try]) -> float:
    """Return the share of graded tries that passed. Raises ValueError when none was graded."""
    graded = rewards(tries)
    if not graded:
        raise ValueError("a pass rate needs at least one graded try")
    return math.fsum(graded) / len(graded)


def lost_share(tries: Sequence[Try]) -> float:
    """Return the share of tries that were lost. Raises ValueError for no tries."""
    if not tries:
        raise ValueError("a share of lost tries needs at least one try")
    return sum("lost_class" in one_try for one_try in tries) / len(tries)


def by_project(tasks: Sequence[PairedTask]) -> list[list[PairedTask]]:
    """Group tasks by benchmark and project, in sorted order, each group in the tasks' order."""
    groups: defaultdict[tuple[str, str], list[PairedTask]] = defaultdict(list)
    for task in tasks:
        groups[(task.benchmark, task.project)].append(task)
    return [groups[key] for key in sorted(groups)]
