"""The counts of a part: how often each list got the right pick, and the gaps between two lists."""

import random
from collections import Counter, defaultdict
from collections.abc import Iterable, Mapping
from statistics import mean
from typing import Any

DRAWS = 10_000
SEED = 20270102

type Json = dict[str, Any]

# A session with one of these says nothing about the list.
NOT_COUNTED = ("lost", "refused")


def rates(lines: Iterable[Json]) -> dict[str, float]:
    """For each request, the share of its counted tries that were right."""
    tries: dict[str, list[bool]] = defaultdict(list)
    for line in lines:
        if line["outcome"] not in NOT_COUNTED:
            tries[line["request"]].append(line["outcome"] == "right")
    return {request: mean(right) for request, right in tries.items()}


def gap(one: Mapping[str, float], other: Mapping[str, float]) -> Json | None:
    """How many points `one` is above `other` on the requests that both have, with the 90%
    interval from drawing the requests anew. `low_95` is the lower end of the 95% interval. None
    when they share none."""
    shared = sorted(one.keys() & other.keys())
    if not shared:
        return None
    apart = [(one[request] - other[request]) * 100 for request in shared]
    draw = random.Random(SEED)
    means = sorted(mean(draw.choices(apart, k=len(apart))) for _ in range(DRAWS))
    return {
        "points": round(mean(apart), 1),
        "low": round(means[DRAWS // 20], 1),
        "high": round(means[-DRAWS // 20 - 1], 1),
        "low_95": round(means[DRAWS // 40], 1),
        "requests": len(shared),
    }


def counts_of(lines: list[Json]) -> Json:
    """What happened in the sessions of one model with one list."""
    counted = [line for line in lines if line["outcome"] not in NOT_COUNTED]
    needed = [line for line in counted if line["needs"]]
    unneeded = [line for line in counted if not line["needs"]]
    by_kind: dict[str, list[Json]] = defaultdict(list)
    for line in needed:
        by_kind[line["kind"]].append(line)
    steps = [step for line in counted for step in line["steps"]]

    def share(part: list[Json], outcome: str) -> float | None:
        return round(100 * mean(it["outcome"] == outcome for it in part), 1) if part else None

    return {
        "sessions": len(lines),
        "outcomes": dict(Counter(line["outcome"] for line in lines)),
        "right_percent": share(needed, "right"),
        "right_percent_by_kind": {kind: share(it, "right") for kind, it in sorted(by_kind.items())},
        "unneeded_pick_percent": share(unneeded, "wrong"),
        "sessions_with_an_invented_name": sum(bool(line["invented"]) for line in counted),
        "picks_without_a_required_input": sum(bool(line.get("missing")) for line in counted),
        "replies_a_session": round(len(steps) / len(counted), 2) if counted else None,
        "tokens": {
            kind: sum(step["tokens"][kind] for step in steps)
            for kind in ("new", "written", "cached", "output")
        },
        "usd": round(sum(step["usd"] for line in lines for step in line["steps"]), 4),
    }


def table(lines: list[Json], pairs: Iterable[tuple[str, str]]) -> Json:
    """The counts of every model with every list, and the gaps between the `pairs` of lists on the
    requests that need a pick."""
    by: dict[str, dict[str, list[Json]]] = defaultdict(lambda: defaultdict(list))
    for line in lines:
        by[line["model"]][line["way"]].append(line)
    result: Json = {}
    for model, ways in sorted(by.items()):
        right = {way: rates(it for it in own if it["needs"]) for way, own in ways.items()}
        result[model] = {
            "ways": {way: counts_of(own) for way, own in ways.items()},
            "gaps": {
                f"{one} minus {other}": gap(right[one], right[other])
                for one, other in pairs
                if one in right and other in right
            },
        }
    return result
