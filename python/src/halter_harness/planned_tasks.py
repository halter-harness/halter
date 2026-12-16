"""The tasks an experiment's plan runs, read from its split file."""

from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True)
class PlannedTask:
    """One task of a plan, with the digest and project its split file gives it."""

    benchmark: str
    name: str
    digest: str
    project: str


def planned_tasks(
    split_file: dict[str, Any], split: str, tasks_per_benchmark: int | None
) -> tuple[PlannedTask, ...]:
    """Return the split's tasks in the file's order, limited to the first few of each benchmark.

    A split file lists each benchmark's drawn tasks in draw order, so a pilot that limits the
    count runs a fair sample of the split. The file must already fit its schema.
    """
    taken: dict[str, int] = {}
    tasks = []
    for task in split_file["tasks"]:
        if task["split"] != split:
            continue
        count = taken.get(task["benchmark"], 0)
        if tasks_per_benchmark is not None and count >= tasks_per_benchmark:
            continue
        taken[task["benchmark"]] = count + 1
        tasks.append(PlannedTask(task["benchmark"], task["name"], task["digest"], task["project"]))
    return tuple(tasks)
