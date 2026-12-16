"""The gate's decision: the veto on lost tries, the keep rule of the plan's claim, and the screen.

The rules are taken in a fixed order. The veto comes first. Then only the keep rule of the claim
the plan made before the run applies, since with both rules open to every run a change that does
nothing would be kept more often than the 90% bar allows. Anything else is not proven.
"""

from dataclasses import dataclass
from enum import StrEnum

from halter_harness.interval import Interval

# A candidate is vetoed only when its share of lost tries is at least this many points above the
# baseline's: the interval alone would fire on three lost tries against none.
VETO_POINTS = 2
# The cost rule keeps a cheaper change only when its score estimate is no lower than this.
COST_RULE_SCORE_FLOOR_POINTS = -2.0


class Claim(StrEnum):
    """What the plan says the change improves."""

    SCORE = "score"
    COST = "cost"


class Split(StrEnum):
    """The split a run used. Only a keep on the held-out split lets a change merge."""

    DEV = "dev"
    HELD_OUT = "held-out"


class Outcome(StrEnum):
    """What the gate says about the change."""

    KEEP = "keep"
    KEEP_FOR_COST = "keep-for-cost"
    VETOED = "vetoed"
    NOT_PROVEN = "not-proven"


class DecidedBy(StrEnum):
    """The rule that gave the outcome."""

    LOST_TRIES_VETO = "lost-tries-veto"
    SCORE_RULE = "score-rule"
    COST_RULE = "cost-rule"
    NO_RULE = "no-rule"


@dataclass(frozen=True)
class LostTries:
    """Each arm's count of lost and planned tries, and the paired interval of the per-task
    difference in the share lost, candidate minus baseline, in percentage points."""

    baseline_lost: int
    baseline_planned: int
    candidate_lost: int
    candidate_planned: int
    paired_t: Interval


@dataclass(frozen=True)
class Evidence:
    """Everything the rules read, in percentage points for score and US dollars for cost."""

    lost_tries: LostTries
    score_paired_t: Interval
    score_bootstrap: Interval
    cost_per_solve_difference: Interval


@dataclass(frozen=True)
class Decision:
    """The outcome, the rule that gave it, and on the development split whether to confirm."""

    outcome: Outcome
    decided_by: DecidedBy
    worth_a_confirm: bool | None


def decide(claim: Claim, split: Split, evidence: Evidence) -> Decision:
    """Apply the veto, then the claim's keep rule, and say whether a screen goes on to a confirm.

    `worth_a_confirm` is None on the held-out split, where a run is a confirm itself.
    """
    if is_vetoed(evidence.lost_tries):
        outcome, decided_by = Outcome.VETOED, DecidedBy.LOST_TRIES_VETO
    elif claim_rule_keeps(claim, evidence):
        match claim:
            case Claim.SCORE:
                outcome, decided_by = Outcome.KEEP, DecidedBy.SCORE_RULE
            case Claim.COST:
                outcome, decided_by = Outcome.KEEP_FOR_COST, DecidedBy.COST_RULE
    else:
        outcome, decided_by = Outcome.NOT_PROVEN, DecidedBy.NO_RULE
    match split:
        case Split.DEV:
            worth_a_confirm = outcome is not Outcome.VETOED and points_the_right_way(
                claim, evidence
            )
        case Split.HELD_OUT:
            worth_a_confirm = None
    return Decision(outcome=outcome, decided_by=decided_by, worth_a_confirm=worth_a_confirm)


def is_vetoed(lost: LostTries) -> bool:
    """Say whether the candidate loses at least 2 points more of its tries and the interval agrees.

    The size is compared in whole numbers, so a share that is exactly 2 points higher is not
    lost to rounding.
    """
    # candidate_lost / candidate_planned - baseline_lost / baseline_planned >= VETO_POINTS / 100
    gap = lost.candidate_lost * lost.baseline_planned - lost.baseline_lost * lost.candidate_planned
    big_enough = 100 * gap >= VETO_POINTS * lost.candidate_planned * lost.baseline_planned
    return big_enough and lost.paired_t.low > 0


def claim_rule_keeps(claim: Claim, evidence: Evidence) -> bool:
    """Say whether the keep rule of the plan's claim, and only that rule, keeps the change."""
    match claim:
        case Claim.SCORE:
            return evidence.score_paired_t.low > 0 and evidence.score_bootstrap.low > 0
        case Claim.COST:
            return (
                evidence.cost_per_solve_difference.high < 0
                and evidence.score_paired_t.estimate >= COST_RULE_SCORE_FLOOR_POINTS
            )


def points_the_right_way(claim: Claim, evidence: Evidence) -> bool:
    """Say whether the estimate is not on the wrong side of zero for the claim.

    A screen sends a change on unless its score difference is below zero for a score claim, or
    its cost per solve difference is above zero for a cost claim.
    """
    match claim:
        case Claim.SCORE:
            return evidence.score_paired_t.estimate >= 0
        case Claim.COST:
            return evidence.cost_per_solve_difference.estimate <= 0
