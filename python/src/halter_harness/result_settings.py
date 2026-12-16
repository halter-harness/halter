"""What a result's numbers depend on besides its task rows, fixed the same way for every reader."""

from collections.abc import Mapping
from typing import Any

from halter_harness.decision import Claim, Split
from halter_harness.paired_tasks import Arm
from halter_harness.result_numbers import Relabelling, Settings

BOOTSTRAP_DRAWS = 10_000
RELABELLING_DEALS = 2_000


def bootstrap_seed(plan_sha256: str) -> int:
    """Return the seed of every random draw, from the plan's hash so it was fixed before the run."""
    return int(plan_sha256[:8], 16)


def result_settings(
    plan_sha256: str, claim: str, split: str, manifests: Mapping[Arm, Mapping[str, Any]]
) -> Settings:
    """Return the settings of a result, from its plan's hash, claim and split and its arms.

    Both arms being one Halter build with one profile asks for the relabelling check, which
    shows how often the rule keeps a change that does nothing.
    """
    seed = bootstrap_seed(plan_sha256)
    halter = [arm for arm in Arm if manifests[arm]["kind"] == "halter"]
    same_build = len(halter) == len(Arm) and (
        len({(manifests[arm]["commit"], manifests[arm]["profile_sha256"]) for arm in Arm}) == 1
    )
    return Settings(
        claim=Claim(claim),
        split=Split(split),
        bootstrap_seed=seed,
        bootstrap_draws=BOOTSTRAP_DRAWS,
        halter_arms=halter,
        relabelling=Relabelling(seed=seed, deals=RELABELLING_DEALS) if same_build else None,
    )
