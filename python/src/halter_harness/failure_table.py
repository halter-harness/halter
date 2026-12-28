"""Print the failed tries of finished runs as tables, so that someone can see what to read first.

One table has a row per task: how many tries failed, how few tests stood between a try and a pass,
and whether the same tests fail every time. Then each task has its failing tests, and its failed
tries with the session file to open. `halter-failed-tries` has what each failing test said.
"""

import argparse
import sys
from collections import Counter, defaultdict
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.failed_tries import ListFailed, failed_tries

# A try that broke everything fails hundreds of tests, and the most frequent ones say enough.
MOST_TESTS = 10
NOT_KNOWN = "not known"
_BETWEEN_COLUMNS = "   "


@dataclass(frozen=True)
class _FailedTask:
    """The failed tries of one version of a task by one agent of one job, and how many it graded."""

    task: str
    arm: str
    tries: tuple[dict[str, Any], ...]
    graded: int

    def reports(self) -> list[dict[str, Any]]:
        """What the tests said of each try whose report names a failing test.

        A report that names none, as when the work stops every test from starting, tells nothing of
        how close the try came.
        """
        return [one["tests"] for one in self.tries if one["tests"] and one["tests"]["failed"]]

    def fewest_failing(self) -> tuple[int, int] | None:
        """The failing tests and all tests of the try that came closest, or None if unknown."""
        return min(((said["failed"], said["total"]) for said in self.reports()), default=None)

    def failing_tests(self) -> Counter[str]:
        """In how many tries each test failed."""
        return Counter(
            name for said in self.reports() for name in {test["name"] for test in said["failing"]}
        )

    def failing_every_time(self) -> str:
        """How many of the tests that failed at all failed in every try with a report."""
        tries = len(self.reports())
        if tries == 0:
            return NOT_KNOWN
        if tries == 1:
            return "one try"
        in_tries = self.failing_tests()
        tests = f"{list(in_tries.values()).count(tries)} of {len(in_tries)}"
        return tests if tries == len(self.tries) else f"{tests}, in {tries} tries"


def failure_table(job_folders: Sequence[Path]) -> str:
    """Show the failed tries of finished jobs, the tasks that came closest to a pass first.

    Raises ListFailed with every reason when a job can't be read or two have the same name.
    """
    listed = failed_tries(job_folders)
    counts = [
        [job["name"], str(job["graded"]), str(job["failed"]), str(job["lost"])]
        for job in listed["jobs"]
    ]
    groups = [_table(["Job", "Graded", "Failed", "Lost"], counts)]
    tasks = _by_task(listed["failed_tries"])
    if tasks:
        groups.append(f"Failed tasks, the closest to a pass first\n\n{_overview(tasks)}")
        groups += [_details(task) for task in tasks]
    return "\n\n\n".join(groups)


def _by_task(tries: list[dict[str, Any]]) -> list[_FailedTask]:
    grouped: defaultdict[tuple[str, str, str], list[dict[str, Any]]] = defaultdict(list)
    for one in tries:
        grouped[one["task"], f"{one['agent']} in {one['job']}", one["task_digest"]].append(one)
    tasks = [
        _FailedTask(task, arm, tuple(of_task), of_task[0]["solved_by_arm"][arm]["graded"])
        for (task, arm, _), of_task in grouped.items()
    ]
    # A task whose reports can't be read comes last.
    return sorted(tasks, key=lambda task: (task.fewest_failing() or (sys.maxsize, 0), task.task))


def _overview(tasks: list[_FailedTask]) -> str:
    headings = ["Tries failed", "Fewest tests failing", "Failing every time", "Task", "Agent"]
    rows = [
        [
            f"{len(task.tries)} of {task.graded}",
            _of(task.fewest_failing()),
            task.failing_every_time(),
            task.task,
            task.arm,
        ]
        for task in tasks
    ]
    return _table(headings, rows)


def _details(task: _FailedTask) -> str:
    """One task: its failing tests, then its failed tries."""
    parts = [f"{_shown(task.task)} by {_shown(task.arm)}"]
    in_tries = task.failing_tests()
    if in_tries:
        most = sorted(in_tries.items(), key=lambda test: (-test[1], test[0]))[:MOST_TESTS]
        of = len(task.reports())
        table = _table(["Fails in", "Test"], [[f"{count} of {of}", name] for name, count in most])
        left_out = len(in_tries) - len(most)
        parts.append(f"{table}\n{left_out} more" if left_out else table)
    rows = [
        [
            one["trial"],
            _of((one["tests"]["failed"], one["tests"]["total"]) if one["tests"] else None),
            _ended(one),
            one["session_file"] or "none",
        ]
        for one in task.tries
    ]
    parts.append(_table(["Try", "Tests failing", "How it ended", "Session file"], rows))
    unread = [
        f"{_shown(one['trial'])}: {_shown(why)}" for one in task.tries for why in one["unread"]
    ]
    if unread:
        parts.append("\n".join(["Not read", *unread]))
    return "\n\n".join(parts)


def _ended(one: dict[str, Any]) -> str:
    """How the session ended by its own record, and the error that ended the try, if any."""
    return ", ".join(filter(None, [one["end_reason"], one["exception"]])) or NOT_KNOWN


def _of(counts: tuple[int, int] | None) -> str:
    return NOT_KNOWN if counts is None else f"{counts[0]} of {counts[1]}"


def _table(headings: list[str], rows: list[list[str]]) -> str:
    """Rows under their headings, each column as wide as its widest cell."""
    lines = [headings, *([_shown(cell) for cell in row] for row in rows)]
    widths = [max(map(len, column)) for column in zip(*lines, strict=True)]
    return "\n".join(
        _BETWEEN_COLUMNS.join(
            cell.ljust(width) for cell, width in zip(line, widths, strict=True)
        ).rstrip()
        for line in lines
    )


def _shown(text: str) -> str:
    """Text for a terminal: the agent's commands can write a report that holds control codes."""
    return "".join(character if character.isprintable() else " " for character in text)


def main(argv: Sequence[str] | None = None) -> int:
    """Print the tables. Exit 0 when printed, 1 when a job can't be read."""
    parser = argparse.ArgumentParser(
        prog="halter-failure-table",
        description="Show which tests failed in finished runs, how close each try came and "
        "which session file to open.",
    )
    parser.add_argument("jobs", type=Path, nargs="+", help="a finished Harbor job folder")
    arguments = parser.parse_args(argv)
    try:
        shown = failure_table(arguments.jobs)
    except ListFailed as error:
        print(f"halter-failure-table: {error}", file=sys.stderr)
        return 1
    print(shown)
    return 0


if __name__ == "__main__":
    sys.exit(main())
