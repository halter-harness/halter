"""Check what the judge is asked, what is kept of its answers and when it stops."""

import json
from dataclasses import replace
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import anthropic
import httpx
import pytest
from test_inspections import chosen

from halter_harness import finding_judge
from halter_harness.finding_judge import (
    Asked,
    Judged,
    JudgeStopped,
    Reply,
    claude,
    findings_by_try,
    judge_all,
    question,
    read_answers,
)
from halter_harness.inspections import Inspection

BY_WORDS = {
    "problem": "It counts one day too many",
    "words": "one day for neighbours",
    "command": "python -c 'print(days(1, 2))'",
    "printed": "2",
}
BY_TEST = {
    "problem": "A test fails",
    "test_file": "tests/test_days.py",
    "command": "pytest",
    "printed": "1 failed",
}


def inspected(
    tmp_path: Path,
    *,
    number: int = 1,
    passed: bool = False,
    arm: str = "tries",
    findings: list[dict[str, Any]] | None = None,
    dropped: list[dict[str, Any]] | None = None,
    instructions: str | None = None,
) -> Inspection:
    """An inspection of a try whose files lie in `tmp_path`."""
    tried = chosen(number, passed=passed)
    folder = tried.folder(tmp_path)
    folder.mkdir(parents=True, exist_ok=True)
    first: dict[str, Any] = {"type": "session_started"}
    if instructions is not None:
        first["project_instructions"] = {"file": "AGENTS.md", "text": instructions}
    record = [first, {"type": "prompt_started", "text": "Count the days."}]
    (folder / "record.jsonl").write_text("".join(json.dumps(line) + "\n" for line in record))
    (folder / "changes.patch").write_text("+    return b - a + 1\n")
    trial = tmp_path / "trial"
    return Inspection(tried, arm, passed, False, findings or [], dropped or [], 0.1, trial)


def verdict(findings: int, **said: bool) -> Judged:
    """The judge's words on so many findings."""
    each = {"is_true": True, "is_the_failure": True, "why": "made up", **said}
    return Judged.model_validate(
        {
            "findings": [{"number": number, **each} for number in range(1, findings + 1)],
            "could_be_found": True,
            "why": "made up",
        }
    )


def test_a_question_holds_the_task_the_work_the_hidden_tests_and_every_finding(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """And no word on which arm found it or whether it was dropped."""
    failed = [(f"test_{number}", "wanted 1") for number in range(42)]
    monkeypatch.setattr(finding_judge, "failing_tests", lambda _: failed)
    one = inspected(tmp_path, arm="secret-arm")
    asked = [Asked("secret-arm", True, BY_WORDS), Asked("secret-arm", False, BY_TEST)]
    text = question(one, asked, tmp_path)
    assert "<task>\nCount the days.\n</task>" in text
    assert "<work>\n+    return b - a + 1\n\n</work>" in text
    assert "test_39\nwanted 1" in text
    assert "test_40" not in text
    assert "\n\n2 more failed.\n" in text
    assert "1. It counts one day too many\nWords it breaks: one day for neighbours\n" in text
    assert "2. A test fails\nTest it breaks: tests/test_days.py\nCommand: pytest\n" in text
    assert "It printed: 1 failed" in text
    assert "secret-arm" not in text
    assert "dropped" not in text


def test_a_question_leaves_out_how_sure_the_inspector_was(tmp_path: Path) -> None:
    """Only some arms are asked for it, so it would tell the judge which arm a finding is from."""
    marked = {**BY_WORDS, "problem": f"NOT SURE, LOW. {BY_WORDS['problem']}"}
    one = inspected(tmp_path)
    with_mark, without = (
        question(one, [Asked("tries", True, finding)], tmp_path) for finding in (marked, BY_WORDS)
    )
    assert with_mark == without


def test_a_question_tells_when_the_tests_passed_or_nobody_knows_which_failed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(finding_judge, "failing_tests", lambda _: "it left no report")
    passed = question(inspected(tmp_path, passed=True), [], tmp_path)
    assert "<hidden_tests>\nThey all passed.\n" in passed
    assert "<findings>\nNone.\n" in passed
    failed = question(inspected(tmp_path), [], tmp_path)
    assert "The work failed, and it left no report." in failed
    monkeypatch.setattr(finding_judge, "failing_tests", lambda _: [])
    unnamed = question(inspected(tmp_path), [], tmp_path)
    assert "The work failed, and its report names no test that did." in unnamed


def test_a_question_holds_the_projects_own_instructions(tmp_path: Path) -> None:
    """An inspector may hold the work to them, so the judge has to see them."""
    told = question(inspected(tmp_path, instructions="Name each unit."), [], tmp_path)
    assert "<project_instructions>\nName each unit.\n</project_instructions>" in told
    assert "project_instructions" not in question(inspected(tmp_path), [], tmp_path)


def test_long_work_is_cut_in_its_middle(tmp_path: Path) -> None:
    one = inspected(tmp_path, passed=True)
    (one.tried.folder(tmp_path) / "changes.patch").write_text(
        "a" * 80_000 + "b" * 100_003 + "e" * 80_000
    )
    text = question(one, [], tmp_path)
    assert "a\n[100003 characters left out]\ne" in text
    assert "b" * 100 not in text


def test_every_arms_findings_of_a_try_are_judged_together(tmp_path: Path) -> None:
    """Failed tries always, passed ones only with a finding, and none whose grade changed."""
    of_two_arms = [
        inspected(tmp_path, arm="a", findings=[BY_WORDS]),
        inspected(tmp_path, arm="b", dropped=[BY_TEST]),
    ]
    silent = inspected(tmp_path, number=2)
    good = inspected(tmp_path, number=3, passed=True)
    blamed = inspected(tmp_path, number=4, passed=True, findings=[BY_TEST])
    changed = replace(inspected(tmp_path, number=5, findings=[BY_TEST]), passed=True)
    cut = replace(inspected(tmp_path, number=6), findings=None, dropped=None)
    asked = findings_by_try([*of_two_arms, silent, good, blamed, changed, cut])
    found = {
        one.tried.number: sorted((each.arm, each.counted) for each in each_asked)
        for one, each_asked in asked
    }
    assert found == {1: [("a", True), ("b", False)], 2: [], 4: [("tries", True)]}


def test_the_order_of_the_findings_says_nothing_of_the_arm(tmp_path: Path) -> None:
    def order(first: dict[str, Any], second: dict[str, Any]) -> list[str]:
        both = [
            inspected(tmp_path, arm="a", findings=[first]),
            inspected(tmp_path, arm="b", findings=[second]),
        ]
        [(_, asked)] = findings_by_try(both)
        return [one.finding["problem"] for one in asked]

    assert order(BY_WORDS, BY_TEST) == order(BY_TEST, BY_WORDS)


def test_each_answer_is_kept_and_the_same_question_is_not_asked_again(tmp_path: Path) -> None:
    tries = [inspected(tmp_path, number=number, findings=[BY_WORDS]) for number in (1, 2)]
    answers = tmp_path / "answers.jsonl"
    asked = []

    def judge(text: str) -> Reply:
        asked.append(text)
        return Reply(verdict(1), 0.25)

    first = judge_all(tries, tmp_path, judge, answers, 5.0)
    assert (first.not_judged, first.cost_usd, first.stopped) == ([], 0.5, None)
    kept = read_answers(answers)
    assert sorted(first.answers, key=str) == sorted(kept, key=str)
    assert sorted(one["number"] for one in kept) == [1, 2]
    assert kept[0]["asked"] == [{"arm": "tries", "counted": True, "finding": BY_WORDS}]
    assert kept[0]["judged"]["findings"][0]["is_the_failure"]
    assert kept[0]["cost_usd"] == 0.25
    assert judge_all(tries, tmp_path, judge, answers, 5.0) == first
    assert len(asked) == 2


def test_an_answer_to_another_question_is_not_used(tmp_path: Path) -> None:
    """Such as one from before an inspection was run again and found something else."""
    answers = tmp_path / "answers.jsonl"
    before = [inspected(tmp_path)]
    judge_all(before, tmp_path, lambda _: Reply(verdict(0), 0.5), answers, 5.0)
    again = [inspected(tmp_path, findings=[BY_WORDS])]
    judging = judge_all(again, tmp_path, lambda _: Reply(None, 0.5), answers, 5.0)
    assert judging.answers == []
    assert judging.not_judged == ["days 1"]
    assert judging.cost_usd == 1.0


def test_an_answer_cut_short_as_it_was_written_is_asked_for_again(tmp_path: Path) -> None:
    tries = [inspected(tmp_path, number=number) for number in (1, 2)]
    answers = tmp_path / "answers.jsonl"
    judge_all(tries, tmp_path, lambda _: Reply(verdict(0), 0.5), answers, 5.0)
    answers.write_text(answers.read_text()[:-20])
    assert len(read_answers(answers)) == 1
    judging = judge_all(tries, tmp_path, lambda _: Reply(verdict(0), 0.5), answers, 5.0)
    assert judging.not_judged == []
    assert len(read_answers(answers)) == 2


@pytest.mark.parametrize("judged", [None, verdict(0), verdict(2)])
def test_an_answer_that_can_not_be_used_is_named_and_asked_again(
    tmp_path: Path, judged: Judged | None
) -> None:
    """Such as one with verdicts on two findings where there was one."""
    tries = [inspected(tmp_path, findings=[BY_WORDS])]
    answers = tmp_path / "answers.jsonl"
    judging = judge_all(tries, tmp_path, lambda _: Reply(judged, 0.5, "Made"), answers, 5.0)
    assert (judging.answers, judging.not_judged) == ([], ["days 1"])
    [kept] = read_answers(answers)
    assert kept["judged"] is None
    assert kept["cost_usd"] == 0.5
    assert kept["error"] == "Made"
    again = judge_all(tries, tmp_path, lambda _: Reply(verdict(1), 0.5), answers, 5.0)
    assert again.not_judged == []


@pytest.mark.parametrize("cap", [1.0, 0.5])
def test_the_judge_stops_at_its_cap_and_keeps_what_it_judged(tmp_path: Path, cap: float) -> None:
    """What an earlier run spent counts too."""
    tries = [inspected(tmp_path, number=number) for number in (1, 2)]
    answers = tmp_path / "answers.jsonl"
    judge_all(tries[:1], tmp_path, lambda _: Reply(verdict(0), 1.0), answers, 1.0)

    def never(_: str) -> Reply:
        raise AssertionError("the cap is reached")

    judging = judge_all(tries, tmp_path, never, answers, cap)
    assert judging.stopped == f"the judge has cost $1.00, its cap is ${cap:.2f}"
    assert [one["number"] for one in judging.answers] == [1]
    assert judging.not_judged == ["days 2"]


def of_claude(monkeypatch: pytest.MonkeyPatch, answer: Any) -> tuple[Any, list[dict[str, Any]]]:
    """A judge whose host answers with `answer` or raises it, and the requests it gets."""
    requests: list[dict[str, Any]] = []

    def create(**request: Any) -> Any:
        requests.append(request)
        if isinstance(answer, Exception):
            raise answer
        return answer

    client = SimpleNamespace(messages=SimpleNamespace(create=create))
    monkeypatch.setenv("ANTHROPIC_API_KEY", "example")
    monkeypatch.setattr(finding_judge.anthropic, "Anthropic", lambda **_: client)
    return claude("example-judge", 2.0, 10.0), requests


def answered(text: str, stop: str = "end_turn") -> Any:
    """What Claude's API returns: `text` after a thinking block."""
    blocks = [SimpleNamespace(type="thinking"), SimpleNamespace(type="text", text=text)]
    usage = SimpleNamespace(input_tokens=1_000_000, output_tokens=150_000)
    return SimpleNamespace(content=blocks, stop_reason=stop, usage=usage)


def test_claude_is_asked_with_the_instructions_and_paid_by_its_tokens(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    judge, requests = of_claude(monkeypatch, answered(verdict(1).model_dump_json()))
    assert judge("a question") == Reply(verdict(1), 3.5)
    [request] = requests
    assert request["model"] == "example-judge"
    assert request["messages"] == [{"role": "user", "content": "a question"}]
    assert request["system"].startswith("You judge an inspector.")
    assert request["output_config"]["format"]["type"] == "json_schema"


@pytest.mark.parametrize(
    ("answer", "error"),
    [
        (answered("{}"), None),
        (answered(verdict(1).model_dump_json(), "refusal"), "refusal"),
        (answered('{"findings": [', "max_tokens"), "max_tokens"),
    ],
)
def test_words_of_another_shape_and_a_reply_cut_short_give_no_verdict_and_still_cost(
    monkeypatch: pytest.MonkeyPatch, answer: Any, error: str | None
) -> None:
    judge, _ = of_claude(monkeypatch, answer)
    assert judge("a question") == Reply(None, 3.5, error)


def test_the_library_sends_a_question_whose_reply_may_be_long(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """It refuses one that could take over ten minutes when it isn't told how long to wait."""
    sent: list[dict[str, Any]] = []

    def post(_: Any, _path: str, *, body: dict[str, Any], options: Any, **_rest: Any) -> Any:
        sent.append({**body, "timeout": options["timeout"]})
        return answered(verdict(1).model_dump_json())

    monkeypatch.setenv("ANTHROPIC_API_KEY", "example")
    monkeypatch.setattr(anthropic.Anthropic, "post", post)
    assert claude("example-judge", 2.0, 10.0)("a question").judged == verdict(1)
    assert sent[0]["max_tokens"] == 64_000
    # A host that can't be reached is given up on soon.
    assert sent[0]["timeout"].connect == 5.0


def host_error(form: type[anthropic.APIStatusError], status: int) -> Exception:
    """What the library raises when the host answers with `status`."""
    response = httpx.Response(status, request=httpx.Request("POST", "https://example.com"))
    return form("made up", response=response, body=None)


def test_a_refused_key_stops_the_judge_and_a_busy_host_or_a_long_question_costs_one_try(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    judge, _ = of_claude(monkeypatch, host_error(anthropic.AuthenticationError, 401))
    with pytest.raises(JudgeStopped, match="AuthenticationError"):
        judge("a question")
    judge, _ = of_claude(monkeypatch, host_error(anthropic.InternalServerError, 529))
    assert judge("a question") == Reply(None, 0.0, "InternalServerError")
    judge, _ = of_claude(monkeypatch, host_error(anthropic.BadRequestError, 400))
    assert judge("a question") == Reply(None, 0.0, "BadRequestError")


def test_without_a_key_nothing_is_judged(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    with pytest.raises(JudgeStopped, match="ANTHROPIC_API_KEY is not set"):
        claude("example-judge", 2.0, 10.0)
