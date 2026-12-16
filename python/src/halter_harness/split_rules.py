"""The rules of a split file that its schema cannot state, and the tasks a result may hold."""

from collections import defaultdict
from typing import Any


def split_file_problems(split: dict[str, Any], label: str) -> list[str]:
    """List each task listed twice, outside the file's datasets, or away from its project's split.

    The split must already fit its schema.
    """
    benchmarks = {dataset["benchmark"] for dataset in split["datasets"]}
    seen: set[tuple[str, str]] = set()
    splits_of_project: defaultdict[tuple[str, str], set[str]] = defaultdict(set)
    problems = []
    for task in split["tasks"]:
        name = (task["benchmark"], task["name"])
        if name in seen:
            problems.append(f"{label}: lists {'/'.join(name)} more than once")
        seen.add(name)
        if task["benchmark"] not in benchmarks:
            problems.append(f"{label}: {'/'.join(name)} belongs to none of the file's datasets")
        if task["split"] != "removed":
            splits_of_project[(task["benchmark"], task["project"])].add(task["split"])
    # A lesson learned on one task of a project would reach a held-out task of the same project.
    for project, splits in sorted(splits_of_project.items()):
        if len(splits) > 1:
            problems.append(f"{label}: project {'/'.join(project)} has tasks in both splits")
    return problems


def rows_outside_split(
    task_rows: list[dict[str, Any]], split: dict[str, Any], split_name: str, label: str
) -> list[str]:
    """List every task row whose task is not in the named split, or names another project.

    Both the rows and the split file must already fit their schemas.
    """
    project_of = {
        (task["benchmark"], task["name"]): task["project"]
        for task in split["tasks"]
        if task["split"] == split_name
    }
    problems = []
    for index, row in enumerate(task_rows):
        name = (row["benchmark"], row["task"])
        if name not in project_of:
            problems.append(f"{label}: task_rows/{index}: {'/'.join(name)} is not in {split_name}")
        elif row["project"] != project_of[name]:
            problems.append(f"{label}: task_rows/{index}: project differs from the split file's")
    return problems
