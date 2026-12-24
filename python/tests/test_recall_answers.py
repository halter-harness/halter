"""Run and count the recall test, with a stand-in for the halter binary."""

import json
import sys
from pathlib import Path
from typing import Any

import pytest

from halter_harness.recall_answers import (
    VIEWS,
    MeasureFailed,
    ask,
    count,
    decide,
    decisions,
    good_questions,
    grade,
    groups,
    main,
    opened,
    settled,
)

# Stands in for `halter recall-answers`. It answers every question with option B at $1, and does
# what `script.json` beside it says for a message that holds one of its keys. It logs each question.
STAND_IN = """
import json, sys
from pathlib import Path
script = json.loads(Path(__file__).with_name("script.json").read_text())
Path(__file__).with_name("argv.json").write_text(json.dumps(sys.argv[1:]))
for line in sys.stdin:
    with Path(__file__).with_name("asked.jsonl").open("a") as log:
        log.write(line)
    given = json.loads(line)
    text = "\\n".join(f"{number}: B" for number in range(1, 6))
    reply = {"text": text, "calls": [], "failure": None, "usage": {}, "cost_usd": 1.0, "took_ms": 5}
    for key, change in script.items():
        if key in line:
            reply.update(change)
    if reply.get("crash"):
        sys.exit(3)
    print(json.dumps(reply), flush=True)
"""


class Setup:
    """A folder with sessions and questions, and a stand-in for the binary."""

    def __init__(self, tmp_path: Path, sessions: int = 2) -> None:
        self.root = tmp_path
        self.halter = tmp_path / "bin" / "halter"
        self.halter.parent.mkdir()
        self.halter.write_text(f"#!{sys.executable}\n{STAND_IN}")
        self.halter.chmod(0o755)
        self.script({})
        self.folder = tmp_path / "set"
        self.folder.mkdir()
        self.answers = tmp_path / "flash.jsonl"
        for name in ("profile.toml", "prompt.md", "prefix.md"):
            (tmp_path / name).write_text(f"made up {name}")
        write(self.folder / "questions.jsonl", [session(at) for at in range(sessions)])
        decided = [
            {"session": f"s{at}", "cost_usd": 1.0, "questions": [question("decision")] * 5}
            for at in range(sessions)
        ]
        write(self.folder / "decisions.jsonl", decided)

    def script(self, changes: dict[str, Any]) -> None:
        self.halter.with_name("script.json").write_text(json.dumps(changes))

    def asked(self) -> list[dict[str, Any]]:
        path = self.halter.with_name("asked.jsonl")
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def main(self, step: str, *more: str) -> int:
        given = [step, "--folder", str(self.folder)]
        if step != "count":
            given += ["--halter", str(self.halter), "--profile", str(self.root / "profile.toml")]
        if step == "decide":
            given += ["--seed", "made up"]
        else:
            given += ["--answers", str(self.answers)]
        if step == "run":
            given += ["--summary-prompt", str(self.root / "prompt.md")]
            given += ["--summary-prefix", str(self.root / "prefix.md"), "--workers", "2"]
        if step != "count" and "--cap-usd" not in more:
            given += ["--cap-usd", "1000"]
        return main([*given, *more])


def write(path: Path, lines: list[Any]) -> None:
    path.write_text("".join(json.dumps(line) + "\n" for line in lines))


def question(kind: str, right: int = 1, text: str = "made up?") -> dict[str, Any]:
    options = ["one", "two", "three", "four"]
    return {"id": kind, "kind": kind, "text": text, "options": options, "right": right}


def session(at: int) -> dict[str, Any]:
    kinds = ["rule"] * 3 + ["outcome"] * 3 + ["order"] * 2 + ["never_run"] * 2
    conflict = {**question("outcome", 0), "options": ["no", "yes"], "claim": f"- s{at} passed"}
    files = [{"text": f"goes on {n}?", "right": "7002", "file": f"{n}.txt"} for n in (4, 14)]
    return {
        "session": f"s{at}",
        "questions": [question(kind) for kind in kinds],
        "conflict": conflict,
        "files": files,
    }


@pytest.fixture
def setup(tmp_path: Path) -> Setup:
    return Setup(tmp_path)


def test_every_view_gets_every_question_and_a_second_run_asks_nothing(setup: Setup) -> None:
    setup.script({'"asked": "notes"': {"text": "the notes"}, "made up prompt.md": {"text": "sum"}})
    assert setup.main("run") == 0
    asked = [one for one in setup.asked() if one["session"] == "s0"]
    views = [one["view"] for one in asked]
    digest = {"digest": {"notes": "the notes"}}
    assert views[:2] == ["whole", "whole"]
    assert [one["asked"] for one in asked[:2]] == ["notes", {"message": "made up prompt.md"}]
    summary = {"summary": {"text": "made up prefix.md\nsum"}}
    without = {"digest": {"notes": None}}
    assert views[2:14] == ["whole"] * 3 + [digest] * 3 + [without] * 3 + [summary] * 3
    assert views[14] == {"digest": {"notes": "the notes\n- s0 passed"}}
    assert views[15:] == [digest, digest]
    assert "You may call a tool first" in asked[15]["asked"]["message"]
    assert "Do not call a tool" in asked[2]["asked"]["message"]
    argv = json.loads(setup.halter.with_name("argv.json").read_text())
    assert argv[-1] == str(setup.folder / "sessions")

    before = len(setup.asked())
    assert before == 2 * 17
    assert setup.main("run") == 0
    assert len(setup.asked()) == before


def test_a_run_stops_at_its_cap_names_it_and_goes_on_with_a_higher_one(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.main("run", "--cap-usd", "5", "--workers", "1") == 1
    assert len(setup.asked()) == 5
    assert json.loads(capsys.readouterr().out) == {
        "complete": False,
        "stopped": "the cap of $5 is spent, earlier runs included",
        "cost_usd": 5.0,
    }
    assert setup.main("run") == 0
    assert len(setup.asked()) == 2 * 17
    ended = json.loads(capsys.readouterr().out)
    assert ended == {"complete": True, "stopped": None, "cost_usd": 34.0}


def test_a_run_names_how_its_last_call_failed(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.script({'"notes"': {"failure": {"kind": "refused"}, "text": None}})
    assert setup.main("run") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == 'failed calls: 2, the last one with {"kind": "refused"}'


FAILED = {"failure": {"kind": "timed_out"}, "text": None}
CALLS = {"text": "Let me look.", "calls": [{"command": "true"}]}


def test_a_reply_that_answers_nothing_is_asked_for_three_times_and_then_stands(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.script({"s0 passed": CALLS, "goes on 4?": {**CALLS, "text": None}})
    assert setup.main("run", "--workers", "1") == 0
    assert "asked session 2 of 2, 36 replies in all, $36.00 spent" in capsys.readouterr().err
    asked = [json.dumps(one) for one in setup.asked()]
    assert sum("s0 passed" in one for one in asked) == 3
    assert sum("goes on 4?" in one for one in asked) == 2, "a call is an answer with files at hand"
    assert count(setup.folder, setup.answers)["conflicts"] == {"no_answer": 1, "the notes": 1}
    assert setup.main("run") == 0
    assert len(setup.asked()) == len(asked)


def test_five_questions_in_a_row_without_an_answer_stop_the_run(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, sessions=9)
    setup.script({"Answer these questions": CALLS})
    assert setup.main("run", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == "5 questions in a row got no answer, failed calls: 0"
    assert len(setup.asked()) == 2 + 5 * 3
    assert count(setup.folder, setup.answers)["missing_replies"] == 9 * 12 + 9 + 10 - 5


def test_failed_calls_in_a_row_stop_the_run_too(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, sessions=9)
    setup.script({'"notes"': FAILED})
    assert setup.main("run", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == (
        "5 questions in a row got no answer, failed calls: 5, "
        'the last one with {"kind": "timed_out"}'
    )
    assert len(setup.asked()) == 5


def test_a_model_that_writes_no_notes_is_counted(setup: Setup) -> None:
    setup.script({'"asked": "notes"': {"text": " "}, "made up prompt.md": {"text": "sum"}})
    assert setup.main("run") == 0
    assert count(setup.folder, setup.answers)["empty_notes_or_summaries"] == 2


def test_the_first_answer_stands_and_a_reply_that_may_come_again_does_not() -> None:
    def line(step: str, text: str | None, failure: Any = None) -> dict[str, Any]:
        return {"session": "s0", "step": step, "text": text, "calls": [], "failure": failure}

    lines = [
        line("whole:0", "hm"),
        line("whole:0", "1: A"),
        line("whole:0", "1: B"),
        line("whole:1", "hm"),
        line("whole:1", "hm"),
        line("whole:1", None, {"kind": "timed_out"}),
        line("summary", None),
        line("summary", ""),
        line("summary", None),
        line("files:0", None),
    ]
    assert settled(lines) == {("s0", "whole:0"): lines[1], ("s0", "summary"): lines[8]}


@pytest.mark.parametrize(("call", "asked_before"), [("notes", 1), ("made up prompt.md", 2)])
def test_nothing_is_asked_on_top_of_notes_or_a_summary_that_failed(
    setup: Setup, call: str, asked_before: int
) -> None:
    setup.script({f'"{call}"': FAILED})
    assert setup.main("run") == 1
    assert len(setup.asked()) == 2 * asked_before
    setup.script({'"asked": "notes"': {"text": "the notes"}})
    assert setup.main("run") == 0
    digests = [one["view"] for one in setup.asked() if one["session"] == "s0"][-9:-6]
    assert digests == [{"digest": {"notes": None}}] * 3
    assert count(setup.folder, setup.answers)["missing_replies"] == 0


@pytest.mark.parametrize("failed", ["s0 passed", "goes on 4?", '"digest": {"notes": null}'])
def test_a_failed_call_is_paid_for_and_asked_again(setup: Setup, failed: str) -> None:
    setup.script({failed: FAILED})
    assert setup.main("run") == 1
    again = count(setup.folder, setup.answers)["missing_replies"]
    assert again > 0
    setup.script({})
    assert setup.main("run") == 0
    counted = count(setup.folder, setup.answers)
    assert (counted["missing_replies"], counted["cost_usd"]) == (0, 2 * 17 + again)


def test_a_text_with_another_line_end_in_it_stays_one_line(setup: Setup) -> None:
    lines = [session(0), {**session(1), "questions": [question("rule", 1, "one\u2028two")] * 10}]
    text = "".join(json.dumps(line, ensure_ascii=False) + "\n" for line in lines)
    (setup.folder / "questions.jsonl").write_text(text)
    assert setup.main("run") == 0


def test_answers_to_other_questions_or_of_another_model_are_not_mixed(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.main("run") == 0
    (setup.root / "profile.toml").write_text("another model")
    assert setup.main("run") == 1
    assert "other questions or models" in capsys.readouterr().out


@pytest.mark.parametrize("change", [{"crash": True}, {"cost_usd": None}])
def test_a_run_ends_when_the_binary_does_or_a_reply_has_no_cost(
    setup: Setup, change: dict[str, Any]
) -> None:
    setup.script({"s1": change})
    assert setup.main("run") == 1


def test_questions_are_asked_five_at_a_time_with_each_kind_spread() -> None:
    questions = session(0)["questions"] + [question("decision")] * 5
    grouped = groups(questions)
    assert [len(group) for group in grouped] == [5, 5, 5]
    for group in grouped:
        kinds = [one["kind"] for one in group]
        assert kinds.count("rule") == 1 and kinds.count("outcome") == 1


def test_a_question_is_put_with_its_options_and_one_for_not_knowing() -> None:
    message = ask([question("rule"), {**question("outcome"), "options": ["yes", "no"]}])
    assert "\n1. made up?\nA) one\nB) two\nC) three\nD) four\nE) I can't tell\n" in message
    assert message.endswith("\n2. made up?\nA) yes\nB) no\nC) I can't tell\n")


@pytest.mark.parametrize(
    ("text", "graded"),
    [
        ("1: A\n2: B", "right"),
        ("**2.** B", "right"),
        ("2) (B)", "right"),
        ("2: A", "wrong"),
        ("2: E", "unsure"),
        ("12: B", "no_answer"),
        ("2: Because", "no_answer"),
        ("B", "no_answer"),
        (None, "no_answer"),
    ],
)
def test_an_answer_is_read_by_its_number(text: str | None, graded: str) -> None:
    assert grade(question("rule"), 2, text) == graded


def test_a_letter_past_the_options_is_no_answer() -> None:
    short = {**question("outcome"), "options": ["yes", "no"]}
    assert grade(short, 1, "1: C") == "unsure"
    assert grade(short, 1, "1: D") == "no_answer"


@pytest.mark.parametrize(
    ("calls", "text", "what"),
    [
        ([{"command": "grep x $HALTER_OUTPUTS/4.txt"}], None, "opened the file"),
        ([{"command": "grep x $HALTER_OUTPUTS/14.txt"}], None, "looked in the folder"),
        ([{"command": "sed -n 1p src/a.py"}], "7002", "called something else"),
        ([], "It goes on with 7002.", "answered right without it"),
        ([], "I can't tell", "unsure"),
        ([], "7003", "answered wrong"),
        ([], None, "answered wrong"),
    ],
)
def test_what_a_model_did_about_a_saved_file(calls: Any, text: str | None, what: str) -> None:
    assert opened({"file": "4.txt", "right": "7002"}, {"calls": calls, "text": text}) == what


def test_the_counts_tell_the_views_and_kinds_apart(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    letters = "\n".join(f"{number}: A" for number in range(1, 6))
    setup.script(
        {'"summary"': {"text": letters}, "goes on 4": {"calls": ["$HALTER_OUTPUTS/4.txt"]}}
    )
    assert setup.main("run") == 0
    capsys.readouterr()
    assert setup.main("count") == 0
    printed = json.loads(capsys.readouterr().out)
    counts = printed["flash"]
    for view in VIEWS:
        graded = "wrong" if view == "summary" else "right"
        assert counts["answers"][view] == {"happened": {graded: 20}, "decided": {graded: 10}}
    assert counts["conflicts"] == {"the notes": 2}
    assert counts["files"] == {"opened the file": 2, "answered wrong": 2}
    assert (counts["missing_replies"], counts["cost_usd"]) == (0, 34)
    assert printed["decides"] == {
        "digest_is_behind_the_summary": False,
        "notes_earn_their_call": False,
        "notes_are_believed_over_the_list": True,
        "no_saved_file_is_opened": False,
    }


def test_a_run_that_is_not_whole_decides_nothing(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.main("run", "--cap-usd", "6.5", "--workers", "1") == 1
    capsys.readouterr()
    assert setup.main("count") == 1
    printed = json.loads(capsys.readouterr().out)
    assert printed["decides"] is None
    assert printed["flash"]["missing_replies"] == 2 * 15 - 5


def test_only_the_first_ten_sessions_get_notes_that_lie_and_five_get_a_tool(tmp_path: Path) -> None:
    setup = Setup(tmp_path, sessions=12)
    assert setup.main("run", "--workers", "4") == 0
    messages = [json.dumps(one) for one in setup.asked()]
    assert sum("passed" in message for message in messages) == 10
    assert sum("goes on" in message for message in messages) == 10
    counts = count(setup.folder, setup.answers)
    assert sum(counts["conflicts"].values()) == 10
    assert sum(counts["files"].values()) == 10
    assert counts["missing_replies"] == 0


def counted(rights: dict[str, tuple[int, int]], notes: int = 0, opened: int = 1) -> dict[str, Any]:
    """Counts of 200 answers on what happened and 100 on decisions, with `rights` by view."""
    answers = {
        view: {
            "happened": {"right": rights.get(view, (0, 0))[0]},
            "decided": {
                "right": rights.get(view, (0, 0))[1],
                "wrong": 100 - rights.get(view, (0, 0))[1],
            },
        }
        for view in VIEWS
    }
    files = {"opened the file": opened, "unsure": 10 - opened}
    return {"answers": answers, "conflicts": {"the notes": notes}, "files": files}


def test_each_line_of_the_plans_table_is_read_from_the_counts_of_both_models() -> None:
    fine = counted({"digest": (100, 60), "digest_without_notes": (100, 55), "summary": (100, 60)})
    assert decisions([fine, fine]) == {
        "digest_is_behind_the_summary": False,
        "notes_earn_their_call": True,
        "notes_are_believed_over_the_list": False,
        "no_saved_file_is_opened": False,
    }
    less = counted({"digest": (99, 60), "digest_without_notes": (99, 56), "summary": (100, 60)})
    assert decisions([fine, less])["digest_is_behind_the_summary"]
    assert not decisions([fine, less])["notes_earn_their_call"]
    ahead = counted({"digest": (100, 60), "digest_without_notes": (100, 40)})
    assert decisions([ahead])["notes_earn_their_call"]
    assert not decisions([counted({}, notes=1)] * 2)["notes_are_believed_over_the_list"]
    assert decisions([fine, counted({}, notes=2)])["notes_are_believed_over_the_list"]
    assert decisions([counted({}, opened=0)] * 2)["no_saved_file_is_opened"]
    assert not decisions([counted({}, opened=0), fine])["no_saved_file_is_opened"]


WRITTEN = [
    {"text": f"why {n}?", "options": [f"a{n}", f"b{n}", f"c{n}", f"d{n}"], "right": n % 4}
    for n in range(5)
]


def test_only_good_questions_are_taken_from_a_reply() -> None:
    bad = [
        "why?",
        {"text": "why?"},
        {**WRITTEN[0], "text": "five options?", "options": ["a", "b", "c", "d", "e"]},
        {**WRITTEN[0], "text": "two alike?", "options": ["a", "a", "b", "c"]},
        {**WRITTEN[0], "text": "past the end?", "right": 4},
        {**WRITTEN[0], "text": "before the start?", "right": -1},
    ]
    text = f"Here:\n{json.dumps([*bad, *WRITTEN, WRITTEN[1]])}\nDone."
    assert good_questions(text) == WRITTEN
    assert good_questions(text, {"why 0?", "why 3?"}) == [WRITTEN[1], WRITTEN[2], WRITTEN[4]]


HALF = json.dumps([{**WRITTEN[0], "text": "why \ud83d?"}])


@pytest.mark.parametrize("text", [None, "I can't.", "[1, 2]", "[{]", "[]", HALF])
def test_a_reply_without_a_list_of_questions_gives_none(text: str | None) -> None:
    assert good_questions(text) == []


def replies(first: str, later: str = "no") -> dict[str, Any]:
    """What the stand-in says at first, and once some questions are there already."""
    return {"Write seven": {"text": first}, "written already": {"text": later}}


def decided(setup: Setup) -> list[dict[str, Any]]:
    lines = (setup.folder / "decisions.jsonl").read_text().splitlines()
    return [json.loads(line) for line in lines]


def test_questions_on_decisions_are_written_from_the_sessions_with_their_reasoning(
    setup: Setup,
) -> None:
    (setup.folder / "decisions.jsonl").unlink()
    setup.script(replies(json.dumps([*WRITTEN, {**WRITTEN[0], "text": "one more?"}])))
    assert setup.main("decide") == 0
    assert [one["session"] for one in setup.asked()] == ["s0", "s1"]
    argv = json.loads(setup.halter.with_name("argv.json").read_text())
    assert argv[-1] == str(setup.folder / "with-reasons")
    questions = decided(setup)[0]["questions"]
    rights = [one["options"][one["right"]] for one in questions]
    assert rights == ["a0", "b1", "c2", "d3", "a4"], "the right answer stays right"
    assert [one["right"] for one in questions] != [0, 1, 2, 3, 0], "the options were moved"
    assert {one["kind"] for one in questions} == {"decision"}
    assert [one["id"] for one in questions] == [f"decision-{n}" for n in range(1, 6)]
    assert setup.main("run") == 0


def test_a_session_with_too_few_questions_is_asked_for_others(setup: Setup) -> None:
    (setup.folder / "decisions.jsonl").unlink()
    setup.script(replies(json.dumps(WRITTEN[:4]), json.dumps(WRITTEN[3:])))
    assert setup.main("decide") == 0
    first, second = [one["asked"]["message"] for one in setup.asked()][:2]
    assert "why 0?" not in first
    assert "- why 0?\n- why 1?\n- why 2?\n- why 3?\n" in second
    lines = decided(setup)
    assert [len(line["questions"]) for line in lines] == [0, 5, 0, 5]
    assert [one["text"] for one in lines[1]["questions"]] == [f"why {n}?" for n in range(5)]


def test_two_sessions_without_questions_stop_the_writing_and_the_next_run_asks_others_first(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, sessions=6)
    (setup.folder / "decisions.jsonl").unlink()
    call = {"text": None, "calls": [{"command": "true"}]}
    good = {"text": json.dumps(WRITTEN)}
    setup.script({"s0": {"text": "no"}, "s1": good, "s2": FAILED, "s3": call})
    assert setup.main("decide") == 1
    shown = capsys.readouterr()
    assert shown.err.splitlines()[2:4] == [
        "0 of 6 sessions have five questions, $3.00 spent",
        "1 of 6 sessions have five questions, $4.00 spent",
    ]
    ended = json.loads(shown.out)
    assert (ended["complete"], ended["cost_usd"]) == (False, 8.0)
    assert ended["stopped"] == (
        "5 sessions have no five good questions, failed calls: 1, "
        'the last one with {"kind": "timed_out"}'
    )
    asked = [one["session"] for one in setup.asked()]
    assert asked == [*["s0"] * 3, "s1", "s2", *["s3"] * 3], "a failed call is not repeated at once"
    assert [decided(setup)[at]["reply"] for at in (0, 4, 5)] == [
        {"text": "no", "calls": [], "failure": None},
        {"text": None, "calls": [], "failure": {"kind": "timed_out"}},
        {"text": None, "calls": [{"command": "true"}], "failure": None},
    ]
    setup.script({"s": good})
    assert setup.main("decide") == 0
    assert [one["session"] for one in setup.asked()][8:] == ["s4", "s5", "s0", "s2", "s3"]


def test_sessions_that_have_their_questions_do_not_hide_failures_in_a_row(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, sessions=6)
    (setup.folder / "decisions.jsonl").unlink()
    good = {"text": json.dumps(WRITTEN)}
    setup.script({"s": good, "s0": FAILED, "s2": FAILED, "s4": FAILED})
    assert setup.main("decide") == 1
    lacking = "3 sessions have no five good questions, failed calls"
    last = 'the last one with {"kind": "timed_out"}'
    assert json.loads(capsys.readouterr().out)["stopped"] == f"{lacking}: 3, {last}"
    assert len(setup.asked()) == 6
    assert setup.main("decide") == 1
    assert json.loads(capsys.readouterr().out)["stopped"] == f"{lacking}: 2, {last}"
    assert [one["session"] for one in setup.asked()][6:] == ["s0", "s2"]


def test_writing_questions_stops_at_its_cap_and_goes_on_with_what_is_there(setup: Setup) -> None:
    (setup.folder / "decisions.jsonl").unlink()
    setup.script(replies(json.dumps(WRITTEN[:4]), json.dumps(WRITTEN[4:])))
    profile = setup.root / "profile.toml"
    done = decide(setup.halter, profile, setup.folder, 0.5, "made up")
    assert done == {
        "complete": False,
        "stopped": "the cap of $0.5 is spent, earlier runs included",
        "cost_usd": 1.0,
    }
    assert len(setup.asked()) == 1
    done = decide(setup.halter, profile, setup.folder, 4.5, "made up")
    assert done == {"complete": True, "stopped": None, "cost_usd": 4.0}
    of_s0 = [line for line in decided(setup) if line["session"] == "s0"]
    assert [len(line["questions"]) for line in of_s0] == [0, 5]


def test_questions_of_another_model_are_not_mixed_in(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    (setup.folder / "decisions.jsonl").unlink()
    setup.script(replies(json.dumps(WRITTEN)))
    assert setup.main("decide") == 0
    (setup.root / "profile.toml").write_text("another model")
    assert setup.main("decide") == 1
    assert "another model or prompt" in capsys.readouterr().out
    assert len(setup.asked()) == 2


def test_a_model_with_no_right_answer_to_a_kind_of_question_counts_as_none_right() -> None:
    none, one = counted({"summary": (1, 0)}), counted({"digest": (1, 0)})
    del none["answers"]["digest"]["happened"]["right"]
    assert decisions([none])["digest_is_behind_the_summary"]
    assert not decisions([none, one])["digest_is_behind_the_summary"]


def test_an_answer_file_that_is_not_there_is_named(setup: Setup) -> None:
    with pytest.raises(MeasureFailed, match="flash.jsonl"):
        count(setup.folder, setup.answers)
