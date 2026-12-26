"""Check how reports are told to the inspector that checks them, and what is counted after it."""

import json
from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest
from test_inspections import chosen, ends_with, inspection_job
from test_inspector_plan import FIRST, READER, TRIES, digest, write_arms
from test_inspector_plan import experiment as experiment
from test_job_folder import MadeUpTrial

from halter_harness.checked_reports import count_checked, main, numbers_in
from halter_harness.inspections import Inspection, NotRead
from halter_harness.reports_to_check import Report, as_told, read_reports


def report(problem: str, *, true: bool = True, failure: bool = False) -> Report:
    """A made-up report."""
    finding = {"problem": problem, "words": "one day", "command": "true", "printed": "2"}
    return Report(finding, true, failure)


def again(*problems: str) -> list[dict[str, Any]]:
    """Findings with these problems."""
    return [report(problem).finding for problem in problems]


def check(
    findings: list[dict[str, Any]] | None,
    *,
    number: int = 1,
    passed: bool = True,
    moved: bool = False,
    dropped: tuple[str, ...] = (),
    is_finished: bool = True,
) -> Inspection:
    """The check of try `number`, which kept its grade."""
    tried = chosen(number, passed=passed)
    not_shown = again(*dropped)
    return Inspection(
        tried, "checks", passed, moved, findings, [], 0.25, Path(), is_finished, not_shown
    )


def test_a_report_is_told_with_its_number_and_without_how_sure_it_is() -> None:
    by_a_test = {
        "problem": "It hangs.",
        "test_file": "tests/test_end.py",
        "command": "make",
        "printed": "FAILED",
    }
    told = as_told([report("NOT SURE, LOW. It is late."), Report(by_a_test, False, False)])
    assert told == (
        "REPORT 1\nProblem: It is late.\nWords it says are broken: one day\n"
        "Command: true\nPrinted: 2\n\n"
        "REPORT 2\nProblem: It hangs.\nTest it says fails: tests/test_end.py\n"
        "Command: make\nPrinted: FAILED\n"
    )


@pytest.mark.parametrize(
    ("problem", "numbers"),
    [
        ("REPORT 3. It is late.", {3}),
        ("**Report 12:** It is late.", {12}),
        ("REPORTS 1, 4 and 7: It is late.", {1, 4, 7}),
        ("REPORT 2, and 5: It is late.", {2, 5}),
        ("REPORT 2: 30 days are missing.", {2}),
        ("REPORT 4 and REPORT 9: It is late.", {4, 9}),
        ("REPORTS 4-6: It is late.", {4, 5, 6}),
        ("REPORTS 4/9: It is late.", {4, 9}),
        ("REPORT #4: It is late.", {4}),
        ("SURE, HIGH. REPORT 4: It is late.", {4}),
        ("REPORTS 4 to 6: It is late.", {4, 5, 6}),
        ("REPORTS 4, 7, & 9: It is late.", {4, 7, 9}),
        ("REPORT 4 (and 9): It is late.", {4, 9}),
        ("REPORT 2, 3 days are missing", {2}),
        ("REPORT 4 and 2 of its rows are lost.", {4}),
        ("REPORT 4th", set()),
        ("It is late, as REPORT 3 says.", set()),
        ("REPORTED 3 times.", set()),
    ],
)
def test_the_numbers_are_read_from_the_start_of_a_problem(problem: str, numbers: set[int]) -> None:
    assert numbers_in(problem) == numbers


def test_what_was_kept_is_counted_by_what_the_judge_said() -> None:
    reports = {
        ("days", 1): [
            report("SURE. A"),
            report("NOT SURE. B"),
            report("SURE. C", true=False),
            report("NOT SURE. D", true=False),
        ],
        ("days", 2): [report("SURE. E", failure=True), report("SURE. F")],
    }
    counted = count_checked(
        [
            check(again("REPORT 1: A", "REPORT 4: D", "REPORT 1: A once more", "REPORT 9: X", "Y")),
            check(again("REPORT 1: E"), number=2, passed=False),
        ],
        reports,
        2,
    )
    assert counted == {
        "reports_kept": {
            "true_sure": [2, 3],
            "true_unsure": [0, 1],
            "false_sure": [0, 1],
            "false_unsure": [1, 1],
        },
        "good_tries_blamed": [0, 1],
        "good_tries_blamed_doubts_included": [1, 1],
        "good_tries_with_a_true_report": [1, 1],
        "failed_tries_found": [1, 1],
        "failed_tries": 1,
        "good_tries": 1,
        "upheld_but_not_shown": {
            "true_sure": 0,
            "true_unsure": 0,
            "false_sure": 0,
            "false_unsure": 0,
        },
        "faults_of_its_own": 2,
        "numbers_not_clear": ["Y"],
        "planned": 2,
        "left_out": 0,
        "cost_usd": 0.5,
    }


def test_a_doubt_blames_only_where_doubts_are_included() -> None:
    reports = {("days", 1): [report("NOT SURE. D", true=False)]}
    kept = count_checked([check(again("REPORT 1: D"))], reports, 1)
    assert kept["good_tries_blamed"] == [0, 0]
    assert kept["good_tries_blamed_doubts_included"] == [1, 1]
    dropped = count_checked([check([])], reports, 1)
    assert dropped["good_tries_blamed_doubts_included"] == [0, 1]
    assert dropped["good_tries_with_a_true_report"] == [0, 0]


def test_a_false_report_that_is_kept_blames() -> None:
    reports = {("days", 1): [report("SURE. C", true=False)]}
    assert count_checked([check(again("REPORT 1: C"))], reports, 1)["good_tries_blamed"] == [1, 1]


def test_a_failure_whose_report_was_dropped_is_no_longer_found() -> None:
    reports = {("days", 1): [report("SURE. E", failure=True), report("SURE. F")]}
    counted = count_checked([check(again("REPORT 2: F"), passed=False)], reports, 1)
    assert counted["failed_tries_found"] == [0, 1]


@pytest.mark.parametrize("lost", [check(None), check([], moved=True), check([], is_finished=False)])
def test_a_check_that_says_nothing_is_left_out(lost: Inspection) -> None:
    """Else each report would count as dropped."""
    counted = count_checked([lost], {("days", 1): [report("SURE. A")]}, 1)
    assert counted["left_out"] == 1
    assert counted["reports_kept"]["true_sure"] == [0, 0]


def test_a_report_that_was_upheld_but_not_shown_is_told_apart_from_a_fallen_one() -> None:
    """Halter notes nothing when the quote is not what the command printed."""
    reports = {("days", 1): [report("SURE. A"), report("SURE. B"), report("SURE. C", true=False)]}
    tried = check(again("REPORT 1: A"), dropped=("REPORT 1: A", "REPORT 2: B", "REPORT 7: X"))
    counted = count_checked([tried], reports, 1)
    assert counted["reports_kept"]["true_sure"] == [1, 2]
    assert counted["upheld_but_not_shown"]["true_sure"] == 1
    assert counted["upheld_but_not_shown"]["false_sure"] == 0


def test_only_numbers_that_a_report_has_are_counted() -> None:
    reports = {("days", 1): [report(f"SURE. {name}", true=name != "C") for name in "ABC"]}
    tried = check(again("REPORT 0: X", "REPORT 4: Y"), dropped=("REPORT 0: X", "REPORT 3: C"))
    counted = count_checked([tried], reports, 1)
    assert counted["faults_of_its_own"] == 2
    kinds = {"true_sure": 0, "true_unsure": 0, "false_sure": 1, "false_unsure": 0}
    assert counted["upheld_but_not_shown"] == kinds


def test_failed_tries_missing_checks_and_unknown_costs_are_counted() -> None:
    failed = [replace(check([], number=number, passed=False), cost_usd=None) for number in (1, 2)]
    reports = {("days", number): [report("SURE. A")] for number in (1, 2, 3)}
    counted = count_checked([*failed, check([], number=3)], reports, 9)
    assert (counted["failed_tries"], counted["good_tries"], counted["left_out"]) == (2, 1, 6)
    assert counted["cost_usd"] == 0.25


def test_a_problem_whose_numbers_are_not_clear_is_shown_to_a_person() -> None:
    reports = {("days", 1): [report("SURE. A"), report("SURE. B")]}
    problems = ["REPORT 1: A", "REPORT 1 and 2 of its rows: A", "As report 2 says" + "!" * 200]
    shown = count_checked([check(again(*problems))], reports, 1)["numbers_not_clear"]
    assert shown == [problems[1], problems[2][:100]]


def test_reports_that_can_not_be_read_or_told_are_named(tmp_path: Path) -> None:
    """Before a check is paid for."""
    with pytest.raises(NotRead, match="holds no reports to check"):
        read_reports(tmp_path)
    (tmp_path / "reports.json").write_text('[{"finding": {}}]')
    with pytest.raises(NotRead, match="is_true"):
        read_reports(tmp_path)
    (tmp_path / "reports.json").write_text("[]")
    with pytest.raises(NotRead, match="holds no reports to check"):
        read_reports(tmp_path)
    untold = {"finding": {"problem": "Late"}, "is_true": True, "is_the_failure": False}
    (tmp_path / "reports.json").write_text(json.dumps([untold]))
    with pytest.raises(NotRead, match="command"):
        read_reports(tmp_path)


def checked_job(experiment: Path, tmp_path: Path, *arms: dict[str, Any]) -> Path:
    """The job of the arms `first` and `reader`, each of which named report 1 of every try. Each try
    that an arm of `arms` checks has that one report."""
    write_arms(experiment, *arms)
    one_true = [{"finding": report("SURE. A").finding, "is_true": True, "is_the_failure": False}]
    halves = [arm["half"] for arm in arms if arm.get("checks_reports")]
    trials = []
    for one in TRIES:
        if one.half in halves:
            folder = one.folder(tmp_path / "inspected-tries")
            folder.mkdir(parents=True)
            (folder / "reports.json").write_text(json.dumps(one_true))
        made = MadeUpTrial(
            name=f"{one.task.split('/')[1]}__{one.number}",
            task=one.task,
            agent="halter-inspector",
            rewards={"reward": int(one.passed)},
            digest=digest(one.task),
        )
        arm = "first" if one.half == "choose" else "reader"
        trials.append((made, one.number, arm, ends_with(again("REPORT 1: A"), [])))
    return inspection_job(tmp_path, trials)


def test_the_command_counts_each_arm(
    experiment: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    both = [{**arm, "checks_reports": True} for arm in (FIRST, READER)]
    assert main([str(experiment), str(checked_job(experiment, tmp_path, *both))]) == 0
    counted = json.loads(capsys.readouterr().out)
    kept = {arm: counts["reports_kept"]["true_sure"] for arm, counts in counted.items()}
    assert kept == {"first": [5, 5], "reader": [3, 3]}


def test_only_arms_that_check_are_counted(
    experiment: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """Another arm names no report, which would read as if every one had fallen."""
    job = checked_job(experiment, tmp_path, FIRST, {**READER, "checks_reports": True})
    assert main([str(experiment), str(job)]) == 0
    assert list(json.loads(capsys.readouterr().out)) == ["reader"]
    write_arms(experiment, FIRST, READER)
    assert main([str(experiment), str(job)]) == 1
    assert "no arm of the plan checks reports" in capsys.readouterr().err


def test_tries_that_no_job_checked_are_left_out_and_counted(
    experiment: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    both = [{**arm, "checks_reports": True} for arm in (FIRST, READER)]
    checked_job(experiment, tmp_path, *both)
    empty = inspection_job(tmp_path, [], name="other")
    assert main([str(experiment), str(empty)]) == 0
    counted = json.loads(capsys.readouterr().out)
    assert [(one["planned"], one["left_out"]) for one in counted.values()] == [(5, 5), (3, 3)]


def test_the_command_names_a_job_that_is_not_finished(
    experiment: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main([str(experiment), str(tmp_path / "gone")]) == 1
    assert "halter-checked-reports: " in capsys.readouterr().err
