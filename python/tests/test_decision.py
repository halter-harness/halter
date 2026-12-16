"""Check each rule of the decision on evidence made up to sit on either side of it."""

import pytest

from halter_harness.decision import (
    Claim,
    DecidedBy,
    Evidence,
    LostTries,
    Outcome,
    Split,
    decide,
    is_vetoed,
)
from halter_harness.interval import Interval

NO_LOSSES = LostTries(0, 201, 0, 201, Interval(0.0, 0.0, 0.0))
CLEAR_GAIN = Interval(8.0, 2.0, 14.0)
NO_GAIN = Interval(0.5, -6.0, 7.0)
CHEAPER = Interval(-0.05, -0.09, -0.01)
NOT_CHEAPER = Interval(-0.02, -0.06, 0.03)


def evidence(
    score: Interval = NO_GAIN,
    bootstrap: Interval | None = None,
    cost: Interval = NOT_CHEAPER,
    lost: LostTries = NO_LOSSES,
) -> Evidence:
    return Evidence(
        lost_tries=lost,
        score_paired_t=score,
        score_bootstrap=bootstrap or score,
        cost_per_solve_difference=cost,
    )


def test_a_score_claim_with_both_lower_edges_above_zero_is_kept_by_the_score_rule() -> None:
    decision = decide(Claim.SCORE, Split.HELD_OUT, evidence(score=CLEAR_GAIN))
    assert (decision.outcome, decision.decided_by) == (Outcome.KEEP, DecidedBy.SCORE_RULE)


@pytest.mark.parametrize(
    ("paired", "bootstrap"),
    [(CLEAR_GAIN, Interval(8.0, -0.5, 15.0)), (Interval(8.0, -0.5, 15.0), CLEAR_GAIN)],
)
def test_a_score_claim_is_not_proven_when_either_lower_edge_is_not_above_zero(
    paired: Interval, bootstrap: Interval
) -> None:
    decision = decide(Claim.SCORE, Split.HELD_OUT, evidence(score=paired, bootstrap=bootstrap))
    assert (decision.outcome, decision.decided_by) == (Outcome.NOT_PROVEN, DecidedBy.NO_RULE)


def test_a_lower_edge_just_above_zero_is_kept() -> None:
    edge = Interval(3.0, 0.5, 6.0)
    assert decide(Claim.SCORE, Split.HELD_OUT, evidence(score=edge)).outcome is Outcome.KEEP


def test_a_lower_edge_of_exactly_zero_is_not_above_zero() -> None:
    edge = Interval(6.0, 0.0, 12.0)
    assert decide(Claim.SCORE, Split.HELD_OUT, evidence(score=edge)).outcome is Outcome.NOT_PROVEN
    for paired, bootstrap in ((CLEAR_GAIN, edge), (edge, CLEAR_GAIN)):
        held = evidence(score=paired, bootstrap=bootstrap)
        assert decide(Claim.SCORE, Split.HELD_OUT, held).outcome is Outcome.NOT_PROVEN


def test_a_cost_claim_that_is_cheaper_with_the_score_held_is_kept_by_the_cost_rule() -> None:
    decision = decide(Claim.COST, Split.HELD_OUT, evidence(cost=CHEAPER))
    assert (decision.outcome, decision.decided_by) == (Outcome.KEEP_FOR_COST, DecidedBy.COST_RULE)


def test_a_cost_claim_is_not_proven_when_the_cost_interval_reaches_zero() -> None:
    touching = Interval(-0.05, -0.09, 0.0)
    assert decide(Claim.COST, Split.HELD_OUT, evidence(cost=touching)).outcome is Outcome.NOT_PROVEN


@pytest.mark.parametrize(("estimate", "kept"), [(-2.0, True), (-2.01, False), (-5.0, False)])
def test_the_cost_rule_keeps_a_score_estimate_down_to_2_points_and_no_lower(
    estimate: float, kept: bool
) -> None:
    score = Interval(estimate, estimate - 6, estimate + 6)
    outcome = decide(Claim.COST, Split.HELD_OUT, evidence(score=score, cost=CHEAPER)).outcome
    assert (outcome is Outcome.KEEP_FOR_COST) == kept


def test_a_score_claim_is_never_kept_by_the_cost_rule() -> None:
    decision = decide(Claim.SCORE, Split.HELD_OUT, evidence(score=NO_GAIN, cost=CHEAPER))
    assert decision.outcome is Outcome.NOT_PROVEN


def test_a_cost_claim_is_never_kept_by_the_score_rule() -> None:
    decision = decide(Claim.COST, Split.HELD_OUT, evidence(score=CLEAR_GAIN, cost=NOT_CHEAPER))
    assert decision.outcome is Outcome.NOT_PROVEN


def test_a_veto_wins_over_a_keep() -> None:
    losing = LostTries(2, 201, 14, 201, Interval(6.0, 2.5, 9.5))
    for claim in Claim:
        decision = decide(claim, Split.HELD_OUT, evidence(CLEAR_GAIN, cost=CHEAPER, lost=losing))
        assert (decision.outcome, decision.decided_by) == (
            Outcome.VETOED,
            DecidedBy.LOST_TRIES_VETO,
        )


def test_three_lost_tries_against_none_do_not_veto() -> None:
    # 3 of 201 is 1.5 points, below the 2 points the veto asks for, though the interval agrees.
    assert not is_vetoed(LostTries(0, 201, 3, 201, Interval(1.5, 0.1, 2.9)))


def test_a_share_exactly_2_points_higher_vetoes_when_the_interval_agrees() -> None:
    assert is_vetoed(LostTries(1, 100, 3, 100, Interval(2.0, 0.2, 3.8)))
    assert not is_vetoed(LostTries(1, 100, 3, 100, Interval(2.0, 0.0, 3.8)))
    assert not is_vetoed(LostTries(1, 100, 3, 100, Interval(2.0, -0.4, 4.4)))
    assert not is_vetoed(LostTries(1, 100, 2, 100, Interval(1.0, 0.2, 1.8)))


def test_the_veto_compares_shares_when_the_arms_planned_different_counts() -> None:
    # 2 of 200 is 1%, 6 of 201 is 2.99%: 1.99 points apart, just short of the veto.
    assert not is_vetoed(LostTries(2, 200, 6, 201, Interval(2.0, 0.5, 3.5)))
    # 2 of 200 against 7 of 233 is 1% against 3.004%.
    assert is_vetoed(LostTries(2, 200, 7, 233, Interval(2.0, 0.5, 3.5)))


def test_a_baseline_that_loses_more_is_never_vetoed() -> None:
    assert not is_vetoed(LostTries(14, 201, 2, 201, Interval(-6.0, -9.5, -2.5)))


def test_a_held_out_run_has_no_confirm_answer() -> None:
    assert decide(Claim.SCORE, Split.HELD_OUT, evidence()).worth_a_confirm is None


@pytest.mark.parametrize(
    ("claim", "score", "cost", "worth"),
    [
        (Claim.SCORE, Interval(0.0, -7.0, 7.0), NOT_CHEAPER, True),
        (Claim.SCORE, Interval(-0.1, -7.0, 7.0), NOT_CHEAPER, False),
        (Claim.COST, NO_GAIN, Interval(0.0, -0.1, 0.1), True),
        (Claim.COST, NO_GAIN, Interval(0.001, -0.1, 0.1), False),
        (Claim.COST, Interval(-9.0, -15.0, -3.0), Interval(-0.01, -0.1, 0.1), True),
    ],
)
def test_a_screen_goes_on_unless_its_estimate_points_the_wrong_way(
    claim: Claim, score: Interval, cost: Interval, worth: bool
) -> None:
    decision = decide(claim, Split.DEV, evidence(score=score, cost=cost))
    assert decision.outcome is Outcome.NOT_PROVEN
    assert decision.worth_a_confirm is worth


def test_a_vetoed_screen_does_not_go_on() -> None:
    losing = LostTries(2, 201, 14, 201, Interval(6.0, 2.5, 9.5))
    assert (
        decide(Claim.SCORE, Split.DEV, evidence(CLEAR_GAIN, lost=losing)).worth_a_confirm is False
    )


def test_a_keep_on_the_development_split_also_goes_on() -> None:
    decision = decide(Claim.SCORE, Split.DEV, evidence(score=CLEAR_GAIN))
    assert (decision.outcome, decision.worth_a_confirm) == (Outcome.KEEP, True)
