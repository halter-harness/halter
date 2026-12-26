"""Judge and count the inspections of one half of the tasks, and choose the inspector's words.

After the first half the instructions of the arm with the best balance are written where the arms
of the second half read them. When the arms can't be compared nothing is chosen, and the second half
runs on the first arm's. The answers and the counts also go into a job's folder, in the file
that is uploaded with it, since the server they are made on is deleted.
"""

import argparse
import hashlib
import json
import os
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from halter_harness.finding_judge import Judge, JudgeStopped, claude, judge_all
from halter_harness.inspected_tries import CHOOSE, READ, NotChosen
from halter_harness.inspections import Inspection, NotRead, read_inspections
from halter_harness.inspector_counts import NotComparable, balances, count_arms
from halter_harness.inspector_plan import (
    ARMS_FILE,
    CHOSEN_FILE,
    BadInspectorPlan,
    InspectorPlan,
    planned_tries,
    read_inspector_plan,
)
from halter_harness.result_settings import bootstrap_seed

# The file in a job's folder that Harbor Hub takes besides Harbor's own.
_UPLOADED = "analysis.md"


def results(experiment: Path, half: str, judge: Judge | None = None) -> dict[str, Any]:
    """Judge what is left to judge of `half`, count it, and choose the instructions after the
    first half. Raises NotRead when the half has no job that ran or the plan names no judge, and
    JudgeStopped without a key."""
    plan = read_inspector_plan(experiment)
    jobs = sorted((experiment.parent.parent / "jobs").glob(f"{experiment.name}-{half}-*"))
    if not jobs:
        raise NotRead(f"{experiment.name} has no job of the half {half}")
    if plan.judge is None:
        raise NotRead(f"{experiment.name} names no judge for its findings")
    inspections = read_inspections(jobs, plan.tries)
    plan.kept_folder.mkdir(exist_ok=True)
    answers = plan.kept_folder / f"answers-{half}.jsonl"
    judge = judge or claude(
        plan.judge.model, plan.judge.input_usd_per_million, plan.judge.output_usd_per_million
    )
    judging = judge_all(inspections, plan.tries_folder, judge, answers, plan.judge.cost_cap_usd)
    seed = bootstrap_seed(hashlib.sha256((experiment / ARMS_FILE).read_bytes()).hexdigest())
    arms = count_arms(inspections, judging.answers, planned_tries(plan, half), seed)
    counted = {
        "half": half,
        "arms": [arm.as_json() for arm in arms],
        "judge_cost_usd": judging.cost_usd,
        "judge_stopped": judging.stopped,
        "not_judged": judging.not_judged,
    }
    if half == CHOOSE:
        unread = [arm.arm for arm in arms if not arm.is_read]
        # The words that the second half began with must not change once the judge can go on.
        if judging.stopped is not None:
            counted["not_chosen"] = f"the judge stopped: {judging.stopped}"
        elif unread:
            counted["not_chosen"] = f"too few tries were counted for {', '.join(unread)}"
        else:
            try:
                counted["chosen"] = _choose(plan, inspections, judging.answers)
            except NotComparable as error:
                counted["not_chosen"] = str(error)
    _keep(jobs[0], counted, answers)
    return counted


def _choose(
    plan: InspectorPlan, inspections: Sequence[Inspection], answers: Sequence[dict[str, Any]]
) -> str:
    """Write the instructions of the arm with the best balance, and return its name. Of two with
    the same balance it is the one that the plan names first."""
    arms = {arm.name: arm.instructions for arm in plan.of_half(CHOOSE)}
    of_arm = balances(inspections, answers, list(arms))
    best = max(arms, key=lambda name: of_arm[name])
    instructions = arms[best]
    if instructions is None:
        raise BadInspectorPlan(f"{best} has no instructions of its own")
    chosen = plan.kept_folder / CHOSEN_FILE
    # A trial that starts meanwhile gets the old file or the new one, never a part of one.
    partial = chosen.with_suffix(".partial")
    partial.write_text(instructions.read_text())
    os.replace(partial, chosen)
    return best


def _keep(job: Path, counted: dict[str, Any], answers: Path) -> None:
    said = answers.read_text() if answers.exists() else ""
    (job / _UPLOADED).write_text(
        f"# What the inspectors found\n\n```json\n{json.dumps(counted, indent=2)}\n```\n\n"
        f"The judge's answers, one to a line:\n\n```json\n{said}```\n"
    )


def main(argv: Sequence[str] | None = None) -> int:
    """Judge and count one half from the command line. Exit 1 when it can't be done whole: when a
    try is left without an answer, or nothing is chosen."""
    parser = argparse.ArgumentParser(prog="halter-inspector-results", description=__doc__)
    parser.add_argument("experiment", type=Path, help="the experiment's folder")
    parser.add_argument("--half", choices=(CHOOSE, READ), required=True)
    given = parser.parse_args(argv)
    try:
        counted = results(given.experiment.resolve(), given.half)
    except (BadInspectorPlan, NotChosen, NotRead, JudgeStopped, OSError) as error:
        print(f"halter-inspector-results: {error}", file=sys.stderr)
        return 1
    print(json.dumps(counted, indent=2))
    is_whole = not counted["not_judged"] and "not_chosen" not in counted
    return 0 if is_whole and counted["judge_stopped"] is None else 1


if __name__ == "__main__":
    sys.exit(main())
