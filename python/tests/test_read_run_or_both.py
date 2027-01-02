"""Tests of how the measurement of ways to review judges, counts and decides."""

import json
import re
from dataclasses import asdict
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
from test_inspections import chosen, ends_with, inspection_job
from test_inspections import trial as made_up_trial

from halter_harness import finding_judge
from halter_harness.finding_judge import Judging, Reply
from halter_harness.inspected_tries import ChosenTry, read_tries
from halter_harness.inspections import Inspection, NotRead

HERE = Path(__file__).resolve().parents[2] / "experiments" / "2027-01-02-read-run-or-both"
# Other experiments have a program of this name too, and only one can be imported by it.
_FOUND = spec_from_file_location("measure_read_run_or_both", HERE / "measure.py")
assert _FOUND is not None and _FOUND.loader is not None
measure = module_from_spec(_FOUND)
_FOUND.loader.exec_module(measure)

ORDINARY, RARE, WRONG = "a real fault", "a rare fault", "no fault"
SECOND = "deepseek-flash 26 Dec"
WORKS = 10


def finding(kind: str, said_by: str = "") -> dict[str, Any]:
    """A finding whose words tell the made-up judge what it is."""
    words = {"problem": f"{kind} {said_by}", "words": "one day"}
    return {**words, "command": "cat days.py", "printed": "return b - a + 1"}


class MadeUpJudge:
    """Judges each finding by the words of `finding`, and keeps what it was asked."""

    def __init__(self, silent_on: int = 0) -> None:
        self.asked: list[str] = []
        self.silent_on = silent_on

    def __call__(self, question: str) -> Reply:
        self.asked.append(question)
        if len(self.asked) == self.silent_on:
            return Reply(None, 0.5, "max_tokens")
        listed = question.split("<findings>")[1]
        kinds = re.findall(rf"^(\d+)\. ({ORDINARY}|{RARE}|{WRONG})", listed, re.MULTILINE)
        said = [
            {
                "number": int(number),
                "is_true": kind != WRONG,
                "is_the_failure": kind == ORDINARY and "These failed" in question,
                "in_ordinary_use": kind == ORDINARY,
                "why": "made up",
            }
            for number, kind in kinds
        ]
        judged = {"findings": said, "could_be_found": True, "why": "made up"}
        return Reply(measure.JudgedWork.model_validate(judged), 0.5)


def write_works(folder: Path, works: list[ChosenTry]) -> None:
    """Write the list of `works` and the files of each one."""
    for one in works:
        place = one.folder(folder)
        place.mkdir(parents=True)
        lines = [{"type": "session_started"}, {"type": "prompt_started", "text": "Count days."}]
        (place / "record.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
        (place / "changes.patch").write_text(f"+    return b - a + {one.number}\n")
        if not one.passed:
            (place / "verifier").mkdir()
            tests = [{"name": "test_neighbours", "status": "failed", "message": "2 != 1"}]
            report = {"results": {"tests": tests}}
            (place / "verifier" / "ctrf.json").write_text(json.dumps(report))
    (folder / "tries.json").write_text(json.dumps([asdict(one) for one in works]))


def saved(one: ChosenTry, arm: str, kinds: list[str], cost: float | None = None) -> dict[str, Any]:
    """One entry of the file with what was found before."""
    named = {"task": one.task, "job": one.job, "trial": one.trial}
    found = [finding(kind, arm) for kind in kinds]
    return {**named, "arm": arm, "findings": found, "dropped": [], "cost_usd": cost}


@pytest.fixture
def opus_tries(tmp_path: Path) -> Path:
    """One good work and one failed one. Opus found ten faults in them, and one isn't real."""
    good, failed = chosen(1, passed=True, half="read"), chosen(2, half="read")
    write_works(tmp_path / "tries", [good])
    write_works(tmp_path / "tries" / "failed", [failed])
    found = [
        saved(good, measure.OPUS, [ORDINARY, RARE, RARE, RARE, WRONG]),
        saved(good, SECOND, [WRONG]),
        saved(failed, measure.OPUS, [ORDINARY, RARE, RARE, RARE, RARE]),
    ]
    (tmp_path / "tries" / "saved.json").write_text(json.dumps(found))
    return tmp_path / "tries"


def run(tries: Path, judge: MadeUpJudge, part: str, *jobs: Path) -> tuple[int, dict[str, Any]]:
    """Run the program and read its results, empty when it wrote none."""
    results = tries.parent / "results"
    status = measure.main([part, str(tries), str(results), *map(str, jobs)], judge)
    written = results / f"results-{part}.json"
    return status, json.loads(written.read_text()) if written.exists() else {}


def test_opus_is_offered_when_nine_in_ten_of_its_findings_are_true(opus_tries: Path) -> None:
    judge = MadeUpJudge()
    status, told = run(opus_tries, judge, "opus")
    assert status == 0
    assert (told["findings"], told["true"], told["judge_usd"]) == (10, 9, 1.0)
    assert told["decision"] == "offer Opus as a stronger reviewer"
    assert told["good_work"]["found"] == [["days", 1]] == told["good_work"]["blamed"]
    assert told["good_work"]["named_the_failure"] == []
    assert told["failed_work"]["named_the_failure"] == [["days", 2]]
    assert len(judge.asked) == 2
    assert "They all passed." in judge.asked[0]
    assert "test_neighbours\n2 != 1" in judge.asked[1]
    assert not any(SECOND in question for question in judge.asked)


def test_opus_is_left_to_the_settings_when_more_of_its_findings_are_not_true(
    opus_tries: Path,
) -> None:
    found = json.loads((opus_tries / "saved.json").read_text())
    found[2]["findings"][1] = finding(WRONG)
    (opus_tries / "saved.json").write_text(json.dumps(found))
    _, told = run(opus_tries, MadeUpJudge(), "opus")
    assert told["true"] == 8
    assert told["decision"] == "Opus can only be chosen in the settings"


def test_a_question_without_an_answer_is_asked_again_and_no_other(
    opus_tries: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    status, told = run(opus_tries, MadeUpJudge(silent_on=2), "opus")
    assert status == 1
    assert told == {"missing": ["days 2"], "judge_usd": 1.0}
    assert "NOT FINISHED, 1 missing" in capsys.readouterr().out
    again = MadeUpJudge()
    status, told = run(opus_tries, again, "opus")
    assert status == 0
    assert len(again.asked) == 1
    assert (told["findings"], told["judge_usd"]) == (10, 1.5)


def test_both_halves_of_the_opus_works_share_one_cap(
    opus_tries: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setitem(measure.CAP_USD, "opus", 0.5)
    judge = MadeUpJudge()
    status, _ = run(opus_tries, judge, "opus")
    assert status == 1
    assert len(judge.asked) == 1
    assert "its cap is $0.50" in capsys.readouterr().out


def ways_job(
    tries: Path,
    found: dict[str, dict[int, list[str]]],
    lost: dict[str, list[int]] | None = None,
    again: dict[str, list[int]] | None = None,
) -> Path:
    """A finished job in which every new arm reviewed every work, or only those named in `again`.
    `found` names the kinds of what it found by arm and work, and `lost` the works whose review was
    broken off."""
    trials = []
    for arm in (measure.BOTH, measure.READS, *measure.OF_QWEN.values()):
        for one in read_tries(tries):
            if again is not None and one.number not in again.get(arm, []):
                continue
            kinds = found.get(arm, {}).get(one.number, [])
            broken_off = one.number in (lost or {}).get(arm, [])
            lines = ends_with(
                [finding(kind, arm) for kind in kinds],
                [],
                reason="model_error" if broken_off else "completed",
            )
            made_up = made_up_trial(f"days__{arm}-{one.number}", 1)
            trials.append((made_up, one.number, arm, lines))
    return inspection_job(tries.parent, trials, "inspections" if again is None else "again")


@pytest.fixture
def good_tries(tmp_path: Path) -> Path:
    """Ten good works. Today's way found a real fault in the first two, and then in the first."""
    works = [chosen(number, passed=True, half="read") for number in range(1, WORKS + 1)]
    write_works(tmp_path / "tries", works)
    first, second = measure.TODAY
    found = [saved(one, first, [ORDINARY] if one.number <= 2 else []) for one in works]
    found += [saved(one, second, [ORDINARY] if one.number <= 1 else [], 0.02) for one in works]
    (tmp_path / "tries" / "saved.json").write_text(json.dumps(found))
    return tmp_path / "tries"


def test_the_way_that_finds_more_is_chosen_from_one_question_for_each_work(
    good_tries: Path,
) -> None:
    both = {number: [ORDINARY] for number in range(1, 10)}
    job = ways_job(
        good_tries,
        {
            measure.BOTH: both,
            measure.READS: {1: [ORDINARY, WRONG], 2: [RARE]},
            measure.OF_QWEN[measure.BOTH]: {number: [ORDINARY] for number in range(1, 6)},
        },
    )
    judge = MadeUpJudge()
    status, told = run(good_tries, judge, "ways", job)
    assert status == 0
    assert told["decision"] == measure.BOTH
    assert told["ways"][measure.BOTH] == {
        "works": WORKS,
        "found": 9,
        "found_today": [2, 1],
        "more": 7.5,
        "blamed": 0,
        "times_the_cost": 1.0,
        "passes": True,
    }
    assert told["ways"][measure.READS]["found"] == 1
    assert told["ways"][measure.READS]["blamed"] == 1
    assert told["qwen4_can_review"]
    assert told["todays_two_runs_differ_on"] == 1
    # The other part may use the same folder, and neither takes from the other's cap.
    written = {file.name for file in (good_tries.parent / "results").iterdir()}
    assert written == {"judged-ways.jsonl", "results-ways.json"}
    # Nobody found anything in the tenth work.
    assert len(judge.asked) == 9
    [of_first] = [question for question in judge.asked if "+    return b - a + 1\n" in question]
    assert all(arm in of_first for arm in (*measure.TODAY, measure.BOTH, measure.READS))


def test_todays_way_stays_when_neither_way_passes_and_qwen_is_held_against_it(
    good_tries: Path,
) -> None:
    job = ways_job(good_tries, {measure.BOTH: {number: [ORDINARY] for number in range(1, 8)}})
    _, told = run(good_tries, MadeUpJudge(), "ways", job)
    assert told["decision"] == "today's way stays"
    assert not told["qwen4_can_review"]


@pytest.mark.parametrize(("todays_found", "can_review"), [((3, 1), True), ((3, 2), False)])
def test_qwen_can_review_when_it_finds_half_of_what_deepseek_finds_in_the_same_way(
    good_tries: Path, todays_found: tuple[int, int], can_review: bool
) -> None:
    arms = (*zip(measure.TODAY, todays_found, strict=True), (measure.QWEN_TODAY, 1))
    found = [
        saved(one, arm, [ORDINARY] if one.number <= most else [], 0.02)
        for arm, most in arms
        for one in read_tries(good_tries)
    ]
    (good_tries / "saved.json").write_text(json.dumps(found))
    _, told = run(good_tries, MadeUpJudge(), "ways", ways_job(good_tries, {}))
    assert told["decision"] == "today's way stays"
    assert told["qwen4_can_review"] is can_review


def test_the_judge_of_the_ways_stops_at_its_own_cap(
    good_tries: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setitem(measure.CAP_USD, "ways", 0.0)
    judge = MadeUpJudge()
    assert run(good_tries, judge, "ways", ways_job(good_tries, {}))[0] == 1
    assert judge.asked == []
    assert "its cap is $0.00" in capsys.readouterr().out


@pytest.mark.parametrize(("broken_off", "is_read"), [([10], True), ([9, 10], False)])
def test_nothing_is_asked_when_too_few_works_were_reviewed_to_the_end(
    good_tries: Path, capsys: pytest.CaptureFixture[str], broken_off: list[int], is_read: bool
) -> None:
    lost = {measure.READS: broken_off, measure.OF_QWEN[measure.READS]: [1, 2, 3]}
    judge = MadeUpJudge()
    status, _ = run(good_tries, judge, "ways", ways_job(good_tries, {}, lost))
    assert (status == 0) is is_read
    assert bool(judge.asked) is is_read
    assert ("only 8 of 10 works" in capsys.readouterr().err) is not is_read


def test_a_review_that_was_broken_off_can_be_run_again_in_another_job(good_tries: Path) -> None:
    lost = {measure.READS: [1, 9, 10]}
    first = ways_job(good_tries, {measure.READS: {9: [WRONG]}}, lost)
    again = ways_job(good_tries, {measure.READS: {1: [ORDINARY]}}, again=lost)
    status, told = run(good_tries, MadeUpJudge(), "ways", first, again)
    assert status == 0
    assert told["ways"][measure.READS]["works"] == WORKS
    assert told["ways"][measure.READS]["found"] == 1
    assert told["ways"][measure.READS]["blamed"] == 0


def test_a_work_that_one_arm_reviewed_to_the_end_twice_is_refused(
    good_tries: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    jobs = ways_job(good_tries, {}), ways_job(good_tries, {}, again={measure.BOTH: [4]})
    judge = MadeUpJudge()
    assert run(good_tries, judge, "ways", *jobs) == (1, {})
    assert judge.asked == []
    assert f"{measure.BOTH} reviewed days 4 twice" in capsys.readouterr().err


def test_a_torn_last_line_of_a_reviewer_is_passed_over_and_a_damaged_record_costs_nothing(
    good_tries: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = ways_job(good_tries, {})
    helper = job / f"days__{measure.READS}-3" / "agent/halter/s1/helpers/1"
    helper.mkdir(parents=True)
    ran = {"type": "tool_call_started", "name": "shell", "input": {"command": "pytest"}}
    (helper / "record.jsonl").write_text(json.dumps(ran) + '\n{"type": "tool_')
    _, told = run(good_tries, MadeUpJudge(), "ways", job)
    assert told["ran_the_work"] == {
        measure.BOTH: 0,
        measure.READS: 1,
        **dict.fromkeys(measure.OF_QWEN.values(), 0),
    }
    (helper / "record.jsonl").write_text('{"type": "tool_\n' + json.dumps(ran) + "\n")
    judge = MadeUpJudge()
    assert run(good_tries, judge, "ways", job)[0] == 1
    assert judge.asked == []
    assert "line 1 is not JSON" in capsys.readouterr().err


def test_a_record_that_links_out_of_its_job_is_not_followed(tmp_path: Path) -> None:
    helper = tmp_path / "trial/agent/halter/s1/helpers/1"
    helper.mkdir(parents=True)
    (tmp_path / "elsewhere.jsonl").write_text("{}\n")
    (helper / "record.jsonl").symlink_to(tmp_path / "elsewhere.jsonl")
    one = Inspection(chosen(), "reads", False, False, [], [], 0.1, tmp_path / "trial")
    with pytest.raises(NotRead, match="links outside the trial's folder"):
        measure.ran_the_work(one)


def test_qwen_is_compared_on_shared_works_and_not_at_all_on_too_few() -> None:
    deepseek = {"works": list(range(20)), "found": list(range(12))}
    qwen = {"works": list(range(2, 20)), "found": [2, 3, 4, 5, 6]}
    assert measure.qwen_can_review(qwen, [deepseek], 20)
    assert not measure.qwen_can_review({**qwen, "found": [2, 3, 4, 5]}, [deepseek], 20)
    # What Qwen found in a work that the other didn't review says nothing of the two.
    fewer, lucky = {**deepseek, "works": list(range(19))}, {**qwen, "found": [2, 3, 4, 5, 19]}
    assert not measure.qwen_can_review(lucky, [fewer], 18)
    assert measure.qwen_can_review({**qwen, "works": list(range(3, 20))}, [deepseek], 20) is None


def arm_counts(found: int, blamed: int = 0, cost: float | None = 0.1) -> dict[str, Any]:
    """The counts of an arm that reviewed twenty works."""
    works = [("days", number) for number in range(20)]
    return {"works": works, "found": works[:found], "blamed": works[:blamed], "cost_usd": cost}


@pytest.mark.parametrize(
    ("way", "passes"),
    [
        (arm_counts(10, 5, 0.2), True),
        (arm_counts(9, 5, 0.2), False),
        (arm_counts(10, 6, 0.2), False),
        (arm_counts(10, 5, 0.21), False),
    ],
)
def test_a_way_passes_only_when_it_meets_every_mark(way: dict[str, Any], passes: bool) -> None:
    today = [arm_counts(2, cost=None), arm_counts(4)]
    assert measure.compared(way, today)["passes"] is passes


def test_ways_are_compared_only_on_works_that_all_of_them_reviewed() -> None:
    way, today = arm_counts(10), arm_counts(4)
    today["works"] = today["works"][3:]
    told = measure.compared(way, [today])
    assert (told["works"], told["found"], told["found_today"]) == (17, 7, [1])


@pytest.mark.parametrize(
    ("both", "reads", "way"),
    [
        (None, None, None),
        (8, None, measure.BOTH),
        (None, 8, measure.READS),
        (8, 11.5, measure.BOTH),
        (8, 12, measure.READS),
    ],
)
def test_reading_alone_has_to_lead_to_be_taken_over_reading_and_running(
    both: float | None, reads: float | None, way: str | None
) -> None:
    ways = {
        name: {"passes": more is not None, "more": more or 0}
        for name, more in ((measure.BOTH, both), (measure.READS, reads))
    }
    assert measure.chosen_way(ways) == way


def test_a_work_without_an_answer_counts_for_no_arm_and_a_dropped_report_for_none() -> None:
    good = [chosen(number, passed=True) for number in (1, 2)]
    found = [Inspection(one, "reads", True, False, [], [], 0.1, Path()) for one in good]
    asked = [{"arm": "reads", "counted": False}, {"arm": "other", "counted": True}]
    said = {"is_true": True, "is_the_failure": False, "in_ordinary_use": True}
    judged = {"findings": [{"number": number, **said} for number in (1, 2)]}
    answer = {"task": "days", "number": 1, "asked": asked, "judged": judged}
    told = measure.count_arm("reads", found, Judging([answer], ["days 2"], 0.0, None))
    assert told["works"] == [("days", 1)]
    assert (told["findings"], told["found"]) == (0, [])


def test_a_finding_that_is_not_true_finds_nothing_and_other_work_than_the_graded_is_left_out() -> (
    None
):
    """The judge may call a fault one of ordinary use and still say that it isn't there."""
    rebuilt = Inspection(chosen(1, passed=True), "reads", True, False, [], [], 0.1, Path())
    other = Inspection(chosen(2, passed=True), "reads", False, False, [], [], 0.1, Path())
    said = {"number": 1, "is_true": False, "is_the_failure": False, "in_ordinary_use": True}
    asked = [{"arm": "reads", "counted": True}]
    answer = {"task": "days", "number": 1, "asked": asked, "judged": {"findings": [said]}}
    told = measure.count_arm("reads", [rebuilt, other], Judging([answer], [], 0.0, None))
    assert told["works"] == [("days", 1)]
    assert (told["found"], told["blamed"]) == ([], [("days", 1)])


@pytest.mark.parametrize(
    ("command", "ran"),
    [
        ("cd /app && git diff main | head -50; sed -n '1,20p' a.py 2>/dev/null", False),
        ('grep -n "one|two; three" -r src || true', False),
        ("# look first\nfor f in a b; do cat $f; done", False),
        ("if [ -f a.py ]; then cat a.py; fi", False),
        ("cat a.py && pytest -q", True),
        ("cat a.py # the whole file\npytest -q", True),
        ("for f in a b; do python $f; done", True),
        ("echo $(node -e 'f()')", True),
        ("python - <<'PY'\nprint(\"it's\")\nPY", True),
        ("cat 'never closed", True),
        ("grep -n foo \\\n  src/a.py", False),
        ("grep -rl x . | xargs -n 1 grep y", False),
        ("LC_ALL=C sort a | while read f; do { cat $f; }; done", False),
        ("grep -n '`days`' README.md", False),
        ("grep -rn 'system(' src", False),
        ("find . -name '*.py' -exec grep -n x {} +", False),
        ("find . -name '*.py' -exec python {} +", True),
        ("grep -rl x . | xargs python", True),
        ('echo "$(python a.py)"', True),
        ("echo `python a.py`", True),
        ("awk 'BEGIN { system(\"./run\") }'", True),
    ],
)
def test_a_review_ran_the_work_when_a_command_does_more_than_show(
    tmp_path: Path, command: str, ran: bool
) -> None:
    helper = tmp_path / "agent/halter/s1/helpers/1"
    helper.mkdir(parents=True)
    calls = [
        {"type": "tool_call_started", "name": "shell", "input": {"command": "ls"}},
        {"type": "tool_call_finished"},
        {"type": "tool_call_started", "name": "shell", "input": {"command": command}},
        {"type": "tool_call_started", "name": "report_finding", "input": {"command": "pytest"}},
    ]
    (helper / "record.jsonl").write_text("".join(json.dumps(call) + "\n" for call in calls))
    one = Inspection(chosen(), "reads", False, False, [], [], 0.1, tmp_path)
    assert measure.ran_the_work(one) is ran


def test_claude_is_told_to_say_what_a_person_would_meet_in_ordinary_use(
    opus_tries: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    requests: list[dict[str, Any]] = []
    made_up = MadeUpJudge()

    def create(**request: Any) -> Any:
        requests.append(request)
        judged = made_up(request["messages"][0]["content"]).judged
        assert judged is not None
        text = SimpleNamespace(type="text", text=judged.model_dump_json())
        usage = SimpleNamespace(input_tokens=100_000, output_tokens=10_000)
        return SimpleNamespace(content=[text], stop_reason="end_turn", usage=usage)

    client = SimpleNamespace(messages=SimpleNamespace(create=create))
    monkeypatch.setenv("ANTHROPIC_API_KEY", "example")
    monkeypatch.setattr(finding_judge.anthropic, "Anthropic", lambda **_: client)
    results = opus_tries.parent / "results"
    assert measure.main(["opus", str(opus_tries), str(results)]) == 0
    told = json.loads((results / "results-opus.json").read_text())
    assert told["true"] == 9
    assert told["judge_usd"] == pytest.approx(0.6)
    assert all(request["model"] == "claude-sonnet-5-6" for request in requests)
    assert all("`in_ordinary_use`" in request["system"] for request in requests)
    schema = json.dumps(requests[0]["output_config"]["format"]["schema"])
    assert "in_ordinary_use" in schema


def test_nothing_is_written_without_a_key(
    opus_tries: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.delenv("ANTHROPIC_API_KEY", raising=False)
    results = opus_tries.parent / "results"
    assert measure.main(["opus", str(opus_tries), str(results)]) == 1
    assert "ANTHROPIC_API_KEY is not set" in capsys.readouterr().err
    assert not results.exists()
