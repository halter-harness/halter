"""Read the committed map of task families: groups of tasks that share their material.

A benchmark like Terminal-Bench has no projects, but some of its tasks are built on the same
files or the same program. The split keeps each family on one side, the way it keeps a project.
"""

import tomllib
from dataclasses import dataclass
from pathlib import Path

FAMILY_KEYS = {"benchmark", "name", "reason", "tasks"}


@dataclass(frozen=True)
class FamiliesRefused:
    """A family map that can't be used, with every reason found."""

    reasons: tuple[str, ...]


def read_families(path: Path) -> dict[tuple[str, str], str] | FamiliesRefused:
    """Map each (benchmark, task name) the file lists to the name of its family.

    The file holds `[[family]]` tables, each with a benchmark, a name, the reason the tasks
    belong together and at least two tasks. A task listed in two families, a family named twice
    in one benchmark, a table with a missing, wrong or unknown field, and any other key are
    refused.
    """
    try:
        document = tomllib.loads(path.read_text())
    except (OSError, tomllib.TOMLDecodeError) as error:
        return FamiliesRefused((f"{path}: can't be read: {error}",))
    # A misspelt table name would drop every family without a word, so nothing else may appear.
    unknown = sorted(set(document) - {"family"})
    if unknown:
        return FamiliesRefused((f"{path}: only [[family]] tables belong here, not {unknown}",))
    families = document.get("family", [])
    if not isinstance(families, list):
        return FamiliesRefused((f"{path}: `family` must be a list of [[family]] tables",))

    reasons: list[str] = []
    family_of: dict[tuple[str, str], str] = {}
    names_seen: set[tuple[str, str]] = set()
    for position, family in enumerate(families, start=1):
        problem = _family_problem(family)
        if problem is not None:
            reasons.append(f"{path}: family {position}: {problem}")
            continue
        benchmark, name = family["benchmark"], family["name"]
        if (benchmark, name) in names_seen:
            reasons.append(f"{path}: family {name!r} of {benchmark} is named twice")
        names_seen.add((benchmark, name))
        for task in family["tasks"]:
            earlier = family_of.setdefault((benchmark, task), name)
            if earlier != name:
                reasons.append(f"{path}: {task} is in both {earlier!r} and {name!r}")
    if reasons:
        return FamiliesRefused(tuple(reasons))
    return family_of


def _family_problem(family: object) -> str | None:
    """Say what is wrong with one [[family]] table, or None when it is whole."""
    if not isinstance(family, dict):
        return "is not a table"
    unknown = sorted(set(family) - FAMILY_KEYS)
    if unknown:
        return f"has keys a family doesn't have: {unknown}"
    for key in ("benchmark", "name", "reason"):
        value = family.get(key)
        if not isinstance(value, str) or not value:
            return f"needs a non-empty text `{key}`"
    tasks = family.get("tasks")
    if not isinstance(tasks, list) or not all(isinstance(task, str) for task in tasks):
        return "needs `tasks`, a list of task names"
    if len(set(tasks)) < 2:
        return "needs at least two different tasks"
    return None
