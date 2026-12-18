"""The numbers of the result card for one arm, worked out from its tries alone.

Scores are over the tasks that have a graded try in both arms, so the two arms' scores are read
on the same tasks. Counts, cost and time are over every try the arm made.
"""

import math
import statistics
from collections import Counter, defaultdict
from collections.abc import Callable, Iterable, Sequence
from typing import Any

from halter_harness.cost_per_solve import cost_per_solve
from halter_harness.judge_verdicts import NOT_CHOSEN
from halter_harness.judged_passes import NOT_JUDGED, UNEARNED
from halter_harness.paired_tasks import Arm, PairedTask, pass_rate, rewards
from halter_harness.student_t import t_interval

# Harbor's class for a trial stopped at the task's own time limit. Its work is graded as it stands.
TASK_TIME_LIMIT_CLASS = "AgentTimeoutError"
# Halter's end reason when the model said it was done.
COMPLETED = "completed"
SCORE_LEVEL_PERCENT = 95


def arm_card(tasks: Sequence[PairedTask], arm: Arm) -> dict[str, Any]:
    """Return the card numbers that every arm has, in the shape of `result.json`.

    Raises ValueError when fewer than two tasks have a graded try in both arms.
    """
    tries = [one_try for task in tasks for one_try in task.tries(arm)]
    scored = [task for task in tasks if task.is_scored()]
    percents = [100 * pass_rate(task.tries(arm)) for task in scored]
    score = t_interval(percents, SCORE_LEVEL_PERCENT)
    per_benchmark = _per_benchmark_percent(scored, arm)
    total_cost = math.fsum(one_try.get("cost_usd", 0.0) for one_try in tries)
    per_solve = cost_per_solve(tries)
    return {
        "planned_tries": len(tries),
        "graded_tries": sum("reward" in one_try for one_try in tries),
        "lost_tries": dict(
            sorted(Counter(t["lost_class"] for t in tries if "lost_class" in t).items())
        ),
        "score": {"percent": score.estimate, "lower": score.low, "upper": score.high},
        "per_benchmark": [
            {"benchmark": benchmark, "percent": percent} for benchmark, percent in per_benchmark
        ],
        "board_average_percent": math.fsum(p for _, p in per_benchmark) / len(per_benchmark),
        "solved_every_try_percent": _share_percent(scored, arm, all),
        "solved_once_percent": _share_percent(scored, arm, any),
        "cost": {
            "total_usd": total_cost,
            "per_trial_usd": total_cost / len(tries),
            "per_solve_usd": None if math.isinf(per_solve) else per_solve,
            "trials_without_tokens": sum("tokens" not in one_try for one_try in tries),
        },
        "tokens": {
            kind: sum(one_try["tokens"][kind] for one_try in tries if "tokens" in one_try)
            for kind in ("uncached_input", "cached_input", "output")
        },
        "ended_at_task_time_limit": sum(
            one_try.get("error_class") == TASK_TIME_LIMIT_CLASS for one_try in tries
        ),
        "source_fetches": sum(one_try["fetched_task_source"] for one_try in tries),
        "patches_not_applied": sum(one_try.get("patch_applied") is False for one_try in tries),
        "median_minutes": statistics.median(one_try["minutes"] for one_try in tries),
    }


def halter_card(tasks: Sequence[PairedTask], arm: Arm) -> dict[str, Any]:
    """Return the card numbers that only a Halter arm has, read from its records' end reasons.

    The false-"done" rate is the share of graded tries that Halter ended as completed and the
    grader failed, or None when no graded try ended as completed. The tries a guard wrote a
    message in are counted when the rows hold that count, which rows written before guards
    existed do not.
    """
    tries = [one_try for task in tasks for one_try in task.tries(arm)]
    completed = [t["reward"] for t in tries if t.get("end_reason") == COMPLETED and "reward" in t]
    card: dict[str, Any] = {
        "false_done_percent": 100 * completed.count(0) / len(completed) if completed else None,
        "end_reasons": dict(
            sorted(Counter(t["end_reason"] for t in tries if "end_reason" in t).items())
        ),
    }
    if any("guard_messages" in one_try for one_try in tries):
        card["tries_with_a_guard_message"] = sum(t.get("guard_messages", 0) > 0 for t in tries)
    return card


def _per_benchmark_percent(scored: Sequence[PairedTask], arm: Arm) -> list[tuple[str, float]]:
    """Return each benchmark's mean pass rate in percent, sorted by benchmark."""
    percents: defaultdict[str, list[float]] = defaultdict(list)
    for task in scored:
        percents[task.benchmark].append(100 * pass_rate(task.tries(arm)))
    return [(name, math.fsum(values) / len(values)) for name, values in sorted(percents.items())]


def _share_percent(
    scored: Sequence[PairedTask], arm: Arm, solved: Callable[[Iterable[int]], bool]
) -> float:
    """Return the percent of scored tasks whose graded rewards pass the test `solved`."""
    return 100 * sum(solved(rewards(task.tries(arm))) for task in scored) / len(scored)


def judge_card(tasks: Sequence[PairedTask], arm: Arm) -> dict[str, Any]:
    """Return the judge's counts for an arm: the passes it found unearned, which count as failed
    tries, the passing tries it gave no answer on and those its draw left out. Empty when no try
    holds a verdict."""
    tries = [one_try for task in tasks for one_try in task.tries(arm)]
    verdicts = Counter(one_try["judge_verdict"] for one_try in tries if "judge_verdict" in one_try)
    if not verdicts:
        return {}
    return {
        "unearned_passes": verdicts[UNEARNED],
        "passes_not_judged": verdicts[NOT_JUDGED],
        "passes_not_chosen": verdicts[NOT_CHOSEN],
    }
