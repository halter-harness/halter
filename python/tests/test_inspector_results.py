"""Check that a half is judged, counted and kept, and that the first half chooses the words."""

import json
import shutil
from collections.abc import Sequence
from pathlib import Path

import pytest
from test_finding_judge import verdict
from test_inspections import FOUND, ends_with, inspection_job
from test_inspector_plan import FIRST, JUDGE, SECOND, TRIES, digest, write_arms
from test_inspector_plan import experiment as experiment
from test_job_folder import MadeUpTrial

from halter_harness import inspector_results
from halter_harness.finding_judge import Reply
from halter_harness.inspected_tries import CHOOSE, READ, ChosenTry
from halter_harness.inspections import NotRead
from halter_harness.inspector_plan import CHOSEN_FILE
from halter_harness.inspector_results import main, results

ADDED = "analysis.md"


@pytest.fixture
def repository(experiment: Path, tmp_path: Path) -> Path:
    """The repository after the job of the first half."""
    return after(CHOOSE, experiment, tmp_path)


def after(half: str, experiment: Path, tmp_path: Path, ran: Sequence[ChosenTry] = TRIES) -> Path:
    """The repository after a job of `half` with the tries that `ran`. The arm `first` found no
    failure, and the others all."""
    for one in TRIES:
        folder = one.folder(tmp_path / "inspected-tries")
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "record.jsonl").write_text(
            '{"type": "session_started"}\n{"type": "prompt_started", "text": "Count."}\n'
        )
        (folder / "changes.patch").write_text(f"+work {one.number} of {one.task}\n")
    (tmp_path / "jobs").mkdir(exist_ok=True)
    trials = []
    for one in ran:
        arms = ("first", "second") if half == CHOOSE else ("reader",)
        for arm in arms if one.half == half else ():
            found = [FOUND] if arm != "first" and not one.passed else []
            trial = MadeUpTrial(
                name=f"{one.task.split('/')[1]}__{arm}{one.number}",
                task=one.task,
                agent="halter-inspector",
                rewards={"reward": int(one.passed)},
                digest=digest(one.task),
            )
            trials.append((trial, one.number, arm, ends_with(found, [])))
    inspection_job(tmp_path / "jobs", trials, name=f"{experiment.name}-{half}-1")
    return tmp_path


def judged_folder(repository: Path, experiment: Path) -> Path:
    """Where the experiment's answers and the chosen words are."""
    return repository / "inspected-tries" / f"judged-{experiment.name}"


def right(text: str) -> Reply:
    """A judge that takes every finding for the failure."""
    return Reply(verdict(text.count("Command: ")), 0.5)


def test_the_words_of_the_arm_that_found_most_are_chosen_and_all_is_kept(
    experiment: Path, repository: Path
) -> None:
    counted = results(experiment, CHOOSE, right)
    assert counted["chosen"] == "second"
    assert counted["judge_stopped"] is None
    assert counted["judge_cost_usd"] == 1.5
    assert {arm["arm"] for arm in counted["arms"]} == {"first", "second"}
    assert counted["not_judged"] == []
    assert (judged_folder(repository, experiment) / CHOSEN_FILE).read_text() == "Look twice.\n"
    kept = (repository / "jobs" / f"{experiment.name}-{CHOOSE}-1" / ADDED).read_text()
    assert json.loads(kept.split("```json\n")[1].split("```")[0]) == json.loads(json.dumps(counted))
    answers = kept.split("```json\n")[2].split("```")[0].splitlines()
    assert len(answers) == 3


def test_a_stopped_judge_chooses_nothing_and_the_counts_say_so(
    experiment: Path, repository: Path
) -> None:
    """What was judged before is counted, and the next half keeps the words it had."""
    spent = {"task": "example/days", "number": 1, "question_sha256": "0", "judged": None}
    kept = judged_folder(repository, experiment)
    kept.mkdir()
    answers = kept / "answers-choose.jsonl"
    answers.write_text(json.dumps({**spent, "asked": [], "cost_usd": 5.0}) + "\n")
    counted = results(experiment, CHOOSE, right)
    assert "its cap is $5.00" in counted["judge_stopped"]
    assert "chosen" not in counted
    assert "the judge stopped" in counted["not_chosen"]
    assert not (kept / CHOSEN_FILE).exists()


def test_nothing_is_chosen_when_too_few_tries_of_an_arm_ran(
    experiment: Path, repository: Path
) -> None:
    """As when another job of the half never started."""
    shutil.rmtree(repository / "jobs")
    after(CHOOSE, experiment, repository, [one for one in TRIES if one.task == "example/spans"])
    counted = results(experiment, CHOOSE, right)
    assert counted["not_chosen"] == "too few tries were counted for first, second"
    assert [arm["is_out"] for arm in counted["arms"]] == [None, None]
    assert not (judged_folder(repository, experiment) / CHOSEN_FILE).exists()


def test_a_judge_that_answers_nothing_chooses_nothing(experiment: Path, repository: Path) -> None:
    """Else the first arm would win without a finding looked at."""
    counted = results(experiment, CHOOSE, lambda _: Reply(None, 0.0, "InternalServerError"))
    assert counted["judge_stopped"] is None
    assert counted["not_judged"] == ["example/days 1", "example/spans 1", "example/spans 2"]
    assert "chosen" not in counted
    assert not (judged_folder(repository, experiment) / CHOSEN_FILE).exists()


def test_the_second_half_is_counted_and_chooses_nothing(experiment: Path, repository: Path) -> None:
    after(READ, experiment, repository)
    counted = results(experiment, READ, right)
    assert [arm["found"] for arm in counted["arms"]] == [(1, 1)]
    assert "chosen" not in counted
    assert not (judged_folder(repository, experiment) / CHOSEN_FILE).exists()


def test_a_measurement_without_a_judge_is_refused(experiment: Path, repository: Path) -> None:
    write_arms(experiment, FIRST, SECOND)
    file = experiment / "inspector.toml"
    file.write_text(file.read_text().replace(JUDGE, ""))
    with pytest.raises(NotRead, match="names no judge"):
        results(experiment, CHOOSE, right)


def test_a_half_with_no_job_is_named(experiment: Path, repository: Path) -> None:
    with pytest.raises(NotRead, match="has no job of the half read"):
        results(experiment, READ, right)


@pytest.mark.parametrize(
    ("said", "code"),
    [
        ({}, 0),
        ({"judge_stopped": "at its cap"}, 1),
        ({"not_judged": ["days 1"]}, 1),
        ({"not_chosen": "too few"}, 1),
    ],
)
def test_the_command_prints_the_counts_and_fails_when_something_is_left(
    experiment: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    said: dict[str, object],
    code: int,
) -> None:
    counted = {"half": CHOOSE, "judge_stopped": None, "not_judged": [], **said}
    given: list[object] = []

    def stand_in(*arguments: object) -> dict[str, object]:
        given.extend(arguments)
        return counted

    monkeypatch.setattr(inspector_results, "results", stand_in)
    assert main([str(experiment), "--half", CHOOSE]) == code
    assert json.loads(capsys.readouterr().out) == counted
    assert given == [experiment, CHOOSE]


def test_the_command_says_what_stopped_it(
    experiment: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main([str(experiment), "--half", READ]) == 1
    assert "has no job of the half read" in capsys.readouterr().err
