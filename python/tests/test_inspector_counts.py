"""Check how the inspectors' findings are counted and when an inspector is out."""

from collections.abc import Sequence
from dataclasses import replace
from itertools import zip_longest
from pathlib import Path
from typing import Any

import pytest

from halter_harness.inspected_tries import ChosenTry
from halter_harness.inspections import Inspection
from halter_harness.inspector_counts import ArmCounts, NotComparable, balances, count_arms
from halter_harness.interval import Interval

FINDING = {"problem": "made up"}


def inspected(
    task: str,
    *,
    passed: bool,
    number: int = 1,
    arm: str = "tries",
    kept: int = 0,
    dropped: int = 0,
    regraded: bool | None = None,
    ended: bool = True,
    moved: bool = False,
) -> Inspection:
    """An inspection of a try that `passed`, whose rebuilt work got the same grade by default."""
    tried = ChosenTry(task, "sha256:1", number, "choose", "job", f"{task}__a", "halter", passed)
    return Inspection(
        tried=tried,
        arm=arm,
        passed=passed if regraded is None else regraded,
        is_moved=moved,
        findings=[FINDING] * kept if ended else None,
        dropped=[FINDING] * dropped if ended else None,
        cost_usd=0.5,
        trial_folder=Path("trial"),
    )


def answered(
    task: str,
    findings: list[tuple[str, bool, bool, bool]],
    *,
    number: int = 1,
    could_be_found: bool = True,
    problems: Sequence[str] = (),
) -> dict[str, Any]:
    """The judge's answer to a try. Each finding is its arm, whether it counted, whether it is true
    and whether it is the failure. `problems` are the words of the first ones, when they matter."""
    return {
        "task": task,
        "number": number,
        "asked": [
            {"arm": arm, "counted": counted, "finding": {"problem": problem or "made up"}}
            for (arm, counted, _, _), problem in zip_longest(findings, problems)
        ],
        "judged": {
            "findings": [
                {"number": place, "is_true": is_true, "is_the_failure": is_failure}
                for place, (_, _, is_true, is_failure) in enumerate(findings, start=1)
            ],
            "could_be_found": could_be_found,
        },
    }


def count(inspections: list[Inspection], answers: list[dict[str, Any]]) -> ArmCounts:
    """The counts of the one arm, which was to inspect these tries."""
    [counts] = count_arms(inspections, answers, {"tries": len(inspections)}, seed=1)
    return counts


def test_a_failed_try_is_found_only_by_a_finding_that_counted_and_is_the_failure() -> None:
    """A true finding about something else, and one that was dropped, find nothing."""
    inspections = [
        inspected("a", passed=False, kept=1),
        inspected("b", passed=False, kept=2),
        inspected("c", passed=False, dropped=1),
        replace(inspected("d", passed=False), cost_usd=None),
    ]
    answers = [
        answered("a", [("tries", True, True, True)]),
        answered("b", [("tries", True, True, False), ("tries", True, True, False)]),
        answered("c", [("tries", False, True, True)]),
        answered("d", [], could_be_found=False),
    ]
    counts = count(inspections, answers)
    assert counts.found == (1, 4)
    assert counts.found_findable == (1, 3)
    assert (counts.findings, counts.findings_dropped) == (3, 1)
    assert (counts.true_findings, counts.true_findings_dropped) == (4, 1)
    assert counts.cost_usd == 1.5


def test_good_work_is_blamed_only_by_a_counted_finding_that_is_not_true() -> None:
    """A true one is counted on its own, and one of each counts in both."""
    inspections = [
        inspected("a", passed=True, kept=1),
        inspected("b", passed=True, kept=1),
        inspected("c", passed=True, dropped=1),
        inspected("d", passed=True),
        inspected("e", passed=True, kept=2),
    ]
    answers = [
        answered("a", [("tries", True, True, False)]),
        answered("e", [("tries", True, True, False), ("tries", True, False, False)]),
        answered("b", [("tries", True, False, False)]),
        answered("c", [("tries", False, False, False)]),
    ]
    counts = count(inspections, answers)
    assert counts.blamed == (2, 5)
    assert counts.blamed_range is not None
    assert counts.blamed_range.estimate == 0.4
    assert counts.good_with_a_true_finding == 2
    assert counts.not_judged == 0


def test_a_doubt_that_is_not_true_blames_nobody_and_is_counted_on_its_own() -> None:
    """A doubt can still find the failure. One that was dropped is in neither count."""
    doubt, sure, untrue = "NOT SURE, LOW. Made up.", "SURE, HIGH. Made up.", ("tries", True, False)
    inspections = [
        inspected("a", passed=True, kept=2, dropped=1),
        inspected("b", passed=True, kept=2),
        inspected("c", passed=True, kept=1),
        inspected("d", passed=False, kept=1),
    ]
    answers = [
        answered(
            "a",
            [(*untrue, False), ("tries", True, True, False), ("tries", False, True, False)],
            problems=[doubt, doubt, doubt],
        ),
        answered("b", [(*untrue, False), ("tries", True, True, False)], problems=[sure, sure]),
        answered("c", [(*untrue, False)], problems=["**Not sure**, low. Made up."]),
        answered("d", [("tries", True, True, True)], problems=[doubt]),
    ]
    counts = count(inspections, answers)
    assert counts.blamed == (1, 3)
    assert counts.unsure_true == (2, 4)
    assert counts.found == (1, 1)


@pytest.mark.parametrize(
    ("problem", "blames"),
    [
        ("NOT SURE, LOW. Made up.", False),
        ("LOW, NOT SURE. Made up.", False),
        ('"[NOT SURE, LOW]" Made up.', False),
        ("**medium** / not_sure: made up.", False),
        ("SURE, LOW. Made up.", True),
        ("Made up. It is not sure to end.", True),
        ("Not surely made up.", True),
    ],
)
def test_a_doubt_is_known_by_how_its_problem_begins(problem: str, blames: bool) -> None:
    answers = [answered("a", [("tries", True, False, False)], problems=[problem])]
    counts = count([inspected("a", passed=True, kept=1)], answers)
    assert counts.blamed == (int(blames), 1)


def test_a_try_that_can_not_be_counted_is_named_and_left_out() -> None:
    """One lost, one with another grade, one whose repository moved, one with no answer and one
    whose inspector was cut off."""
    inspections = [
        replace(inspected("lost", passed=False), passed=None),
        inspected("other", passed=False, regraded=True),
        inspected("moved", passed=False, moved=True),
        inspected("silent", passed=False),
        inspected("blamed", passed=True, kept=1),
        inspected("cut", passed=False, ended=False),
        inspected("cut", passed=False, number=2, ended=False),
    ]
    answers = [
        {"task": "silent", "number": 1, "asked": [], "judged": None},
    ]
    counts = count(inspections, answers)
    assert (counts.lost, counts.other_grade, counts.moved, counts.not_judged) == (1, 1, 1, 2)
    assert counts.not_inspected == 2
    assert (counts.found, counts.blamed) == ((0, 0), (0, 0))
    assert counts.cost_usd == 3.5


def test_each_arm_is_counted_by_its_own_findings() -> None:
    """One answer holds the findings of every arm."""
    inspections = [
        inspected("a", passed=False, arm="quotes", kept=1),
        inspected("a", passed=False, arm="tries", kept=1),
    ]
    answers = [answered("a", [("tries", True, True, True), ("quotes", True, False, False)])]
    quotes, tries = count_arms(inspections, answers, {"tries": 1, "quotes": 1}, seed=1)
    assert (quotes.arm, quotes.found) == ("quotes", (0, 1))
    assert (tries.arm, tries.found) == ("tries", (1, 1))


def test_the_range_redraws_whole_tasks() -> None:
    """Ten tries of one task say no more than that task, so its range is wide."""
    inspections = [
        inspected(task, passed=False, number=number, kept=task == "a")
        for task in ("a", "b")
        for number in range(1, 6)
    ]
    answers = [
        answered(task, [("tries", True, True, True)] if task == "a" else [], number=number)
        for task in ("a", "b")
        for number in range(1, 6)
    ]
    counts = count(inspections, answers)
    assert counts.found == (5, 10)
    assert counts.found_range is not None
    assert (counts.found_range.low, counts.found_range.high) == (0.0, 1.0)


@pytest.mark.parametrize(
    ("found_high", "blamed_low", "is_out"),
    [(0.25, 0.15, False), (0.9, 0.0, False), (0.24, 0.0, True), (0.9, 0.16, True)],
)
def test_an_inspector_is_out_when_a_whole_range_misses_its_mark(
    found_high: float, blamed_low: float, is_out: bool
) -> None:
    """At the mark itself it stays in."""
    counts = replace(
        count([inspected("a", passed=False), inspected("b", passed=True)], [answered("a", [])]),
        found_range=Interval(0.0, 0.0, found_high),
        blamed_range=Interval(blamed_low, blamed_low, 1.0),
    )
    assert counts.is_out is is_out
    assert counts.as_json()["is_out"] is is_out


@pytest.mark.parametrize(
    "inspections",
    [[inspected("a", passed=False)], [inspected("a", passed=True)], []],
)
def test_an_inspector_with_one_kind_of_try_alone_is_neither_in_nor_out(
    inspections: list[Inspection],
) -> None:
    """Without a single good try nobody knows how often it blames one, whatever it finds."""
    counts = count(inspections, [answered("a", [])])
    assert not counts.is_read
    assert counts.is_out is None


@pytest.mark.parametrize(("never_ran", "is_read"), [(1, True), (2, False)])
def test_an_inspector_is_read_when_nine_in_ten_of_its_planned_tries_are_counted(
    never_ran: int, is_read: bool
) -> None:
    """A trial that never ran left nothing behind, so only the plan knows of it. This one blames
    every good try, and that puts it out as soon as it is read."""
    inspections = [
        inspected("ab"[number % 2], passed=number % 2 == 1, number=number, kept=1)
        for number in range(1, 11 - never_ran)
    ]
    answers = [
        answered(one.tried.task, [("tries", True, True, False)], number=one.tried.number)
        for one in inspections
    ]
    [counts] = count_arms(inspections, answers, {"tries": 10}, seed=1)
    assert counts.planned == 10
    assert counts.is_read is is_read
    assert counts.as_json()["is_read"] is is_read
    assert counts.is_out is (True if is_read else None)


@pytest.mark.parametrize(("dropped", "too_much"), [(0, False), (1, False), (2, True)])
def test_more_than_one_true_finding_in_ten_dropped_is_too_much(
    dropped: int, too_much: bool
) -> None:
    """Such findings should go on with a label, so the count says so."""
    counts = replace(
        count([inspected("a", passed=False)], [answered("a", [])]),
        true_findings=10,
        true_findings_dropped=dropped,
    )
    assert counts.drops_too_much is too_much


def of_two_arms(tries: int = 10) -> tuple[list[Inspection], list[dict[str, Any]]]:
    """Failed tries of `a` and good ones of `b`. The arm `one` finds every failure and blames every
    good try, and the arm `two` finds half of them and blames none."""
    inspections = []
    answers = []
    for number in range(1, tries + 1):
        by_two = number % 2
        inspections += [
            inspected("a", passed=False, number=number, arm="one", kept=1),
            inspected("a", passed=False, number=number, arm="two", kept=by_two),
            inspected("b", passed=True, number=number, arm="one", kept=1),
            inspected("b", passed=True, number=number, arm="two"),
        ]
        found = [("one", True, True, True), *([("two", True, True, True)] if by_two else [])]
        answers += [
            answered("a", found, number=number),
            answered("b", [("one", True, False, False)], number=number),
        ]
    return inspections, answers


def test_the_balance_is_what_is_found_less_what_is_blamed() -> None:
    assert balances(*of_two_arms(), ["one", "two"]) == {"one": 0.0, "two": 0.5}


def test_a_part_of_the_good_work_blamed_costs_that_part() -> None:
    inspections, answers = of_two_arms()
    spared = [
        replace(one, findings=[]) if one.tried.passed and one.tried.number > 4 else one
        for one in inspections
    ]
    unblamed = [
        answered("b", [], number=answer["number"])
        if answer["task"] == "b" and answer["number"] > 4
        else answer
        for answer in answers
    ]
    assert balances(spared, unblamed, ["one", "two"]) == {"one": 0.6, "two": 0.5}


def test_a_true_finding_in_good_work_costs_nothing() -> None:
    inspections, answers = of_two_arms()
    true = [
        answered("b", [("one", True, True, False)], number=answer["number"])
        if answer["task"] == "b"
        else answer
        for answer in answers
    ]
    assert balances(inspections, true, ["one", "two"]) == {"one": 1.0, "two": 0.5}


def test_a_try_that_one_arm_missed_counts_for_none() -> None:
    """Else an arm would do better by what it did not get to."""
    inspections, answers = of_two_arms()
    missed = next(one for one in inspections if one.arm == "two" and one.findings)
    cut = [replace(one, findings=None) if one is missed else one for one in inspections]
    assert balances(cut, answers, ["one", "two"]) == {"one": 0.0, "two": 4 / 9}
    regraded = [replace(one, is_moved=True) if one is missed else one for one in inspections]
    assert balances(regraded, answers, ["one", "two"]) == {"one": 0.0, "two": 4 / 9}


def test_a_good_try_in_which_nobody_found_a_fault_needs_no_answer() -> None:
    inspections, answers = of_two_arms()
    quiet = [replace(one, findings=[]) if one.tried.passed else one for one in inspections]
    of_failed = [answer for answer in answers if answer["task"] == "a"]
    assert balances(quiet, of_failed, ["one", "two"]) == {"one": 1.0, "two": 0.5}


def test_arms_are_not_compared_when_too_little_can_be_counted_for_both() -> None:
    """Nineteen tries in twenty are enough, and seventeen are not. Neither is one kind alone."""
    inspections, answers = of_two_arms()
    assert balances(inspections, answers[:-1], ["one", "two"])
    with pytest.raises(NotComparable, match="only 17 of 20 tries"):
        balances(inspections, answers[:-3], ["one", "two"])
    failed = [one for one in inspections if not one.tried.passed]
    with pytest.raises(NotComparable, match="only 10 of 10"):
        balances(failed, answers, ["one", "two"])
    with pytest.raises(NotComparable, match="only 0 of 0"):
        balances([], [], ["one", "two"])


def test_an_arm_that_leaves_tries_out_is_compared_on_the_others_only() -> None:
    inspections, answers = of_two_arms()
    fewer = [one for one in inspections if one.arm == "one" or one.tried.number <= 2]
    assert balances(fewer, answers, ["one", "two"]) == {"one": 0.0, "two": 0.5}
