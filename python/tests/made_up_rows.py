"""Made-up task rows in the shape of result.json, for the tests of the decision and the card."""

from typing import Any


def graded(
    reward: int, cost_usd: float = 0.1, minutes: float = 10.0, **extra: Any
) -> dict[str, Any]:
    """Return a graded try with made-up hashes, tokens and times."""
    return {
        "trial_name": "trial",
        "result_sha256": "0" * 64,
        "reward": reward,
        "tokens": {"uncached_input": 100, "cached_input": 300, "output": 20},
        "cost_usd": cost_usd,
        "minutes": minutes,
        "fetched_task_source": False,
        **extra,
    }


def lost(lost_class: str = "ApiOverloadedError", **extra: Any) -> dict[str, Any]:
    """Return a lost try with no tokens."""
    return {
        "trial_name": "trial",
        "result_sha256": "0" * 64,
        "lost_class": lost_class,
        "minutes": 1.0,
        "fetched_task_source": False,
        **extra,
    }


def task_rows(
    task: str,
    baseline: list[dict[str, Any]],
    candidate: list[dict[str, Any]],
    project: str | None = None,
    benchmark: str = "bench-a",
) -> list[dict[str, Any]]:
    """Return the two rows of one task."""
    return [
        {
            "benchmark": benchmark,
            "task": task,
            "project": project or task,
            "arm": arm,
            "tries": tries,
        }
        for arm, tries in (("baseline", baseline), ("candidate", candidate))
    ]


def rewards_rows(
    rewards: list[tuple[list[int], list[int]]], benchmark: str = "bench-a"
) -> list[dict[str, Any]]:
    """Return rows for tasks named t00, t01, ... whose tries are all graded with these rewards."""
    rows = []
    for number, (baseline, candidate) in enumerate(rewards):
        rows += task_rows(
            f"t{number:02d}",
            [graded(r) for r in baseline],
            [graded(r) for r in candidate],
            benchmark=benchmark,
        )
    return rows
