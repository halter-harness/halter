"""Work a result's numbers out again from its task rows, so a changed number no longer matches.

This shows that a result agrees with itself. It can't show that the rows are what ran: that
rests on the job folders, whose lock and result-file hashes the result holds.
"""

import math
from collections.abc import Mapping
from typing import Any

from halter_harness.paired_tasks import Arm
from halter_harness.result_numbers import result_numbers
from halter_harness.result_settings import result_settings

# Another machine may round the last bits of a sum or a percentile differently.
TOLERANCE = 1e-9

# Where the result came from rather than what its rows give.
PROVENANCE_KEYS = frozenset(
    {
        "schema_version",
        "plan_sha256",
        "split",
        "claim",
        "started_at",
        "finished_at",
        "harbor",
        "tool",
        "task_rows",
    }
)


def recomputed_problems(result: Mapping[str, Any], label: str) -> list[str]:
    """Name each number of a result that its own task rows and settings don't give.

    The settings are worked out from the plan's hash, the claim, the split and the arms, as
    halter-result works them out, so a result can't pick its own seed. The result must already
    fit its schema.
    """
    manifests = {arm: result["arms"][arm.value]["manifest"] for arm in Arm}
    settings = result_settings(
        result["plan_sha256"], result["claim"], result["split"]["split"], manifests
    )
    problems = []
    if result["tool"]["bootstrap_seed"] != settings.bootstrap_seed:
        problems.append(f"{label}: tool/bootstrap_seed is not the one the plan's hash gives")
    if result["tool"]["bootstrap_draws"] != settings.bootstrap_draws:
        problems.append(f"{label}: tool/bootstrap_draws is not {settings.bootstrap_draws}")
    try:
        numbers = result_numbers(result["task_rows"], settings)
    except ValueError as error:
        return [*problems, f"{label}: its task rows can't be counted: {error}"]
    written = {key: value for key, value in result.items() if key not in PROVENANCE_KEYS}
    written["arms"] = {arm: _from_rows(card) for arm, card in result["arms"].items()}
    found = _differences(written, numbers, "")
    return problems + [f"{label}: {path} differs from what its task rows give" for path in found]


def _from_rows(card: Mapping[str, Any]) -> dict[str, Any]:
    """Return an arm's card without what its rows can't give: its manifest and recorded cost."""
    kept = {key: value for key, value in card.items() if key != "manifest"}
    kept["cost"] = {key: value for key, value in card["cost"].items() if key != "recorded_usd"}
    return kept


def _differences(written: Any, worked_out: Any, path: str) -> list[str]:
    """Walk both values together and name each place they differ, numbers within the tolerance."""
    if isinstance(written, dict) and isinstance(worked_out, dict):
        found = []
        for key in sorted(set(written) | set(worked_out)):
            if key not in written or key not in worked_out:
                found.append(f"{path}{key}")
            else:
                found += _differences(written[key], worked_out[key], f"{path}{key}/")
        return found
    if isinstance(written, list) and isinstance(worked_out, list):
        if len(written) != len(worked_out):
            return [path.removesuffix("/")]
        found = []
        for index, (one, other) in enumerate(zip(written, worked_out, strict=True)):
            found += _differences(one, other, f"{path}{index}/")
        return found
    return [] if _same(written, worked_out) else [path.removesuffix("/")]


def _same(written: Any, worked_out: Any) -> bool:
    """Whether two plain values match, with numbers allowed to differ within the tolerance."""
    if isinstance(written, bool) or isinstance(worked_out, bool):
        return type(written) is type(worked_out) and written == worked_out
    if isinstance(written, int | float) and isinstance(worked_out, int | float):
        return math.isclose(written, worked_out, rel_tol=TOLERANCE, abs_tol=TOLERANCE)
    return type(written) is type(worked_out) and written == worked_out
