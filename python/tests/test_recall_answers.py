"""Run and count the recall test, with a stand-in for the halter binary."""

import hashlib
import json
import sys
from pathlib import Path
from typing import Any

import pytest
from made_up_model import MadeUpModel, grades

from halter_harness.recall_answers import (
    VIEWS,
    MeasureFailed,
    ask,
    ask_open,
    count,
    decide,
    decisions,
    good_questions,
    grade,
    groups,
    is_answer,
    main,
    open_answers,
    opened,
    proof,
    questions_in,
    settled,
    to_grade,
)

# Stands in for `halter recall-answers`. It answers every question with option B or with "It was
# slow" at $1, and does what `script.json` beside it says for a message that holds one of its keys.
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
    said = "It was slow." if "one short sentence" in line else "B"
    text = "\\n".join(f"{number}: {said}" for number in range(1, 8))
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
        model.says = says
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
        decided = [
            {"session": f"s{at}", "cost_usd": 1.0, "written": [question("decision")] * 7}
            for at in range(sessions)
        ]
        write(self.folder / "decisions.jsonl", decided)

    def script(self, changes: dict[str, Any]) -> None:
        self.halter.with_name("script.json").write_text(json.dumps(changes))

    def asked(self) -> list[dict[str, Any]]:
        path = self.halter.with_name("asked.jsonl")
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def counts(self) -> dict[str, Any]:
        """The counts with no grade for any open answer."""
        return count(self.folder, self.answers, {})

    def main(self, step: str, *more: str) -> int:
        given = [step, "--folder", str(self.folder)]
        if step in ("decide", "prove", "run"):
            given += ["--halter", str(self.halter)]
        if step != "count":
            given += ["--profile", str(self.root / "profile.toml")]
        if step != "decide":
            given += ["--answers", str(self.answers)]
        if step in ("judge", "count"):
            given += ["--judged", str(self.root / "judged.jsonl")]
        if step in ("prove", "run"):
            given += ["--summary-prompt", str(self.root / "prompt.md")]
            given += ["--summary-prefix", str(self.root / "prefix.md"), "--workers", "2"]
        if step != "count" and "--cap-usd" not in more:
            given += ["--cap-usd", "1000"]
        return main([*given, *more])


def says(text: str) -> str:
    """What the model says as a judge, and with nothing in view: option A, or that nobody knows."""
    if "The answers to grade" in text:
        return grades(text)
    said = "Nobody knows." if "one short sentence" in text else "A"
    return "\n".join(f"{number}: {said}" for number in range(1, 8))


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
    assert ended == {"complete": True, "stopped": None, "cost_usd": pytest.approx(34.06)}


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
    told = [line for line in capsys.readouterr().err.splitlines() if line.startswith("asked")]
    assert [line.split(",")[0] for line in told] == ["asked session 1 of 2", "asked session 2 of 2"]
    assert told[1].endswith("42 replies in all, $36.06 spent")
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
        "nothing": 9 * 3,
        "whole": 9 * 3 - 3,
        "digest": 9 * 3 - 2,
        "digest_without_notes": 9 * 3,
        "summary": 9 * 3,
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
    digests = [one["view"] for one in setup.asked() if one["session"] == "s0"][-9:-6]
    assert digests == [{"digest": {"notes": None}}] * 3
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
    assert counted["cost_usd"] == pytest.approx(2 * 17 + again + 0.06)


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


def test_an_open_question_is_put_without_its_answer() -> None:
    questions = [{"text": "why?", "right": "slow"}, {"text": "how?", "right": "by hand"}]
    assert ask_open(questions, "Now") == "Now\n1. why?\n2. how?"


def test_open_answers_are_read_by_their_numbers() -> None:
    text = "Here:\n1: It was slow. \n**2.** 3 of them failed\n**3**: no\n4:\n\nthat is all"
    assert open_answers(text) == {1: "It was slow.", 2: "3 of them failed", 3: "no"}
    assert open_answers(None) == {}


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
    tmp_path: Path, model: MadeUpModel, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, model, sessions=3)
    said = "\n".join([*(f"{number}: A" for number in range(1, 6)), "6: I can’t tell."])
    setup.script({'"summary"': {"text": said}, "goes on 4": {"calls": ["$HALTER_OUTPUTS/4.txt"]}})
    assert setup.main("run") == 0
    assert setup.main("count") == 1, "no open answer has a grade yet"
    assert setup.main("judge") == 0
    capsys.readouterr()
    assert setup.main("count") == 0
    printed = json.loads(capsys.readouterr().out)
    counts = printed["flash"]
    seen = {"happened": {"right": 30}, "decided": {"right": 21}}
    assert counts["answers"] == {
        "nothing": {"happened": {"wrong": 30}, "decided": {"wrong": 21}},
        "whole": seen,
        "digest": seen,
        "digest_without_notes": seen,
        "summary": {
            "happened": {"wrong": 30},
            "decided": {"wrong": 15, "unsure": 3, "no_answer": 3},
        },
    }
    assert counts["conflicts"] == {"the notes": 3}
    assert counts["files"] == {"opened the file": 3, "answered wrong": 3}
    assert (counts["missing_replies"], counts["cost_usd"]) == ({}, pytest.approx(51.09))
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
    assert setup.main("judge") == 0
    capsys.readouterr()
    assert setup.main("count") == 1
    printed = json.loads(capsys.readouterr().out)
    assert printed["decides"] is None
    assert printed["flash"]["missing_replies"]["digest"] == 2 * 3 - 2
    assert not printed["proof"]["happened_holds"]


def test_the_proof_asks_with_nothing_in_view_and_with_three_whole_sessions(
    tmp_path: Path, model: MadeUpModel, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, model, sessions=5)
    assert setup.main("prove", "--workers", "1") == 0
    asked = [(one["session"], one["view"]) for one in setup.asked()]
    assert asked == [(name, "whole") for name in ("s0", "s1", "s2") for _ in range(3)]
    assert len(model.asked) == 5 * 3
    for text in model.asked:
        assert "a session of programming work that you can't see" in text
        assert "I can't tell" not in text, "a model that may pass doesn't show what can be guessed"
    assert setup.main("judge") == 0
    capsys.readouterr()
    assert setup.main("count") == 1
    printed = json.loads(capsys.readouterr().out)
    assert printed["proof"] == {
        "happened": {"guessed": 0, "known": 1},
        "decided": {"guessed": 0, "known": 1},
        "happened_holds": True,
        "decided_holds": True,
    }
    assert printed["decides"] is None
    asked_before = len(model.asked)
    assert setup.main("run") == 0
    assert len(model.asked) == asked_before, "the guesses of the proof are used again"
    assert len(setup.asked()) == 5 * 17


def test_a_guess_that_fails_leaves_the_proof_open(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.model.status = 500
    assert setup.main("prove", "--workers", "1") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    failure = '{"kind": "no_reply", "why": "made-up: status 500"}'
    assert stopped == f"failed calls: 6, the last one with {failure}"
    setup.model.status = 200
    assert setup.main("prove") == 0


def test_a_guess_without_a_cost_ends_the_run(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.model.instead = {"usage": None}
    assert setup.main("prove") == 1
    assert "a reply without its token counts" in capsys.readouterr().out


def test_grades_that_are_missing_are_named_and_asked_for_later(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.main("prove") == 0
    setup.model.status = 500
    capsys.readouterr()
    assert setup.main("judge") == 1
    ended = json.loads(capsys.readouterr().out)
    assert (ended["complete"], ended["cost_usd"]) == (False, 0)
    assert ended["stopped"].startswith("28 answers have no grade: failed calls: ")
    assert ended["stopped"].endswith(", the last one with made-up: status 500")
    setup.model.status = 200
    assert setup.main("judge") == 0


def test_grades_that_the_judge_leaves_out_are_named(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.main("prove") == 0
    setup.model.says = lambda _: "I would rather not."
    capsys.readouterr()
    assert setup.main("judge") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped == "28 answers have no grade: the judge left them out"


def test_a_guess_with_doubt_beside_it_is_graded(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    doubt = "\n".join(f"{n}: I can't tell for sure, but it was slow." for n in range(1, 8))
    setup.model.says = lambda text: grades(text) if "answers to grade" in text else doubt
    assert setup.main("prove") == 0
    assert setup.main("judge") == 0
    capsys.readouterr()
    setup.main("count")
    printed = json.loads(capsys.readouterr().out)
    assert printed["flash"]["answers"]["nothing"]["decided"] == {"right": 14}


def test_each_answer_is_graded_beside_its_own_question(setup: Setup) -> None:
    under = {
        f"{name}_sha256": hashlib.sha256((setup.folder / f"{name}.jsonl").read_bytes()).hexdigest()
        for name in ("questions", "decisions")
    }
    text = "1: one\n2: two\n4: four\n6: I can't tell\n7: seven\n8: past the last question"
    reply = {"session": "s0", "calls": [], "failure": None, "cost_usd": 1.0, **under}
    lines = [
        {**reply, "step": "whole:open", "text": text},
        {**reply, "step": "digest:open", "text": "1: uno\n2: two"},
        {**reply, "step": "whole:0", "text": "3: B"},
    ]
    write(setup.answers, lines)
    given = to_grade(setup.folder, [setup.answers])
    assert {key: answers for key, (_, answers) in given.items() if answers} == {
        ("s0", 0): {"one", "uno"},
        ("s0", 1): {"two"},
        ("s0", 3): {"four"},
        ("s0", 6): {"seven"},
    }


@pytest.mark.parametrize("step", ["whole:open", "whole:0"])
def test_a_tool_call_is_no_answer_whatever_is_said_beside_it(step: str) -> None:
    text = "Let me look first:\n1. Read src/a.py\n2. B"
    line = {"step": step, "text": text, "calls": [{"command": "true"}], "failure": None}
    assert not is_answer(line)
    assert is_answer({**line, "calls": []})


def test_a_profile_that_cannot_be_asked_without_a_session_costs_nothing(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    profile = setup.root / "profile.toml"
    profile.write_text(profile.read_text().replace("input = 5.0", ""))
    assert setup.main("run") == 1
    assert "a plain call needs" in capsys.readouterr().out
    assert setup.asked() == []


@pytest.mark.parametrize("step", ["judge", "count"])
def test_answers_to_other_questions_are_not_graded_or_counted(
    setup: Setup, capsys: pytest.CaptureFixture[str], step: str
) -> None:
    assert setup.main("prove") == 0
    with (setup.folder / "decisions.jsonl").open("a") as file:
        file.write(json.dumps({"session": "s9", "written": []}) + "\n")
    assert setup.main(step) == 1
    assert "these are answers to other questions" in capsys.readouterr().out


@pytest.mark.parametrize("name", ["questions_sha256", "decisions_sha256"])
@pytest.mark.parametrize("sha256", ["0", "z"])
def test_one_answer_to_another_question_is_enough_to_count_nothing(
    setup: Setup, name: str, sha256: str
) -> None:
    assert setup.main("prove") == 0
    lines = [json.loads(line) for line in setup.answers.read_text().splitlines()]
    write(setup.answers, [*lines[1:], {**lines[0], name: sha256}])
    with pytest.raises(MeasureFailed, match="answers to other questions"):
        setup.counts()


def test_grades_of_another_judge_are_not_mixed_in(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.main("prove") == 0
    assert setup.main("judge") == 0
    with (setup.root / "profile.toml").open("a") as file:
        file.write("# another judge\n")
    assert setup.main("judge") == 1
    assert "earlier grades are of other questions or by others" in capsys.readouterr().out


@pytest.mark.parametrize(
    ("changed", "sha256", "why"),
    [
        ("decisions_sha256", "0", "of other questions"),
        ("decisions_sha256", "z", "of other questions"),
        ("judge_sha256", "z", "of more than one judge"),
    ],
)
def test_grades_that_do_not_belong_together_are_not_counted(
    setup: Setup, capsys: pytest.CaptureFixture[str], changed: str, sha256: str, why: str
) -> None:
    assert setup.main("prove") == 0
    assert setup.main("judge") == 0
    judged = setup.root / "judged.jsonl"
    lines = [json.loads(line) for line in judged.read_text().splitlines()]
    write(judged, [*lines[1:], {**lines[0], changed: sha256}])
    assert setup.main("count") == 1
    assert f"these are grades {why}" in capsys.readouterr().out


def test_a_session_without_seven_questions_on_decisions_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    write(setup.folder / "decisions.jsonl", [{"session": "s0", "written": WRITTEN}])
    assert setup.main("prove") == 1
    assert "too few questions on decisions for 1 sessions" in capsys.readouterr().out
    assert setup.asked() == setup.model.asked == []


def counts_of(guessed: tuple[int, int], known: int) -> dict[str, Any]:
    """Counts of a proof with so many right of 200 and 140 with nothing in view, and so many of 21
    with the whole session."""
    happened, decided = guessed
    return {
        "answers": {
            "nothing": {
                "happened": {"right": happened, "wrong": 200 - happened},
                "decided": {"right": decided, "wrong": 140 - decided},
            },
            "whole": {
                "happened": {"right": 30},
                "decided": {"right": known, "wrong": 21 - known},
            },
        },
        "missing_replies": {"whole": 51, "digest": 60},
    }


@pytest.mark.parametrize(
    ("guessed", "known", "holds"),
    [
        ((100, 42), 15, (True, True)),
        ((101, 42), 15, (False, True)),
        ((100, 43), 15, (True, False)),
        ((100, 42), 14, (True, False)),
    ],
)
def test_the_proof_holds_up_to_its_limits(
    guessed: tuple[int, int], known: int, holds: tuple[bool, bool]
) -> None:
    proved = proof([counts_of(guessed, known)] * 2)
    assert (proved["happened_holds"], proved["decided_holds"]) == holds


def test_a_question_without_a_guess_does_not_lower_the_share() -> None:
    counts = counts_of((0, 0), 21)
    counts["answers"]["nothing"]["happened"] = {"right": 90, "wrong": 90, "no_answer": 20}
    counts["answers"]["nothing"]["decided"] = {"right": 63, "wrong": 63, "unsure": 14}
    proved = proof([counts])
    assert (proved["happened"]["guessed"], proved["decided"]["guessed"]) == (0.5, 0.5)
    assert proved["happened_holds"] and not proved["decided_holds"]
    counts["answers"]["nothing"]["decided"] = {"unsure": 140}
    proved = proof([counts])
    assert proved["decided"]["guessed"] is None and not proved["decided_holds"]


def test_the_proof_goes_by_both_models_together() -> None:
    proved = proof([counts_of((120, 60), 11), counts_of((80, 24), 21)])
    assert proved["happened"] == {"guessed": 0.5, "known": 1}
    assert proved["decided"] == {"guessed": 0.3, "known": pytest.approx(32 / 42)}
    assert proved["happened_holds"] and proved["decided_holds"]


def test_the_proof_does_not_hold_while_something_is_missing() -> None:
    fine = counts_of((10, 10), 21)
    assert proof([fine])["decided_holds"]
    whole_run = counts_of((10, 10), 21)
    whole_run["answers"]["whole"]["decided"] = {"right": 120, "wrong": 20}
    assert proof([whole_run])["decided_holds"]
    whole_run["answers"]["whole"]["decided"] = {"right": 98, "wrong": 42}
    assert proof([whole_run])["decided_holds"], "98 of 140 is the limit itself"
    guess = {**fine, "missing_replies": {"nothing": 1}}
    assert not proof([fine, guess])["decided_holds"]
    assert not proof([fine, guess])["happened_holds"]
    some = counts_of((10, 10), 21)
    some["answers"]["nothing"]["happened"] = {"right": 10, "wrong": 169, "no_answer": 21}
    some["answers"]["nothing"]["decided"] = {"right": 10, "wrong": 115, "unsure": 15}
    assert not proof([some])["happened_holds"] and not proof([some])["decided_holds"]
    few, ungraded = counts_of((10, 10), 21), counts_of((10, 10), 21)
    few["answers"]["whole"]["decided"] = {"right": 20}
    ungraded["answers"]["nothing"]["decided"]["not_graded"] = 1
    for lacking in (few, ungraded):
        proved = proof([fine, lacking])
        assert proved["happened_holds"] and not proved["decided_holds"]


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


BOTH = ("happened", "decided")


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
    assert decisions([fine, fine], BOTH) == {
        "digest_is_behind_the_summary": False,
        "notes_earn_their_call": True,
        "notes_are_believed_over_the_list": False,
        "no_saved_file_is_opened": False,
    }
    less = counted({"digest": (99, 60), "digest_without_notes": (99, 56), "summary": (100, 60)})
    assert decisions([fine, less], BOTH)["digest_is_behind_the_summary"]
    assert not decisions([fine, less], BOTH)["notes_earn_their_call"]
    ahead = counted({"digest": (100, 60), "digest_without_notes": (100, 40)})
    assert decisions([ahead], BOTH)["notes_earn_their_call"]
    by_four = counted({"digest": (100, 60), "digest_without_notes": (100, 56)})
    assert not decisions([*[fine] * 4, by_four], BOTH)["notes_earn_their_call"], "24 of 500"
    assert not decisions([counted({}, notes=1)] * 2, BOTH)["notes_are_believed_over_the_list"]
    assert decisions([fine, counted({}, notes=2)], BOTH)["notes_are_believed_over_the_list"]
    assert decisions([counted({}, opened=0)] * 2, BOTH)["no_saved_file_is_opened"]
    assert not decisions([counted({}, opened=0), fine], BOTH)["no_saved_file_is_opened"]


def test_a_kind_of_question_that_does_not_hold_decides_nothing() -> None:
    counts = counted({"digest": (99, 60), "digest_without_notes": (99, 10), "summary": (100, 40)})
    behind, notes = "digest_is_behind_the_summary", "notes_earn_their_call"
    assert not decisions([counts], BOTH)[behind]
    by_kind = {kind: decisions([counts], [kind]) for kind in BOTH}
    assert by_kind["happened"][behind] is True and by_kind["happened"][notes] is None
    assert by_kind["decided"][behind] is False and by_kind["decided"][notes] is True
    neither = decisions([counts], [])
    assert (neither[behind], neither[notes]) == (None, None)
    assert neither["no_saved_file_is_opened"] is False


WRITTEN = [
    {"text": f"why {n}?", "options": [f"a{n}", f"b{n}", f"c{n}", f"d{n}"], "right": n % 4}
    for n in range(7)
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
    assert good_questions(text, {"why 0?", "why 3?"}) == [
        one for at, one in enumerate(WRITTEN) if at not in (0, 3)
    ]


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
    rights = ["a0", "b1", "c2", "d3", "a4", "b5", "c6"]
    assert [one["decisions"] for one in questions_in(setup.folder)] == [
        [{"text": f"why {n}?", "right": right} for n, right in enumerate(rights)]
    ] * 2
    assert setup.main("run") == 0


def test_a_session_with_too_few_questions_is_asked_for_others(setup: Setup) -> None:
    (setup.folder / "decisions.jsonl").unlink()
    setup.script(replies(json.dumps(WRITTEN[:4]), json.dumps(WRITTEN[3:])))
    assert setup.main("decide") == 0
    first, second = [one["asked"]["message"] for one in setup.asked()][:2]
    assert "why 0?" not in first
    assert "- why 0?\n- why 1?\n- why 2?\n- why 3?\n" in second
    assert [len(line["written"]) for line in decided(setup)] == [4, 3, 4, 3]
    asked = questions_in(setup.folder)[0]["decisions"]
    assert [one["text"] for one in asked] == [f"why {n}?" for n in range(7)]


def test_two_sessions_without_questions_stop_the_writing_and_the_next_run_asks_others_first(
    tmp_path: Path, model: MadeUpModel, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, model, sessions=6)
    (setup.folder / "decisions.jsonl").unlink()
    call = {"text": None, "calls": [{"command": "true"}]}
    good = {"text": json.dumps(WRITTEN)}
    setup.script({"s0": {"text": "no"}, "s1": good, "s2": FAILED, "s3": call})
    assert setup.main("decide") == 1
    shown = capsys.readouterr()
    assert shown.err.splitlines()[2:4] == [
        "0 of 6 sessions have seven questions, $3.00 spent",
        "1 of 6 sessions have seven questions, $4.00 spent",
    ]
    ended = json.loads(shown.out)
    assert (ended["complete"], ended["cost_usd"]) == (False, 8.0)
    assert ended["stopped"] == (
        "5 sessions have no seven good questions, failed calls: 1, "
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


def test_the_last_failure_is_the_one_that_is_told(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    (setup.folder / "decisions.jsonl").unlink()
    setup.script({"s0": FAILED, "s1": {"text": None, "failure": {"kind": "refused"}}})
    assert setup.main("decide") == 1
    stopped = json.loads(capsys.readouterr().out)["stopped"]
    assert stopped.endswith('failed calls: 2, the last one with {"kind": "refused"}')


def test_sessions_that_have_their_questions_do_not_hide_failures_in_a_row(
    tmp_path: Path, model: MadeUpModel, capsys: pytest.CaptureFixture[str]
) -> None:
    setup = Setup(tmp_path, model, sessions=6)
    (setup.folder / "decisions.jsonl").unlink()
    good = {"text": json.dumps(WRITTEN)}
    setup.script({"s": good, "s0": FAILED, "s2": FAILED, "s4": FAILED})
    assert setup.main("decide") == 1
    lacking = "3 sessions have no seven good questions, failed calls"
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
    done = decide(setup.halter, profile, setup.folder, 1.0)
    assert done == {
        "complete": False,
        "stopped": "the cap of $1 is spent, earlier runs included",
        "cost_usd": 1.0,
    }
    assert len(setup.asked()) == 1
    done = decide(setup.halter, profile, setup.folder, 4.5)
    assert done == {"complete": True, "stopped": None, "cost_usd": 4.0}
    of_s0 = [line for line in decided(setup) if line["session"] == "s0"]
    assert [len(line["written"]) for line in of_s0] == [4, 3]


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
    assert decisions([none], BOTH)["digest_is_behind_the_summary"]
    assert not decisions([none, one], BOTH)["digest_is_behind_the_summary"]


def test_an_answer_file_that_is_not_there_is_named(setup: Setup) -> None:
    with pytest.raises(MeasureFailed, match="flash.jsonl"):
        count(setup.folder, setup.answers, {})
