"""Check what is counted of tries whose sessions were carried on."""

import json
from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest
from test_inspections import chosen
from test_inspector_plan import FIRST, TRIES, digest, laid_out, write_arms
from test_inspector_plan import experiment as experiment
from test_job_folder import MadeUpTrial, write_job

from halter_harness.carried_on import CarriedOn, count_arm, main
from halter_harness.carried_on_agent import CARRIED_ON
from halter_harness.reports_to_check import Report

TOLD = {**FIRST, "name": "told", "carries_on": True, "gives_reports": True}
ASKED = {**FIRST, "name": "asked", "carries_on": True}


def report(*, true: bool = True, failure: bool = False) -> Report:
    """A made-up report, whose command prints 3."""
    finding = {"problem": "Late", "words": "in time", "command": "cat days", "printed": "3\n"}
    return Report(finding, true, failure)


def after(
    number: int, *, was: bool, now: bool, reports: list[Report], shown: list[bool | None]
) -> CarriedOn:
    """Try `number` after its session was carried on."""
    return CarriedOn(chosen(number, passed=was), now, reports, shown)


def test_what_was_fixed_and_broken_is_counted() -> None:
    true, false, failure = report(), report(true=False), report(failure=True)
    counted = count_arm(
        [
            after(1, was=False, now=True, reports=[failure, true], shown=[False, True]),
            after(2, was=False, now=False, reports=[failure], shown=[None]),
            after(3, was=False, now=True, reports=[true], shown=[False]),
            after(4, was=True, now=False, reports=[false], shown=[False]),
            after(5, was=True, now=True, reports=[false, false], shown=[True, True]),
            after(6, was=True, now=True, reports=[true], shown=[False]),
        ],
        9,
    )
    assert counted == {
        "passed_before": 3,
        "passed_after": 4,
        "fixed": [2, 3],
        "fixed_when_told": [1, 2],
        "broken": [1, 3],
        "true_reports_no_longer_shown": [3, 4],
        "false_reports_no_longer_shown": [1, 3],
        "planned": 9,
        "left_out": 3,
        "fixed_tries": ["days 1", "days 3"],
        "broken_tries": ["days 4"],
    }


def ended(reason: str = "completed", cost: float | None = 0.5) -> dict[str, Any]:
    """The line that ends a prompt."""
    return {"type": "prompt_ended", "reason": reason, "prompt_totals": {"cost_usd": cost}}


def carried_on_job(
    folder: Path,
    grades: dict[str, dict[tuple[str, int], bool | None]],
    *,
    lines: list[dict[str, Any]] | None = None,
    printed: str | None = "3",
) -> Path:
    """A finished job of the tries in `grades`, by arm, with the grade that each got."""
    trials = []
    for arm, of_arm in grades.items():
        for (task, number), passed in of_arm.items():
            name = f"{task.split('/')[1]}__{number}{arm}"
            made = MadeUpTrial(name=name, task=task, agent=CARRIED_ON, digest=digest(task))
            if passed is None:
                made = replace(made, rewards=None, exception="ApiRateLimitError")
            else:
                made = replace(made, rewards={"reward": int(passed)})
            trials.append((made, number, arm))
    job = write_job(folder, [made for made, _, _ in trials], name="carried-on")
    for made, number, arm in trials:
        config = {"agent": {"kwargs": {"number": number, "arm": arm}}}
        (job / made.name / "config.json").write_text(json.dumps(config))
        session = job / made.name / "agent/halter/s1"
        session.mkdir(parents=True)
        told = [{"type": "assistant_message"}, ended(cost=9.0), ended()] if lines is None else lines
        (session / "record.jsonl").write_text("".join(json.dumps(line) + "\n" for line in told))
        if printed is not None:
            (job / made.name / "agent/printed-after").mkdir()
            (job / made.name / "agent/printed-after/1.txt").write_text(printed)
            (job / made.name / "agent/printed-after/1.status").write_text("0\n")
    return job


@pytest.fixture
def carries_on(experiment: Path, tmp_path: Path) -> Path:
    """An experiment whose two arms carry on the first half's tries, each with one report."""
    write_arms(experiment, TOLD, ASKED)
    one = {"finding": report().finding, "is_true": True, "is_the_failure": True}
    for tried in TRIES:
        folder = tried.folder(tmp_path / "inspected-tries")
        folder.mkdir(parents=True)
        (folder / "reports.json").write_text(json.dumps([one]))
    return experiment


def counts(experiment: Path, job: Path, capsys: pytest.CaptureFixture[str]) -> dict[str, Any]:
    """What the command prints of the job."""
    assert main([str(experiment), str(job)]) == 0
    return json.loads(capsys.readouterr().out)


DAYS_1, DAYS_2, SPANS_1, SPANS_2 = (
    ("example/days", 1),
    ("example/days", 2),
    ("example/spans", 1),
    ("example/spans", 2),
)


def test_the_arms_are_held_against_each_other(
    carries_on: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = carried_on_job(
        tmp_path,
        {
            "told": {DAYS_1: True, DAYS_2: True, SPANS_1: False, SPANS_2: True},
            "asked": {DAYS_1: False, DAYS_2: False, SPANS_1: True},
        },
    )
    counted = counts(carries_on, job, capsys)
    assert counted["only_one_right"] == {"told and asked": [2, 1]}
    told, asked = counted["arms"]["told"], counted["arms"]["asked"]
    assert (told["fixed"], asked["fixed"]) == ([2, 3], [1, 2])
    assert (told["planned"], told["left_out"], asked["left_out"]) == (5, 1, 2)
    assert told["true_reports_no_longer_shown"] == [0, 4]
    assert told["cost_usd"] == 2.0


@pytest.mark.parametrize(
    ("grade", "lines"),
    [
        (None, None),
        (True, []),
        (True, [{"type": "assistant_message"}, ended()]),
        (True, [ended(), {"type": "prompt_started"}]),
        (True, [ended(), ended("model_error")]),
        (True, [ended(), ended("cancelled")]),
    ],
)
def test_a_try_whose_message_got_no_answer_is_left_out(
    carries_on: Path,
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    grade: bool | None,
    lines: list[dict[str, Any]] | None,
) -> None:
    job = carried_on_job(tmp_path, {"told": {DAYS_1: grade}}, lines=lines)
    assert counts(carries_on, job, capsys)["arms"]["told"]["left_out"] == 5


def test_the_cost_is_that_of_every_new_prompt(
    carries_on: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = carried_on_job(tmp_path, {"told": {DAYS_1: None, SPANS_1: True}})
    record = next(job.glob("spans__1*/agent/halter/s1/record.jsonl"))
    record.write_text(json.dumps(ended()) + "\n" + json.dumps(ended(cost=None)) + "\n")
    told = counts(carries_on, job, capsys)["arms"]["told"]
    assert (told["left_out"], told["cost_usd"], told["cost_unknown"]) == (4, 0.5, 1)


def test_a_try_that_was_graded_half_put_back_is_left_out(
    carries_on: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = carried_on_job(tmp_path, {"told": {DAYS_1: True, DAYS_2: True}})
    (next(job.glob("days__1*")) / "agent/printed-after/unfinished").touch()
    assert counts(carries_on, job, capsys)["arms"]["told"]["left_out"] == 4


@pytest.mark.parametrize(("printed", "gone"), [("23\n", [0, 1]), ("4\n", [1, 1]), (None, [0, 0])])
def test_a_report_is_gone_when_its_command_no_longer_prints_what_it_quotes(
    carries_on: Path,
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    printed: str | None,
    gone: list[int],
) -> None:
    job = carried_on_job(tmp_path, {"told": {DAYS_1: True}}, printed=printed)
    told = counts(carries_on, job, capsys)["arms"]["told"]
    assert told["true_reports_no_longer_shown"] == gone


def test_a_plan_that_carries_nothing_on_is_refused(
    experiment: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = carried_on_job(tmp_path, {"first": {DAYS_1: True}})
    assert main([str(experiment), str(job)]) == 1
    assert "carries a session on" in capsys.readouterr().err


def test_an_arm_that_carries_on_gets_its_own_agent(carries_on: Path) -> None:
    jobs = [json.loads(job.path.read_text()) for job in laid_out(carries_on)]
    agents = [agent for job in jobs for agent in job["agents"]]
    assert {agent["import_path"] for agent in agents} == {
        "halter_harness.carried_on_agent:CarriedOnAgent"
    }
    given = {agent["kwargs"]["arm"]: agent["kwargs"]["gives_reports"] for agent in agents}
    assert given == {"told": True, "asked": False}
    assert {agent["kwargs"]["max_seconds"] for agent in agents} == {3600}


def test_tries_without_reports_are_refused_also_where_none_are_given(
    carries_on: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    write_arms(carries_on, ASKED)
    (TRIES[0].folder(tmp_path / "inspected-tries") / "reports.json").unlink()
    assert main([str(carries_on), str(tmp_path)]) == 1
    assert "holds no reports" in capsys.readouterr().err
