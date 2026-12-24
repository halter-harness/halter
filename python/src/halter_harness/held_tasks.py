"""Finds the tasks a job names in a folder of tasks, each with the content the job expects."""

import tomllib
from collections.abc import Mapping
from pathlib import Path

from harbor.models.task.task import Task
from harbor.publisher.packager import Packager
from pydantic import ValidationError

TASK_FILE = "task.toml"


def held_tasks(folder: Path, wanted: Mapping[str, str]) -> tuple[dict[str, Task], list[str]]:
    """Return the tasks in `folder` by name, and why any of them can't be used.

    `wanted` gives each task's digest, so a job never runs or grades a task that changed since.
    """
    tasks: dict[str, Task] = {}
    seen: set[str] = set()
    problems = []
    for task_file in sorted(folder.glob(f"*/{TASK_FILE}")):
        # Only the wanted tasks are loaded, so a broken task nobody asks for can't refuse the
        # job. A task.toml that can't be read names no task, and a wanted task left unfound that
        # way is reported as missing.
        try:
            name = tomllib.loads(task_file.read_text()).get("task", {}).get("name")
        except (OSError, tomllib.TOMLDecodeError):
            continue
        if name not in wanted:
            continue
        seen.add(name)
        try:
            task = Task(task_file.parent, disable_verification=True)
        except (OSError, ValueError, ValidationError) as error:
            problems.append(f"{task_file.parent}: Harbor can't load {name}: {error}")
            continue
        content_hash, _ = Packager.compute_content_hash(task_file.parent)
        if f"sha256:{content_hash}" != wanted[name]:
            problems.append(f"{task_file.parent}: {name} differs from the version the job names")
        else:
            tasks[name] = task
    problems += [f"{folder}: holds no folder for {name}" for name in wanted if name not in seen]
    return tasks, problems
