"""The reports of earlier inspectors that lie beside a try, and how one who checks them reads them.

Each comes with what a judge said of it before. The inspector that checks them sees neither that nor
how sure the others were.
"""

import json
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.finding_mark import without_mark
from halter_harness.harbor_agent import INSTALL_DIR
from halter_harness.inspected_tries import REPORTS_FILE
from halter_harness.inspections import NotRead


@dataclass(frozen=True)
class Report:
    """One report on a try, and what the judge said of it. `finding` is as the record has it.
    `ran_before` are the earlier commands of its inspector that made the files its own one uses,
    since those are gone from a new sandbox."""

    finding: dict[str, Any]
    is_true: bool
    is_the_failure: bool
    ran_before: tuple[str, ...] = ()


def read_reports(folder: Path) -> list[Report]:
    """The reports on the try in `folder`, in the order of their numbers, which begin at 1.
    Raises NotRead when there is none or one can't be told."""
    try:
        reports = [Report(**one) for one in json.loads((folder / REPORTS_FILE).read_text())]
        as_told(reports)
    except (OSError, ValueError, TypeError, KeyError) as error:
        raise NotRead(f"{folder} holds no reports to check: {error!r}") from error
    if not reports:
        raise NotRead(f"{folder} holds no reports to check")
    return reports


def ran_before_file(number: int) -> str:
    """Where the sandbox has the commands that ran before the one of report `number`."""
    return f"{INSTALL_DIR}/before-report-{number}.sh"


def as_told(reports: Sequence[Report]) -> str:
    """The reports as the one who checks them reads them."""
    told = []
    for number, report in enumerate(reports, start=1):
        finding = report.finding
        broken = f"Words it says are broken: {finding.get('words')}"
        if finding.get("test_file"):
            broken = f"Test it says fails: {finding['test_file']}"
        told.append(
            f"REPORT {number}\nProblem: {without_mark(finding['problem'])}\n{broken}\n"
            f"Command: {finding['command']}\nPrinted: {finding['printed']}\n"
            + (f"Its files were made by: {ran_before_file(number)}\n" if report.ran_before else "")
        )
    return "\n".join(told)
