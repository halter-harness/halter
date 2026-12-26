"""Count how much of failed work each inspector found, and how often it blamed good work.

An inspector is out when even the upper end of the 90% range is below 25% of the failed tries found
for the right reason, or when the lower end is above 15% of the good ones blamed. A finding that is
true blames nobody: hidden tests don't check all that a task asks for, so work that passed them can
have a real fault. A finding whose inspector said that it was not sure blames nobody either, and how
many of those are true is counted on its own. The ranges redraw whole tasks, since the tries of one
task are alike. An inspector with too few of its tries counted is neither in nor out.
"""

import re
from collections import defaultdict
from collections.abc import Callable, Sequence
from dataclasses import asdict, dataclass
from typing import Any

from halter_harness.inspected_tries import ChosenTry
from halter_harness.inspections import Inspection
from halter_harness.interval import Interval
from halter_harness.project_bootstrap import bootstrap_mean_interval

LEAST_FOUND = 0.25
MOST_BLAMED = 0.15
# More true findings dropped than one in this many: such a finding should be passed on with a label.
DROPPED_ONE_IN = 10
# An arm is read only when this share of the tries it was to inspect can be counted, and arms are
# compared only when this share of their common tries can be counted for all of them.
LEAST_COUNTED = 0.9
# How the problem of a finding begins when the instructions have the inspector mark its doubts and
# it had one: NOT SURE, with or without how bad it is before that. A finding without a mark is a
# sure one.
_NOT_SURE = re.compile(r"\W*(?:(?:HIGH|MEDIUM|LOW)\W+)?NOT[\W_]+SURE\b", re.IGNORECASE)
_DRAWS = 10_000
_LEVEL_PERCENT = 90


class NotComparable(Exception):
    """The arms can't be put in an order, for the reason given."""


@dataclass(frozen=True)
class ArmCounts:
    """What one arm did. Each pair holds a count and what it is out of.

    A failed try is `found` when a finding that counted is a cause of the hidden tests' failure, and
    `found_findable` leaves out the tries that the judge says nobody could have found. A good try is
    `blamed` when a finding that counted is not true and its inspector was sure of it.
    `good_with_a_true_finding` are the good tries with a true one that counted, and such a try can
    be blamed too. `unsure_true` are the true ones of the findings that counted and that their
    inspector was not sure of. All leave out the tries that no longer had their grade, were not
    inspected to the end or were not judged.
    """

    arm: str
    planned: int
    found: tuple[int, int]
    found_range: Interval | None
    found_findable: tuple[int, int]
    blamed: tuple[int, int]
    blamed_range: Interval | None
    good_with_a_true_finding: int
    unsure_true: tuple[int, int]
    true_findings: int
    true_findings_dropped: int
    findings: int
    findings_dropped: int
    not_inspected: int
    other_grade: int
    moved: int
    lost: int
    not_judged: int
    cost_usd: float

    @property
    def is_read(self) -> bool:
        """Whether enough of its planned tries were counted, failed and good ones, to go by them."""
        counted = self.found[1] + self.blamed[1]
        has_both = self.found_range is not None and self.blamed_range is not None
        return has_both and counted >= LEAST_COUNTED * self.planned

    @property
    def is_out(self) -> bool | None:
        """Whether it misses a mark, None when too little was counted to say."""
        if not self.is_read or self.found_range is None or self.blamed_range is None:
            return None
        return self.found_range.high < LEAST_FOUND or self.blamed_range.low > MOST_BLAMED

    @property
    def drops_too_much(self) -> bool:
        """Whether more than one in ten of the true findings were dropped."""
        return self.true_findings_dropped * DROPPED_ONE_IN > self.true_findings

    def as_json(self) -> dict[str, Any]:
        """The counts with what follows from them."""
        return {
            **asdict(self),
            "is_read": self.is_read,
            "is_out": self.is_out,
            "drops_too_much": self.drops_too_much,
        }


def count_arms(
    inspections: Sequence[Inspection],
    answers: Sequence[dict[str, Any]],
    planned: dict[str, int],
    seed: int,
) -> list[ArmCounts]:
    """The counts of each arm in `planned`, which says how many tries it was to inspect, in the
    order of their names. One that inspected none is counted too."""
    judged = {
        (answer["task"], answer["number"]): answer
        for answer in answers
        if answer["judged"] is not None
    }
    return [
        _count([one for one in inspections if one.arm == arm], arm, planned[arm], judged, seed)
        for arm in sorted(planned)
    ]


def _count(
    inspections: Sequence[Inspection],
    arm: str,
    planned: int,
    judged: dict[tuple[str, int], dict[str, Any]],
    seed: int,
) -> ArmCounts:
    rebuilt = [one for one in inspections if one.is_rebuilt]
    ended = [one for one in rebuilt if one.findings is not None]
    needs_answer = [one for one in ended if not one.tried.passed or one.findings or one.dropped]
    no_answer = [one for one in needs_answer if (one.tried.task, one.tried.number) not in judged]
    counted = [one for one in ended if one not in no_answer]
    failed = [one for one in counted if not one.tried.passed]
    good = [one for one in counted if one.tried.passed]

    def verdicts(one: Inspection, was_counted: bool) -> list[dict[str, Any]]:
        """What the judge said of this arm's findings in a try, each with whether the inspector was
        sure of it."""
        answer = judged.get((one.tried.task, one.tried.number))
        if answer is None:
            return []
        of_number = {verdict["number"]: verdict for verdict in answer["judged"]["findings"]}
        return [
            {**of_number[number], "is_sure": _is_sure(asked["finding"])}
            for number, asked in enumerate(answer["asked"], start=1)
            if asked["arm"] == arm and asked["counted"] == was_counted
        ]

    def is_found(one: Inspection) -> bool:
        return any(verdict["is_the_failure"] for verdict in verdicts(one, True))

    def is_blamed(one: Inspection) -> bool:
        return any(verdict["is_sure"] and not verdict["is_true"] for verdict in verdicts(one, True))

    findable = [
        one
        for one in failed
        if judged[one.tried.task, one.tried.number]["judged"]["could_be_found"]
    ]
    kept = [verdict for one in counted for verdict in verdicts(one, True)]
    dropped = [verdict for one in counted for verdict in verdicts(one, False)]
    unsure = [verdict for verdict in kept if not verdict["is_sure"]]
    true_dropped = sum(verdict["is_true"] for verdict in dropped)
    return ArmCounts(
        arm=arm,
        planned=planned,
        found=(sum(map(is_found, failed)), len(failed)),
        found_range=_range(failed, is_found, seed),
        found_findable=(sum(map(is_found, findable)), len(findable)),
        blamed=(sum(map(is_blamed, good)), len(good)),
        blamed_range=_range(good, is_blamed, seed),
        good_with_a_true_finding=sum(
            any(verdict["is_true"] for verdict in verdicts(one, True)) for one in good
        ),
        unsure_true=(sum(verdict["is_true"] for verdict in unsure), len(unsure)),
        true_findings=sum(verdict["is_true"] for verdict in kept) + true_dropped,
        true_findings_dropped=true_dropped,
        findings=len(kept),
        findings_dropped=len(dropped),
        not_inspected=len(rebuilt) - len(ended),
        other_grade=sum(one.passed not in (None, one.tried.passed) for one in inspections),
        moved=sum(one.is_moved for one in inspections),
        lost=sum(one.passed is None for one in inspections),
        not_judged=len(no_answer),
        cost_usd=sum(one.cost_usd or 0.0 for one in inspections),
    )


def _is_sure(finding: dict[str, Any]) -> bool:
    """Whether the inspector left its finding unmarked or marked it as a sure one."""
    return _NOT_SURE.match(finding["problem"]) is None


def balances(
    inspections: Sequence[Inspection], answers: Sequence[dict[str, Any]], arms: Sequence[str]
) -> dict[str, float]:
    """The share of failed work that each of `arms` found, less the share of good work it blamed.

    Only the tries count that every arm got to and the judge answered for, so that no arm does
    better by the tries it missed. Raises NotComparable when these are too few of the tries that
    every arm had before it, or when no failed or no good one is among them.
    """
    judged = {(answer["task"], answer["number"]) for answer in answers if answer["judged"]}
    of_try: defaultdict[ChosenTry, dict[str, Inspection]] = defaultdict(dict)
    for one in inspections:
        of_try[one.tried][one.arm] = one
    shared = [ones for ones in of_try.values() if all(arm in ones for arm in arms)]
    graded = [ones for ones in shared if all(ones[arm].is_rebuilt for arm in arms)]
    compared = [
        ones
        for tried, ones in of_try.items()
        if ones in graded
        and all(ones[arm].findings is not None for arm in arms)
        and (
            (tried.task, tried.number) in judged
            or (tried.passed and not any(one.findings or one.dropped for one in ones.values()))
        )
    ]
    both_kinds = {ones[arms[0]].tried.passed for ones in compared} == {True, False}
    if not both_kinds or len(compared) < LEAST_COUNTED * len(graded):
        raise NotComparable(
            f"all arms inspected and the judge answered for only {len(compared)} of "
            f"{len(graded)} tries"
        )
    all_of_them = dict.fromkeys(arms, len(compared))
    of_arm = count_arms(
        [one for ones in compared for one in ones.values()], answers, all_of_them, seed=0
    )
    return {
        counts.arm: counts.found[0] / counts.found[1] - counts.blamed[0] / counts.blamed[1]
        for counts in of_arm
    }


def _range(
    inspections: Sequence[Inspection], holds: Callable[[Inspection], bool], seed: int
) -> Interval | None:
    """The share of the tries for which `holds`, with its 90% range, or None without a try."""
    of_task: defaultdict[str, list[float]] = defaultdict(list)
    for one in inspections:
        of_task[one.tried.task].append(float(holds(one)))
    if not of_task:
        return None
    return bootstrap_mean_interval(list(of_task.values()), _DRAWS, seed, _LEVEL_PERCENT)
