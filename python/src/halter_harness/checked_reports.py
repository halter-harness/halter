"""Count what an inspector kept of the reports it was given to check.

It reports each one that stands again, with its number in front, so what it doesn't name is dropped.
"""

import argparse
import json
import re
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from halter_harness.finding_mark import is_sure, without_mark
from halter_harness.inspected_tries import NotChosen
from halter_harness.inspections import Inspection, NotRead, read_inspections
from halter_harness.inspector_plan import (
    BadInspectorPlan,
    InspectorPlan,
    planned_tries,
    read_inspector_plan,
)
from halter_harness.reports_to_check import Report, read_reports

# What may stand before the first colon or full stop of a problem that names its reports.
_NAMES_REPORTS = re.compile(r"(?:reports?|and|to|through|\d+|[\s,&/+#()*\-–—])+", re.IGNORECASE)
_FIRST = re.compile(r"\W*reports?\s*#?\s*(\d+)\b", re.IGNORECASE)
_RANGE = re.compile(r"(\d+)(?:\s*(?:-|–|—|to|through)\s*(\d+))?", re.IGNORECASE)
# How much of a problem whose numbers are not clear is shown to the person who reads the counts.
_SHOWN = 100


def numbers_in(problem: str) -> set[int]:
    """The numbers of the reports that `problem` begins with, none when it begins otherwise. A mark
    of how sure the inspector is may stand before them. Where it isn't clear which numbers are those
    of reports, it is the first one alone."""
    if not is_clear(problem):
        first = _FIRST.match(without_mark(problem))
        return {int(first[1])} if first else set()
    numbers: set[int] = set()
    for start, end in _RANGE.findall(_head(problem)):
        numbers.update(range(int(start), int(end or start) + 1))
    return numbers


def is_clear(problem: str) -> bool:
    """Whether all that `problem` says before its first colon or full stop is numbers of reports."""
    head = _head(problem)
    return _FIRST.match(head) is not None and _NAMES_REPORTS.fullmatch(head) is not None


def _head(problem: str) -> str:
    return re.split(r"[:.\n]", without_mark(problem), maxsplit=1)[0]


def count_checked(
    inspections: Sequence[Inspection], reports: dict[tuple[str, int], list[Report]], planned: int
) -> dict[str, Any]:
    """What was kept of the `reports` on each try, by task and number, of `planned` checks.

    Each pair holds the count after the check and the one before it. A good try is blamed by a
    report that isn't true and that its first inspector was sure of. Blame by doubts too is counted
    on its own. A report that the check upheld without showing it, so that Halter noted nothing, is
    not kept and is counted under `upheld_but_not_shown`. A check is left out when it is missing,
    when the try lost its grade, and when it was broken off or came to a limit, since nobody knows
    what it would have said of the rest.
    """
    counted = [
        one
        for one in inspections
        if one.is_rebuilt and one.findings is not None and one.is_finished
    ]
    of_kind = {kind: [0, 0] for kind in ("true_sure", "true_unsure", "false_sure", "false_unsure")}
    blamed, by_any, with_a_true_one, found = [0, 0], [0, 0], [0, 0], [0, 0]
    not_shown = dict.fromkeys(of_kind, 0)
    to_read: list[str] = []
    unnumbered = 0
    for one in counted:
        on_it = reports[one.tried.task, one.tried.number]
        problems = [finding["problem"] for finding in one.findings or []]
        named = [numbers_in(problem) for problem in problems]
        known = set(range(1, len(on_it) + 1))
        kept = known & _numbers_of(one.findings or [])
        unnumbered += sum(not numbers & known for numbers in named)
        to_read += [problem[:_SHOWN] for problem in problems if not is_clear(problem)]
        for number in _numbers_of(one.refused or []) & known - kept:
            not_shown[_kind(on_it[number - 1])] += 1
        after = [report for number, report in enumerate(on_it, start=1) if number in kept]
        for place, told in enumerate((after, on_it)):
            for report in told:
                of_kind[_kind(report)][place] += 1
            if one.tried.passed:
                blamed[place] += any(_kind(report) == "false_sure" for report in told)
                by_any[place] += any(not report.is_true for report in told)
                with_a_true_one[place] += any(report.is_true for report in told)
            else:
                found[place] += any(report.is_the_failure for report in told)
    return {
        "reports_kept": of_kind,
        "good_tries_blamed": blamed,
        "good_tries_blamed_doubts_included": by_any,
        "good_tries_with_a_true_report": with_a_true_one,
        "failed_tries_found": found,
        "failed_tries": sum(not one.tried.passed for one in counted),
        "good_tries": sum(one.tried.passed for one in counted),
        "upheld_but_not_shown": not_shown,
        "faults_of_its_own": unnumbered,
        "numbers_not_clear": to_read,
        "planned": planned,
        "left_out": planned - len(counted),
        "cost_usd": sum(one.cost_usd or 0.0 for one in inspections),
    }


def _numbers_of(findings: Sequence[dict[str, Any]]) -> set[int]:
    return set[int]().union(*(numbers_in(finding["problem"]) for finding in findings))


def _kind(report: Report) -> str:
    sure = "sure" if is_sure(report.finding["problem"]) else "unsure"
    return f"true_{sure}" if report.is_true else f"false_{sure}"


def checked(plan: InspectorPlan, jobs: Sequence[Path]) -> dict[str, Any]:
    """The counts of each arm in the finished `jobs` that checks reports. Raises NotRead when a job
    isn't finished, a try that it checked has no reports, or no arm checks any."""
    checks = [arm for arm in plan.arms if arm.checks_reports]
    if not checks:
        raise NotRead("no arm of the plan checks reports")
    names = {arm.name for arm in checks}
    inspections = [one for one in read_inspections(jobs, plan.tries) if one.arm in names]
    reports = {
        (one.tried.task, one.tried.number): read_reports(one.tried.folder(plan.tries_folder))
        for one in inspections
    }
    return {
        arm.name: count_checked(
            [one for one in inspections if one.arm == arm.name],
            reports,
            planned_tries(plan, arm.half)[arm.name],
        )
        for arm in checks
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Count the checks of finished jobs from the command line."""
    parser = argparse.ArgumentParser(prog="halter-checked-reports", description=__doc__)
    parser.add_argument("experiment", type=Path, help="the experiment's folder")
    parser.add_argument("job", type=Path, nargs="+", help="a finished job's folder")
    given = parser.parse_args(argv)
    try:
        counted = checked(read_inspector_plan(given.experiment.resolve()), given.job)
    except (BadInspectorPlan, NotChosen, NotRead) as error:
        print(f"halter-checked-reports: {error}", file=sys.stderr)
        return 1
    print(json.dumps(counted, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
