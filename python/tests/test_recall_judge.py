"""Tests for the judge of the recall test's open answers."""

import json
from pathlib import Path
from typing import Any

import pytest
from made_up_model import MadeUpModel, grades

from halter_harness.plain_call import model_in
from halter_harness.recall_judge import Judged, judge, message, read_grades

QUESTION = {"text": "Why was the cache given up?", "right": "It made every start slow."}
GIVEN = {
    ("s0", 0): (QUESTION, {"It was slow", "Nobody knows", "slow starts"}),
    ("s0", 1): (QUESTION, set[str]()),
    ("s1", 0): (QUESTION, {"It was slow", "It was big"}),
}
ALL_GRADES = {
    ("s0", 0, "It was slow"): "right",
    ("s0", 0, "slow starts"): "right",
    ("s0", 0, "Nobody knows"): "wrong",
    ("s1", 0, "It was slow"): "right",
    ("s1", 0, "It was big"): "wrong",
}


class Setup:
    """A judge and its file."""

    def __init__(self, folder: Path, model: MadeUpModel) -> None:
        self.path = folder / "judged.jsonl"
        self.model = model_in(model.profile(folder / "judge.toml"))

    def run(self, cap_usd: float = 9.0) -> Judged:
        held = Judged(self.path, self.lines(), cap_usd)
        judge(self.model, GIVEN, held, {"judge_sha256": "made up"})
        return held

    def lines(self) -> list[dict[str, Any]]:
        if not self.path.exists():
            return []
        return [json.loads(line) for line in self.path.read_text().splitlines()]


@pytest.fixture
def setup(tmp_path: Path, model: MadeUpModel) -> Setup:
    return Setup(tmp_path, model)


def test_each_answer_is_graded_once_beside_the_right_one(setup: Setup, model: MadeUpModel) -> None:
    held = setup.run()
    assert held.grades() == ALL_GRADES
    assert held.cost_usd() == pytest.approx(0.02)
    assert (held.stopped, held.failed) == (None, [])
    assert len(model.asked) == 2, "a question without answers is not asked about"
    for text in model.asked:
        assert "Question: Why was the cache given up?" in text
        assert "Right answer: It made every start slow." in text
    assert {line["judge_sha256"] for line in setup.lines()} == {"made up"}
    assert setup.run().grades() == ALL_GRADES
    assert len(model.asked) == 2


def test_answers_that_the_judge_leaves_out_are_asked_about_again(
    setup: Setup, model: MadeUpModel
) -> None:
    model.says = lambda text: grades(text).split("\n")[0]
    assert setup.run().grades() == ALL_GRADES
    assert len(model.asked) == 3 + 2


def test_a_judge_that_grades_nothing_is_asked_three_times(setup: Setup, model: MadeUpModel) -> None:
    model.says = lambda _: "I would rather not."
    held = setup.run()
    assert held.grades() == {}
    assert held.cost_usd() == pytest.approx(0.06)


def test_a_failed_call_is_named_and_a_later_run_asks_again(
    setup: Setup, model: MadeUpModel
) -> None:
    model.status = 500
    held = setup.run()
    assert held.failed == ["made-up: status 500"] * 2
    assert (held.grades(), len(model.asked)) == ({}, 2), "a failed call is not repeated at once"
    assert [line["failure"] for line in setup.lines()] == held.failed
    model.status = 200
    assert setup.run().grades() == ALL_GRADES


def test_a_judge_stops_at_its_cap_earlier_runs_included(setup: Setup, model: MadeUpModel) -> None:
    model.says = lambda _: "I would rather not."
    setup.run(cap_usd=0.001)
    asked = len(model.asked)
    assert 1 <= asked <= 2
    held = setup.run(cap_usd=0.001)
    assert held.stopped == "the cap of $0.001 is spent, earlier runs included"
    assert len(model.asked) == asked


def test_a_reply_without_a_cost_stops_the_judge(setup: Setup, model: MadeUpModel) -> None:
    model.instead = {"usage": None}
    held = setup.run()
    assert held.stopped == "made-up: a reply without its token counts"
    assert len(model.asked) <= 2, "nothing is asked for again"
    assert setup.lines() == []


def test_a_grade_is_read_by_its_number() -> None:
    text = "**1**: Right\n3. wrong\n4: rightly so\n9: right"
    assert read_grades(text, ["a", "b", "c", "d"]) == {"a": "right", "c": "wrong"}


def test_the_answers_are_numbered_in_the_order_given() -> None:
    assert message(QUESTION, ["one", "two"]).endswith("The answers to grade:\n1. one\n2. two\n")


def test_a_grading_that_is_cut_off_is_paid_for(setup: Setup, model: MadeUpModel) -> None:
    model.instead = {"choices": [{"message": {"content": "1: right"}, "finish_reason": "length"}]}
    held = setup.run()
    assert held.grades() == {}
    assert held.cost_usd() == pytest.approx(0.02)


def test_failed_calls_stop_the_judge(tmp_path: Path, model: MadeUpModel) -> None:
    model.status = 500
    held = Judged(tmp_path / "judged.jsonl", [], 9.0)
    given = {("s0", place): (QUESTION, {"It was big"}) for place in range(60)}
    judge(model_in(model.profile(tmp_path / "judge.toml")), given, held, {})
    assert held.stopped is not None
    assert held.stopped.endswith("the last one with made-up: status 500")
    assert 5 <= len(model.asked) <= 5 + 7, "only those that were under way"


def test_five_failed_calls_are_told_with_the_last_one(tmp_path: Path) -> None:
    held = Judged(tmp_path / "judged.jsonl", [], 9.0)
    held.failed += ["first", "second", "third", "fourth"]
    assert held.may_ask()
    held.failed.append("fifth")
    assert not held.may_ask()
    assert held.stopped == "failed calls: 5, the last one with fifth"


def test_the_cap_is_reached_when_all_of_it_is_spent(tmp_path: Path) -> None:
    spent = [{"cost_usd": 0.75, "grades": {}}, {"cost_usd": 0.25, "grades": {}}]
    assert Judged(tmp_path / "judged.jsonl", spent, 1.01).may_ask()
    assert not Judged(tmp_path / "judged.jsonl", spent, 1.0).may_ask()
