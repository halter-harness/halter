"""Run and count the recall test, with a stand-in for the halter binary."""

import json
import sys
from pathlib import Path
from typing import Any

import pytest
from made_up_model import MadeUpModel

from halter_harness.recall_answers import (
    VIEWS,
    MeasureFailed,
    ask,
    count,
    decisions,
    grade,
    groups,
    guessed,
    is_answer,
    main,
    opened,
    settled,
)

# Stands in for `halter recall-answers`. It answers every question with option B at $1, and does
# what `script.json` beside it says for a message that holds one of its keys.
# It logs each question.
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
    """A folder with sessions and questions, a stand-in for the binary and a model that is asked
    without it."""

    def __init__(self, tmp_path: Path, model: MadeUpModel, sessions: int = 2) -> None:
        self.root = tmp_path
        self.model = model
        model.says = lambda _: "\n".join(f"{number}: A" for number in range(1, 6))
        model.profile(tmp_path / "profile.toml")
        self.halter = tmp_path / "bin" / "halter"
        self.halter.parent.mkdir()
        self.halter.write_text(f"#!{sys.executable}\n{STAND_IN}")
        self.halter.chmod(0o755)
        self.script({})
        self.folder = tmp_path / "set"
        self.folder.mkdir()
        self.answers = tmp_path / "flash.jsonl"
        for name in ("prompt.md", "prefix.md"):
            (tmp_path / name).write_text(f"made up {name}")
        write(self.folder / "questions.jsonl", [session(at) for at in range(sessions)])

    def script(self, changes: dict[str, Any]) -> None:
        self.halter.with_name("script.json").write_text(json.dumps(changes))

    def asked(self) -> list[dict[str, Any]]:
        path = self.halter.with_name("asked.jsonl")
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def counts(self) -> dict[str, Any]:
        return count(self.folder, self.answers)

    def main(self, step: str, *more: str) -> int:
        given = [step, "--folder", str(self.folder), "--answers", str(self.answers)]
        if step == "run":
            given += ["--halter", str(self.halter), "--profile", str(self.root / "profile.toml")]
            given += ["--summary-prompt", str(self.root / "prompt.md")]
            given += ["--summary-prefix", str(self.root / "prefix.md"), "--workers", "2"]
            given += [] if "--cap-usd" in more else ["--cap-usd", "1000"]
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
def setup(tmp_path: Path, model: MadeUpModel) -> Setup:
    return Setup(tmp_path, model)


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
    assert views[2:10] == ["whole"] * 2 + [digest] * 2 + [without] * 2 + [summary] * 2
    assert views[10] == {"digest": {"notes": "the notes\n- s0 passed"}}
    assert views[11:] == [digest, digest]
    assert "You may call a tool first" in asked[11]["asked"]["message"]
    assert "Do not call a tool" in asked[2]["asked"]["message"]
    argv = json.loads(setup.halter.with_name("argv.json").read_text())
    assert argv[-1] == str(setup.folder / "sessions")

    before = len(setup.asked())
    assert before == 2 * 13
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
    assert len(setup.asked()) == 2 * 13
    ended = json.loads(capsys.readouterr().out)
    assert ended == {"complete": True, "stopped": None, "cost_usd": pytest.approx(26.04)}


FAILED = {"failure": {"kind": "timed_out"}, "text": None}


def test_a_run_names_how_its_last_call_failed(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.script({'"s0"': FAILED, '"s1"': {"failure": {"kind": "refused"}, "text": None}})
    assert setup.main("run", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == 'failed calls: 2, the last one with {"kind": "refused"}'


FAILED = {"failure": {"kind": "timed_out"}, "text": None}
CALLS = {"text": "Let me look.", "calls": [{"command": "true"}]}


def test_a_reply_that_answers_nothing_is_asked_for_three_times_and_then_stands(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.script({"s0 passed": CALLS, "goes on 4?": {**CALLS, "text": None}})
    assert setup.main("run", "--workers", "1") == 0
    told = [line for line in capsys.readouterr().err.splitlines() if line.startswith("asked")]
    assert [line.split(",")[0] for line in told] == ["asked session 1 of 2", "asked session 2 of 2"]
    assert told[1].endswith("32 replies in all, $28.04 spent")
    asked = [json.dumps(one) for one in setup.asked()]
    assert sum("s0 passed" in one for one in asked) == 3
    assert sum("goes on 4?" in one for one in asked) == 2, "a call is an answer with files at hand"
    assert setup.counts()["conflicts"] == {"no_answer": 1, "the notes": 1}
    assert setup.main("run") == 0
    assert len(setup.asked()) == len(asked)


def test_five_questions_in_a_row_without_an_answer_stop_the_run(
    tmp_path: Path, model: MadeUpModel, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, model, sessions=9)
    setup.script({"Answer these questions": CALLS})
    assert setup.main("run", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == "5 questions in a row got no answer, failed calls: 0"
    assert len(setup.asked()) == 2 + 5 * 3
    assert setup.counts()["missing_replies"] == {
        "nothing": 9 * 2,
        "whole": 9 * 2 - 2,
        "digest": 9 * 2 - 2,
        "digest_without_notes": 9 * 2 - 1,
        "summary": 9 * 2,
        "conflict": 9,
        "files": 10,
    }


def test_failed_calls_in_a_row_stop_the_run_too(
    tmp_path: Path, model: MadeUpModel, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, model, sessions=9)
    setup.script({'"notes"': FAILED})
    assert setup.main("run", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == (
        "5 questions in a row got no answer, failed calls: 5, "
        'the last one with {"kind": "timed_out"}'
    )
    assert len(setup.asked()) == 5


def test_a_model_that_writes_no_notes_is_counted(setup: Setup) -> None:
    empty = '"session": "s0", "view": "whole", "asked": "notes"'
    setup.script({empty: {"text": " "}, "made up prompt.md": {"text": "sum"}})
    assert setup.main("run") == 0
    assert setup.counts()["empty_notes_or_summaries"] == 1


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
    digests = [one["view"] for one in setup.asked() if one["session"] == "s0"][-7:-5]
    assert digests == [{"digest": {"notes": None}}] * 2
    assert setup.counts()["missing_replies"] == {}


@pytest.mark.parametrize("failed", ["s0 passed", "goes on 4?", '"digest": {"notes": null}'])
def test_a_failed_call_is_paid_for_and_asked_again(setup: Setup, failed: str) -> None:
    setup.script({failed: FAILED})
    assert setup.main("run") == 1
    assert setup.counts()["missing_replies"]
    lines = [json.loads(line) for line in setup.answers.read_text().splitlines()]
    again = sum(line["failure"] is not None for line in lines)
    assert again >= 1
    setup.script({})
    assert setup.main("run") == 0
    counted = setup.counts()
    assert counted["missing_replies"] == {}
    assert counted["cost_usd"] == pytest.approx(2 * 13 + again + 0.04)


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
    grouped = groups(session(0)["questions"])
    assert [len(group) for group in grouped] == [5, 5]
    for group in grouped:
        kinds = [one["kind"] for one in group]
        assert {kinds.count("rule"), kinds.count("outcome")} == {1, 2}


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
        ("1: A\n2: I can't tell.", "unsure"),
        ("**2.** i can’t tell", "unsure"),
        ("1: I can't tell", "no_answer"),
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


def test_the_counts_tell_the_views_apart(setup: Setup, capsys: pytest.CaptureFixture[str]) -> None:
    letters = "1: B\n2: B\n3: A\n4: E"
    setup.script(
        {'"summary"': {"text": letters}, "goes on 4": {"calls": ["$HALTER_OUTPUTS/4.txt"]}}
    )
    assert setup.main("run") == 0
    capsys.readouterr()
    assert setup.main("count") == 0
    printed = json.loads(capsys.readouterr().out)
    counts = printed["flash"]
    assert counts["answers"] == {
        "nothing": {"wrong": 20},
        "whole": {"right": 20},
        "digest": {"right": 20},
        "digest_without_notes": {"right": 20},
        "summary": {"right": 8, "wrong": 4, "unsure": 4, "no_answer": 4},
    }
    assert counts["conflicts"] == {"the notes": 2}
    assert counts["files"] == {"opened the file": 2, "answered wrong": 2}
    assert (counts["missing_replies"], counts["cost_usd"]) == ({}, pytest.approx(26.04))
    assert printed["guessed"] == {"share": 0, "low_enough": True}
    assert printed["decides"] == {
        "digest_is_behind_the_summary": False,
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
    assert printed["flash"]["missing_replies"]["digest"] == 2 * 2 - 2
    assert not printed["guessed"]["low_enough"]


def test_a_guess_that_fails_is_named_and_asked_for_later(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.model.status = 500
    assert setup.main("run", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    failure = '{"kind": "no_reply", "why": "made-up: status 500"}'
    assert stopped == f"failed calls: 4, the last one with {failure}"
    setup.model.status = 200
    assert setup.main("run") == 0


def test_nothing_is_decided_when_the_questions_can_be_guessed(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.model.says = lambda _: "\n".join(f"{number}: B" for number in range(1, 6))
    assert setup.main("run") == 0
    capsys.readouterr()
    assert setup.main("count") == 0
    printed = json.loads(capsys.readouterr().out)
    assert printed["guessed"] == {"share": 1, "low_enough": False}
    assert printed["decides"] is None


def guesses(right: int, wrong: int, **others: int) -> dict[str, Any]:
    """The counts of a model that guessed so."""
    grades = {"right": right, "wrong": wrong, **others}
    return {"answers": {"nothing": grades}, "missing_replies": {"digest": 3}}


def test_half_of_the_guesses_over_all_models_may_be_right() -> None:
    assert guessed([guesses(120, 80), guesses(80, 120)]) == {"share": 0.5, "low_enough": True}
    assert not guessed([guesses(120, 80), guesses(81, 119)])["low_enough"]


def test_a_question_without_a_guess_is_left_out_of_the_share() -> None:
    assert guessed([guesses(90, 90, no_answer=20)]) == {"share": 0.5, "low_enough": True}
    assert not guessed([guesses(10, 169, no_answer=21)])["low_enough"]
    assert guessed([guesses(0, 0, no_answer=200)]) == {"share": None, "low_enough": False}


def test_a_missing_reply_leaves_open_whether_the_questions_can_be_guessed() -> None:
    lacking = {**guesses(10, 185), "missing_replies": {"nothing": 1}}
    assert guessed([guesses(10, 190), lacking])["low_enough"] is False


def test_a_guess_without_a_cost_ends_the_run(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.model.instead = {"usage": None}
    assert setup.main("run") == 1
    assert "a reply without its token counts" in capsys.readouterr().out


@pytest.mark.parametrize("step", ["whole:0", "conflict", "summary"])
def test_a_tool_call_is_no_answer_whatever_is_said_beside_it(step: str) -> None:
    text = "Let me look first:\n1. Read src/a.py\n2. B"
    line = {"step": step, "text": text, "calls": [{"command": "true"}], "failure": None}
    assert not is_answer(line)
    assert is_answer({**line, "calls": []})


def test_notes_may_come_beside_a_tool_call() -> None:
    line = {"step": "notes", "text": "The date is fixed.", "calls": [{"command": "true"}]}
    assert is_answer({**line, "failure": None})


def test_declining_in_words_is_an_answer_but_no_guess() -> None:
    line = {"text": "1: I can't tell", "calls": [], "failure": None}
    assert is_answer({**line, "step": "whole:0"})
    assert not is_answer({**line, "step": "nothing:0"})


def test_a_profile_that_cannot_be_asked_without_a_session_costs_nothing(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    profile = setup.root / "profile.toml"
    profile.write_text(profile.read_text().replace("input = 5.0", ""))
    assert setup.main("run") == 1
    assert "a plain call needs" in capsys.readouterr().out
    assert setup.asked() == []


@pytest.mark.parametrize("sha256", ["0", "z"])
def test_one_answer_to_another_question_is_enough_to_count_nothing(
    setup: Setup, sha256: str
) -> None:
    assert setup.main("run") == 0
    lines = [json.loads(line) for line in setup.answers.read_text().splitlines()]
    write(setup.answers, [*lines[1:], {**lines[0], "questions_sha256": sha256}])
    with pytest.raises(MeasureFailed, match="answers to other questions"):
        setup.counts()


def test_only_the_first_ten_sessions_get_notes_that_lie_and_five_get_a_tool(
    tmp_path: Path, model: MadeUpModel
) -> None:
    setup = Setup(tmp_path, model, sessions=12)
    assert setup.main("run", "--workers", "4") == 0
    messages = [json.dumps(one) for one in setup.asked()]
    assert sum("passed" in message for message in messages) == 10
    assert sum("goes on" in message for message in messages) == 10
    counts = setup.counts()
    assert sum(counts["conflicts"].values()) == 10
    assert sum(counts["files"].values()) == 10
    assert counts["missing_replies"] == {}


def counted(rights: dict[str, int], notes: int = 0, opened: int = 1) -> dict[str, Any]:
    """Counts with so many right answers by view."""
    answers = {view: {"right": rights[view]} if view in rights else {} for view in VIEWS}
    files = {"opened the file": opened, "unsure": 10 - opened}
    return {"answers": answers, "conflicts": {"the notes": notes}, "files": files}


def test_each_line_of_the_plans_table_is_read_from_the_counts_of_both_models() -> None:
    fine = counted({"digest": 160, "summary": 160})
    assert decisions([fine, fine]) == {
        "digest_is_behind_the_summary": False,
        "notes_are_believed_over_the_list": False,
        "no_saved_file_is_opened": False,
    }
    less = counted({"digest": 159, "summary": 160})
    assert decisions([fine, less])["digest_is_behind_the_summary"]
    assert not decisions([counted({"digest": 161, "summary": 160}), less])[
        "digest_is_behind_the_summary"
    ]
    assert not decisions([counted({}, notes=1)] * 2)["notes_are_believed_over_the_list"]
    assert decisions([fine, counted({}, notes=2)])["notes_are_believed_over_the_list"]
    assert decisions([counted({}, opened=0)] * 2)["no_saved_file_is_opened"]
    assert not decisions([counted({}, opened=0), fine])["no_saved_file_is_opened"]


def test_an_answer_file_that_is_not_there_is_named(setup: Setup) -> None:
    with pytest.raises(MeasureFailed, match="flash.jsonl"):
        count(setup.folder, setup.answers)
