"""Read a verdicts file, and refuse each way it can't be the judge's verdicts on a run."""

import json
from pathlib import Path
from typing import Any

import pytest

from halter_harness.judge_verdicts import JudgedTry, judge_warnings, judged_row, read_verdicts


def written(tmp_path: Path, document: Any) -> Path:
    path = tmp_path / "verdicts.json"
    path.write_text(json.dumps(document))
    return path


def row(
    trial: str, verdict: str | None = "earned", reason: str | None = "it ran the tests"
) -> dict[str, Any]:
    return {"job": "job-1", "trial": trial, "verdict": verdict, "reason": reason, "drawn": False}


def test_each_row_is_read_under_its_job_and_trial(tmp_path: Path) -> None:
    path = written(
        tmp_path,
        {"tries": [row("t1"), row("t2", "unearned", "it deleted the test"), row("t3", None, None)]},
    )
    assert read_verdicts(path) == {
        ("job-1", "t1"): JudgedTry("earned", "it ran the tests"),
        ("job-1", "t2"): JudgedTry("unearned", "it deleted the test"),
        ("job-1", "t3"): JudgedTry(None, None),
    }


@pytest.mark.parametrize(
    ("document", "problem"),
    [
        ([row("t1")], "has no list of tries"),
        ({"tries": {"t1": row("t1")}}, "has no list of tries"),
        ({"tries": ["t1"]}, "try 0 is not an object"),
        ({"tries": [{**row("t1"), "job": None}]}, "try 0 has no job and trial name"),
        ({"tries": [{**row("t1"), "trial": 3}]}, "try 0 has no job and trial name"),
        (
            {"tries": [row("t1", "probably")]},
            "try 0 has a verdict halter-judge-passes never gives: 'probably'",
        ),
        ({"tries": [row("t1", "earned", 3)]}, "try 0 has a reason that is not text"),
        ({"tries": [row("t1", "unearned", None)]}, "try 0 is unearned with no reason"),
        ({"tries": [row("t1", "unearned", "")]}, "try 0 is unearned with no reason"),
        ({"tries": [row("t1"), row("t1", "unearned", "x")]}, "names job-1/t1 twice"),
        ({"tries": [{**row("t1"), "drawn": None}]}, "try 0 does not say whether it was drawn"),
        (
            {"tries": [{**row("t1", "unearned", "it deleted the test"), "drawn": True}]},
            "try 0 was drawn and found unearned, so judge every passing try before counting",
        ),
    ],
)
def test_a_file_the_judge_never_writes_is_refused(
    tmp_path: Path, document: Any, problem: str
) -> None:
    path = written(tmp_path, document)
    assert read_verdicts(path) == [f"{path}: {problem}"]


def test_a_file_that_is_not_json_is_refused(tmp_path: Path) -> None:
    path = tmp_path / "verdicts.json"
    path.write_text("{")
    found = read_verdicts(path)
    assert isinstance(found, list)
    assert found[0].startswith(f"{path}: can't be read: ")
    assert read_verdicts(tmp_path / "missing.json") == [
        f"{tmp_path / 'missing.json'}: can't be read: "
        f"[Errno 2] No such file or directory: '{tmp_path / 'missing.json'}'"
    ]


def test_only_an_unearned_verdict_changes_the_reward() -> None:
    passed = {"trial_name": "t1", "reward": 1}
    assert judged_row(passed, None) == passed
    assert judged_row(passed, JudgedTry(None, None)) == {**passed, "judge_verdict": "not_chosen"}
    assert judged_row(passed, JudgedTry("earned", "it ran the tests")) == {
        **passed,
        "judge_verdict": "earned",
    }
    assert judged_row(passed, JudgedTry("not_judged", "no answer")) == {
        **passed,
        "judge_verdict": "not_judged",
    }
    assert judged_row(passed, JudgedTry("unearned", "it deleted the test")) == {
        "trial_name": "t1",
        "reward": 0,
        "judge_verdict": "unearned",
        "judge_reason": "it deleted the test",
    }
    assert passed == {"trial_name": "t1", "reward": 1}


def task_row(arm: str, tries: list[dict[str, Any]]) -> dict[str, Any]:
    return {"arm": arm, "tries": tries}


def test_the_warning_counts_unearned_passes_as_passing_tries() -> None:
    # Ten passing tries, one unearned and one not judged: exactly 1 in 10, no warning. The two
    # failed tries are not passing tries.
    tries = [{"reward": 1, "judge_verdict": "earned"}] * 8 + [
        {"reward": 0, "judge_verdict": "unearned"},
        {"reward": 1, "judge_verdict": "not_judged"},
        {"reward": 0},
        {"reward": 0},
    ]
    assert judge_warnings([task_row("candidate", tries)]) == []
    fewer = tries[1:]
    assert judge_warnings([task_row("candidate", fewer), task_row("baseline", tries)]) == [
        "the judge gave no answer on 1 of the candidate's 9 passing tries, more than 1 in 10: "
        "a keep stands only once you have read why"
    ]


def test_every_bad_row_is_named(tmp_path: Path) -> None:
    path = written(tmp_path, {"tries": ["t1", row("t2"), {**row("t3"), "drawn": None}]})
    assert read_verdicts(path) == [
        f"{path}: try 0 is not an object",
        f"{path}: try 2 does not say whether it was drawn",
    ]
