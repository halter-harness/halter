"""Every number of a result that its task rows decide: the paired differences, the decision, the
task lists and each arm's card.

The numbers depend on nothing but the rows and the settings, so the same rows always give the
same numbers, and a result can be worked out again from its own rows.
"""

import math
from collections import defaultdict
from collections.abc import Collection, Sequence
from dataclasses import dataclass
from typing import Any

from halter_harness.cost_per_solve import cost_per_solve_difference
from halter_harness.decision import Claim, Decision, Evidence, LostTries, Split, decide
from halter_harness.interval import Interval
from halter_harness.paired_tasks import (
    Arm,
    PairedTask,
    by_project,
    lost_share,
    paired_tasks,
    pass_rate,
    rewards,
)
from halter_harness.project_bootstrap import bootstrap_mean_interval
from halter_harness.relabelling import relabelled_keeps
from halter_harness.result_card import arm_card, halter_card, judge_card
from halter_harness.student_t import t_interval

LEVEL_PERCENT = 90


@dataclass(frozen=True)
class Relabelling:
    """The seed and number of deals of the relabelling check, for a run of one build twice."""

    seed: int
    deals: int


@dataclass(frozen=True)
class Settings:
    """What a result's numbers depend on besides its task rows."""

    claim: Claim
    split: Split
    bootstrap_seed: int
    bootstrap_draws: int
    halter_arms: Collection[Arm]
    relabelling: Relabelling | None


def result_numbers(task_rows: Sequence[dict[str, Any]], settings: Settings) -> dict[str, Any]:
    """Return the fields of `result.json` that follow from the task rows, by their names there.

    Each arm's entry holds its card numbers, without the manifest and the recorded cost, which
    come from the session records. Raises ValueError when the rows are malformed or fewer than
    two tasks have a graded try in both arms.
    """
    tasks = paired_tasks(task_rows)
    scored = [task for task in tasks if task.is_scored()]
    if len(scored) < 2:
        raise ValueError(f"a result needs two tasks graded in both arms, not {len(scored)}")
    score_t, score_bootstrap = difference_intervals(
        scored, settings.bootstrap_draws, settings.bootstrap_seed
    )
    lost = _lost_tries(tasks)
    cost = cost_per_solve_difference(
        scored, settings.bootstrap_draws, settings.bootstrap_seed, LEVEL_PERCENT
    )
    decision = decide(
        settings.claim,
        settings.split,
        Evidence(
            lost_tries=lost,
            score_paired_t=score_t,
            score_bootstrap=score_bootstrap,
            cost_per_solve_difference=cost,
        ),
    )
    numbers: dict[str, Any] = {
        "arms": {arm.value: _card(tasks, arm, settings) for arm in Arm},
        "paired_difference": {
            "confidence": LEVEL_PERCENT / 100,
            "tasks": len(scored),
            "estimate": score_t.estimate,
            "paired_t": edges(score_t),
            "bootstrap": edges(score_bootstrap),
            "per_benchmark": per_benchmark_differences(scored),
        },
        "cost_per_solve_difference": {
            "estimate": _number_or_none(cost.estimate),
            "lower": _number_or_none(cost.low),
            "upper": _number_or_none(cost.high),
        },
        "lost_tries_difference": {
            "baseline_percent": 100 * lost.baseline_lost / lost.baseline_planned,
            "candidate_percent": 100 * lost.candidate_lost / lost.candidate_planned,
            "estimate": lost.paired_t.estimate,
            "paired_t": edges(lost.paired_t),
        },
        "decision": _decision_fields(decision),
        "tasks_left_out": [
            {"benchmark": task.benchmark, "task": task.task, "reason": _left_out_reason(task)}
            for task in tasks
            if not task.is_scored()
        ],
        "tasks_turned": [_name(task) for task in scored if _turned(task)],
        "tasks_nobody_solved": [_name(task) for task in scored if _nobody_solved(task)],
    }
    if settings.relabelling is not None:
        numbers["relabelling"] = _relabelling(scored, settings.relabelling)
    return numbers


def difference_intervals(
    scored: Sequence[PairedTask], draws: int, seed: int
) -> tuple[Interval, Interval]:
    """Return the paired t and project bootstrap intervals of the score difference, in points."""
    projects = [[_difference_points(task) for task in group] for group in by_project(scored)]
    differences = [value for group in projects for value in group]
    return (
        t_interval(differences, LEVEL_PERCENT),
        bootstrap_mean_interval(projects, draws, seed, LEVEL_PERCENT),
    )


def _difference_points(task: PairedTask) -> float:
    """Return the candidate's pass rate minus the baseline's on one task, in percentage points."""
    return 100 * (pass_rate(task.candidate) - pass_rate(task.baseline))


def _lost_tries(tasks: Sequence[PairedTask]) -> LostTries:
    """Count each arm's lost and planned tries over every task, and pair the shares by task."""

    def lost(arm: Arm) -> int:
        return sum("lost_class" in one_try for task in tasks for one_try in task.tries(arm))

    def planned(arm: Arm) -> int:
        return sum(len(task.tries(arm)) for task in tasks)

    differences = [100 * (lost_share(task.candidate) - lost_share(task.baseline)) for task in tasks]
    return LostTries(
        baseline_lost=lost(Arm.BASELINE),
        baseline_planned=planned(Arm.BASELINE),
        candidate_lost=lost(Arm.CANDIDATE),
        candidate_planned=planned(Arm.CANDIDATE),
        paired_t=t_interval(differences, LEVEL_PERCENT),
    )


def per_benchmark_differences(scored: Sequence[PairedTask]) -> list[dict[str, Any]]:
    """Return the paired difference for each benchmark with at least two scored tasks."""
    differences: defaultdict[str, list[float]] = defaultdict(list)
    for task in scored:
        differences[task.benchmark].append(_difference_points(task))
    entries = []
    for benchmark, values in sorted(differences.items()):
        # An interval needs two tasks; a benchmark with one is read from the task rows alone.
        if len(values) < 2:
            continue
        interval = t_interval(values, LEVEL_PERCENT)
        entries.append(
            {
                "benchmark": benchmark,
                "tasks": len(values),
                "estimate": interval.estimate,
                "paired_t": edges(interval),
            }
        )
    return entries


def _card(tasks: Sequence[PairedTask], arm: Arm, settings: Settings) -> dict[str, Any]:
    """Return an arm's card, with the Halter-only numbers when the arm is a Halter build, and
    the judge's counts when its tries hold verdicts."""
    card = arm_card(tasks, arm) | judge_card(tasks, arm)
    if arm in settings.halter_arms:
        card |= halter_card(tasks, arm)
    return card


def _relabelling(scored: Sequence[PairedTask], relabelling: Relabelling) -> dict[str, Any]:
    """Deal the graded tries of each task between the arms and report the share kept."""
    pairs = [(rewards(task.baseline), rewards(task.candidate)) for task in scored]
    kept = relabelled_keeps(pairs, relabelling.deals, relabelling.seed, LEVEL_PERCENT)
    return {
        "seed": relabelling.seed,
        "deals": relabelling.deals,
        "kept_percent": 100 * kept / relabelling.deals,
    }


def _decision_fields(decision: Decision) -> dict[str, Any]:
    """Return the decision in the shape of `result.json`, with no confirm field on held-out."""
    fields: dict[str, Any] = {
        "outcome": decision.outcome.value,
        "decided_by": decision.decided_by.value,
    }
    if decision.worth_a_confirm is not None:
        fields["worth_a_confirm"] = decision.worth_a_confirm
    return fields


def _left_out_reason(task: PairedTask) -> str:
    """Say which arm has no graded try on a task that is left out."""
    missing = [arm.value for arm in Arm if not rewards(task.tries(arm))]
    return f"no graded try in the {' or the '.join(missing)}"


def _turned(task: PairedTask) -> bool:
    """Say whether the baseline solved every graded try and the candidate none."""
    return all(rewards(task.baseline)) and not any(rewards(task.candidate))


def _nobody_solved(task: PairedTask) -> bool:
    """Say whether every graded try of both arms failed."""
    return not any(rewards(task.baseline)) and not any(rewards(task.candidate))


def _name(task: PairedTask) -> dict[str, str]:
    """Return a task's name in the shape of `result.json`."""
    return {"benchmark": task.benchmark, "task": task.task}


def edges(interval: Interval) -> dict[str, float]:
    """Return an interval's edges in the shape of `result.json`."""
    return {"lower": interval.low, "upper": interval.high}


def _number_or_none(value: float) -> float | None:
    """Return the value, or None for an infinity, which JSON cannot hold."""
    return None if math.isinf(value) else value
