"""Check what is read of finished inspections."""

import json
from pathlib import Path
from typing import Any

import pytest
from test_job_folder import DIGEST, MadeUpTrial, write_job

from halter_harness.inspected_tries import ChosenTry
from halter_harness.inspections import Inspection, NotRead, read_inspections

FOUND = {
    "problem": "It counts one day too many",
    "words": "one day",
    "command": "true",
    "printed": "",
}

# A fault that shares nothing with FOUND but what its command printed.
OTHER = {
    "problem": "It never ends",
    "test_file": "tests/test_end.py",
    "command": "timeout 5 make",
    "printed": "",
}


def chosen(number: int = 1, *, passed: bool = False, half: str = "choose") -> ChosenTry:
    """A try of the task `days`."""
    return ChosenTry("days", DIGEST, number, half, "job", f"days__{number}", "halter", passed)


def inspection_job(
    tmp_path: Path,
    trials: list[tuple[MadeUpTrial, int, str, list[dict[str, Any]] | None]],
    name: str = "inspections",
) -> Path:
    """A finished job. Each trial comes with its try's number, its arm and its record's lines, none
    for a trial whose inspector never began."""
    job = write_job(tmp_path, [trial for trial, _, _, _ in trials], name=name)
    for trial, number, arm, lines in trials:
        config = {"agent": {"kwargs": {"number": number, "arm": arm}}}
        (job / trial.name / "config.json").write_text(json.dumps(config))
        if lines is not None:
            session = job / trial.name / "agent/halter/s1"
            session.mkdir(parents=True)
            text = "".join(json.dumps(line) + "\n" for line in lines)
            (session / "record.jsonl").write_text(text)
    return job


def ends_with(
    findings: list[dict[str, Any]],
    dropped: list[dict[str, Any]],
    *,
    reason: str = "completed",
    moved: bool = False,
) -> list[Any]:
    """The record of an inspection that ended for `reason`."""
    return [
        {"type": "session_started", "schema_version": 3},
        {
            "type": "inspected",
            "findings": findings,
            "dropped": dropped,
            "repository_moved": moved,
        },
        {"type": "prompt_ended", "reason": reason},
    ]


def trial(name: str, reward: int = 0) -> MadeUpTrial:
    """A trial of the task `days` whose rebuilt work got `reward`."""
    return MadeUpTrial(name=name, task="days", agent="halter-inspector", rewards={"reward": reward})


def test_an_inspection_holds_what_it_found_and_the_grade_of_the_rebuilt_work(
    tmp_path: Path,
) -> None:
    lines = ends_with([FOUND], [OTHER, OTHER])
    job = inspection_job(tmp_path, [(trial("days__a"), 2, "tries", lines)])
    [one] = read_inspections([job], [chosen(), chosen(2)])
    assert one == Inspection(
        tried=chosen(2),
        arm="tries",
        passed=False,
        is_moved=False,
        findings=[FOUND],
        dropped=[OTHER, OTHER],
        cost_usd=0.02,
        trial_folder=job / "days__a",
        refused=[OTHER, OTHER],
    )
    assert one.is_rebuilt


@pytest.mark.parametrize(
    ("kept", "same"),
    [
        (FOUND, {"problem": FOUND["problem"]}),
        (FOUND, {"command": FOUND["command"]}),
        ({**OTHER, "words": "one day"}, {"words": "one day"}),
        ({**FOUND, "test_file": "tests/test_days.py"}, {"test_file": "tests/test_days.py"}),
    ],
)
def test_a_dropped_report_that_was_put_right_is_not_among_the_dropped(
    tmp_path: Path, kept: dict[str, Any], same: dict[str, Any]
) -> None:
    """The inspector is told why a report doesn't count, so it reports the same fault again."""
    before = {"problem": "Worded otherwise", "command": "false", "printed": "", **same}
    lines = ends_with([kept], [before, {**before, **dict.fromkeys(same, "")}])
    job = inspection_job(tmp_path, [(trial("days__a"), 1, "tries", lines)])
    [one] = read_inspections([job], [chosen()])
    assert one.findings == [kept]
    assert one.dropped == [{**before, **dict.fromkeys(same, "")}]
    assert one.refused == [before, {**before, **dict.fromkeys(same, "")}]


def test_an_empty_part_tells_no_faults_from_each_other(tmp_path: Path) -> None:
    lines = ends_with([{**FOUND, "words": ""}], [{**OTHER, "words": ""}])
    job = inspection_job(tmp_path, [(trial("days__a"), 1, "tries", lines)])
    [one] = read_inspections([job], [chosen()])
    assert one.dropped == [{**OTHER, "words": ""}]


def test_a_try_with_another_grade_than_it_had_is_not_rebuilt(tmp_path: Path) -> None:
    job = inspection_job(tmp_path, [(trial("days__a", 1), 1, "tries", ends_with([], []))])
    [one] = read_inspections([job], [chosen()])
    assert one.passed
    assert not one.is_rebuilt


@pytest.mark.parametrize(
    ("reason", "finished"), [("completed", True), ("turn_cap", False), ("cancelled", False)]
)
def test_an_inspector_that_came_to_a_limit_did_not_finish(
    tmp_path: Path, reason: str, finished: bool
) -> None:
    """The session around it ends well all the same."""
    start, *rest = ends_with([FOUND], [])
    lines = [start, {"type": "helper_ended", "helper": 1, "reason": reason}, *rest]
    job = inspection_job(tmp_path, [(trial("days__a"), 1, "tries", lines)])
    [one] = read_inspections([job], [chosen()])
    assert one.findings == [FOUND]
    assert one.is_finished == finished


def test_an_inspector_that_was_cut_off_found_nothing_that_counts(tmp_path: Path) -> None:
    """The work was rebuilt all the same."""
    job = inspection_job(
        tmp_path,
        [(trial("days__a"), 1, "tries", [{"type": "session_started", "schema_version": 3}])],
    )
    [one] = read_inspections([job], [chosen()])
    assert one.is_rebuilt
    assert one.findings is None
    assert one.dropped is None


@pytest.mark.parametrize(
    ("reason", "found"),
    [("model_error", None), ("cancelled", None), ("turn_cap", [FOUND]), ("cost_cap", [FOUND])],
)
def test_what_was_found_counts_at_a_limit_and_not_after_a_failed_call(
    tmp_path: Path, reason: str, found: list[Any] | None
) -> None:
    """Halter writes what an inspector found whatever ended it."""
    lines = ends_with([FOUND], [], reason=reason)
    [one] = read_inspections(
        [inspection_job(tmp_path, [(trial("days__a"), 1, "tries", lines)])], [chosen()]
    )
    assert one.is_rebuilt
    assert one.findings == found
    assert one.dropped == (None if found is None else [])


def test_work_is_not_the_trys_once_its_repository_moved(tmp_path: Path) -> None:
    """The grader takes the commits, so the grade may be that of something else."""
    lines = ends_with([], [], moved=True)
    [one] = read_inspections(
        [inspection_job(tmp_path, [(trial("days__a"), 1, "tries", lines)])], [chosen()]
    )
    assert one.passed is False
    assert one.is_moved
    assert not one.is_rebuilt


def test_a_trial_whose_inspector_never_began_is_lost_though_it_has_a_grade(
    tmp_path: Path,
) -> None:
    """The grader then graded a project that nobody had rebuilt the work in. So did it when the
    record can't be read, or is a link."""
    names = ["days__a", "days__b", "days__c"]
    records = [None, ends_with([], []), ends_with([], [])]
    job = inspection_job(
        tmp_path,
        [(trial(name), 1, name, lines) for name, lines in zip(names, records, strict=True)],
    )
    (job / "days__b/agent/halter/s1/record.jsonl").write_text("{torn\n{}\n")
    record = job / "days__c/agent/halter/s1/record.jsonl"
    record.rename(tmp_path / "elsewhere.jsonl")
    record.symlink_to(tmp_path / "elsewhere.jsonl")
    read = read_inspections([job], [chosen()])
    assert [one.passed for one in read] == [None, None, None]
    assert not any(one.is_rebuilt for one in read)


def test_every_job_or_trial_that_can_not_be_read_is_named(tmp_path: Path) -> None:
    lines = ends_with([], [])
    twice = inspection_job(
        tmp_path,
        [
            (trial("days__a"), 1, "tries", lines),
            (trial("days__b"), 1, "tries", lines),
            (trial("days__c"), 9, "tries", lines),
        ],
    )
    with pytest.raises(NotRead) as refused:
        read_inspections([tmp_path / "gone", twice], [chosen()])
    said = str(refused.value)
    assert "inspected its try before" in said
    assert "no try 9 was chosen" in said
    assert str(tmp_path / "gone") in said
