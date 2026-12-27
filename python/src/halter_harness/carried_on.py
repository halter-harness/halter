"""Count what became of finished tries whose sessions were carried on with one more message.

It holds each arm against the grades that the tries had before, and the arms against each other.
"""

import argparse
import json
import sys
from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.inspected_tries import ChosenTry, NotChosen
from halter_harness.inspections import BROKEN_OFF, NotRead, session_of, trials_of
from halter_harness.inspector_plan import (
    BadInspectorPlan,
    InspectorPlan,
    planned_tries,
    read_inspector_plan,
)
from halter_harness.job_folder import Trial
from halter_harness.reports_to_check import Report, read_reports
from halter_harness.trial_files import unreadable_reason

# The most that is read of what one report's command printed.
_MOST_PRINTED_BYTES = 50_000_000


@dataclass(frozen=True)
class CarriedOn:
    """A try after its session was carried on.

    `still_shown` says of each report, by its number less one, whether its command still prints what
    the report quotes, None when nobody knows. `cost_usd` is that of the new prompt alone."""

    tried: ChosenTry
    passed: bool
    reports: list[Report]
    still_shown: list[bool | None]
    cost_usd: float


def carried_on(tried: ChosenTry, trial: Trial, reports: list[Report]) -> CarriedOn | None:
    """What became of the try, None when its trial lost its grade or the session broke off, since
    the message then did not get its chance."""
    ended = [line for line in session_of(trial) if line["type"] == "prompt_ended"]
    # The first prompt is the try itself.
    if trial.reward is None or len(ended) < 2 or ended[-1]["reason"] in BROKEN_OFF:
        return None
    printed = [_printed_after(trial, number) for number in range(1, len(reports) + 1)]
    return CarriedOn(
        tried=tried,
        passed=trial.reward == 1,
        reports=reports,
        still_shown=[
            None if after is None else report.finding["printed"].strip() in after
            for report, after in zip(reports, printed, strict=True)
        ],
        cost_usd=ended[-1]["prompt_totals"]["cost_usd"] or 0.0,
    )


def _printed_after(trial: Trial, number: int) -> str | None:
    path = trial.agent_dir / "printed-after" / f"{number}.txt"
    if unreadable_reason(path, trial.agent_dir, _MOST_PRINTED_BYTES) is not None:
        return None
    return path.read_text(errors="replace")


def count_arm(after: Sequence[CarriedOn], planned: int) -> dict[str, Any]:
    """The counts of one arm, of `planned` tries. Each pair holds a count and what it is out of.

    `fixed_when_told` is of the failed tries whose failure is among the reports, also in an arm
    that didn't get to see them."""
    failed = [one for one in after if not one.tried.passed]
    good = [one for one in after if one.tried.passed]
    told = [one for one in failed if any(report.is_the_failure for report in one.reports)]
    gone: dict[bool, list[bool]] = {True: [], False: []}
    for one in after:
        for report, shown in zip(one.reports, one.still_shown, strict=True):
            if shown is not None:
                gone[report.is_true].append(not shown)
    return {
        "passed_before": len(good),
        "passed_after": sum(one.passed for one in after),
        "fixed": _of(one.passed for one in failed),
        "fixed_when_told": _of(one.passed for one in told),
        "broken": _of(not one.passed for one in good),
        "true_reports_no_longer_shown": _of(gone[True]),
        "false_reports_no_longer_shown": _of(gone[False]),
        "planned": planned,
        "left_out": planned - len(after),
        "cost_usd": sum(one.cost_usd for one in after),
    }


def _of(held: Any) -> list[int]:
    counted = list(held)
    return [sum(counted), len(counted)]


def results(plan: InspectorPlan, jobs: Sequence[Path]) -> dict[str, Any]:
    """The counts of each arm that carries on, and for each two of them how many tries only one of
    them ends right. Raises NotRead when a job isn't finished or no arm carries on."""
    arms = [arm for arm in plan.arms if arm.carries_on]
    if not arms:
        raise NotRead("no arm of the plan carries a session on")
    names = {arm.name for arm in arms}
    by_arm: defaultdict[str, dict[tuple[str, int], CarriedOn]] = defaultdict(dict)
    for tried, arm, trial in trials_of(jobs, plan.tries):
        if arm in names:
            one = carried_on(tried, trial, read_reports(tried.folder(plan.tries_folder)))
            if one is not None:
                by_arm[arm][tried.task, tried.number] = one
    planned = {arm.name: planned_tries(plan, arm.half)[arm.name] for arm in arms}
    return {
        "arms": {name: count_arm(list(by_arm[name].values()), planned[name]) for name in planned},
        "only_one_right": {
            f"{first} and {second}": _only_one_right(by_arm[first], by_arm[second])
            for place, first in enumerate(planned)
            for second in list(planned)[place + 1 :]
        },
    }


def _only_one_right(
    first: dict[tuple[str, int], CarriedOn], second: dict[tuple[str, int], CarriedOn]
) -> list[int]:
    """How many tries only the first ends right, and how many only the second, of those in both."""
    both = [(first[key].passed, second[key].passed) for key in first.keys() & second.keys()]
    return [both.count((True, False)), both.count((False, True))]


def main(argv: Sequence[str] | None = None) -> int:
    """Count finished jobs from the command line."""
    parser = argparse.ArgumentParser(prog="halter-carried-on", description=__doc__)
    parser.add_argument("experiment", type=Path, help="the experiment's folder")
    parser.add_argument("job", type=Path, nargs="+", help="a finished job's folder")
    given = parser.parse_args(argv)
    try:
        counted = results(read_inspector_plan(given.experiment.resolve()), given.job)
    except (BadInspectorPlan, NotChosen, NotRead) as error:
        print(f"halter-carried-on: {error}", file=sys.stderr)
        return 1
    print(json.dumps(counted, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
