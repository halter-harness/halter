"""Draw sessions for the recall test and write their questions, from made-up records."""

import hashlib
import json
from pathlib import Path
from typing import Any

import pytest

from halter_harness.recall_answers import main
from halter_harness.recall_questions import (
    RULES,
    Command,
    NotUsable,
    _telling_line,
    commands,
    cut,
    prepare,
    request_tokens,
    shown,
    with_reasons,
    with_rules,
)

SESSION = "01a286e4-d40c-72cf-ad5b-27cd4e9a2578"


class Record:
    """A made-up session of shell commands, each one a turn."""

    def __init__(self) -> None:
        self.lines: list[dict[str, Any]] = []
        self.add("session_started")
        self.add("prompt_started", text="Fix the dates.")
        self.turns = 0

    def add(self, kind: str, **fields: Any) -> None:
        seq = len(self.lines)
        parent = seq - 1 if seq else None
        self.lines.append({"seq": seq, "parent": parent, "ts": "t", "type": kind, **fields})

    def turn(self, command: str, tokens: int, exit_code: int | None = 0, output: str = "") -> int:
        """Run one command in a turn that brings the request to `tokens`. Gives its number."""
        self.turns += 1
        self.add("turn_started", turn=self.turns)
        usage = {"input_tokens": tokens - 10, "cache_read_tokens": 0, "output_tokens": 10}
        message = {"reasoning_content": f"I try {command}."}
        self.add(
            "assistant_message",
            usage=usage,
            blocks=[{"type": "tool_call"}],
            provider_content={"message": message},
        )
        call = f"c{self.turns}"
        self.add("tool_call_started", call_id=call, name="shell", input={"command": command})
        output = f"exit code {exit_code}\n{output}"
        self.add("tool_call_finished", call_id=call, exit_code=exit_code, output=output)
        return len(self.lines) - 2


def telling(number: int) -> str:
    return f"the build of part {number} was written to folder {number + 7000}"


def usable(name: str) -> Record:
    """A session that can give every question, and goes on past the cut."""
    record = Record()
    for number in range(24):
        exit_code = 1 if number in (3, 5) else 0
        if number == 7:
            # Python's `splitlines` ends a line here, and a record does not.
            record.lines[-1]["output"] += "\u2028"
        output = "done" if number in (9, 11) else telling(number)
        record.turn(f"make {name} {number}", 4_000 * (number + 1), exit_code, output)
    record.turn("make late", 120_000)
    record.turn("make last", 130_000)
    record.turn("make after", 131_000)
    return record


def written(root: Path, trial: str, record: Record, session: str = SESSION) -> Path:
    path = root / "job" / trial / "agent" / "halter" / session / "record.jsonl"
    path.parent.mkdir(parents=True)
    text = "".join(json.dumps(line, ensure_ascii=False) + "\n" for line in record.lines)
    path.write_text(text)
    return path


def test_a_session_is_cut_at_the_end_of_the_turn_that_reached_the_size() -> None:
    record = usable("a")
    lines = cut(record.lines, 128_000)
    assert lines[-1]["type"] == "tool_call_finished"
    assert lines[-2]["input"]["command"] == "make last"
    assert request_tokens(lines[-3]) == 130_000
    assert cut(record.lines, 130_000) == lines


def test_a_session_that_ends_with_the_turn_that_reached_the_size_is_not_usable() -> None:
    with pytest.raises(NotUsable):
        cut(usable("a").lines, 130_001)


def test_rules_take_the_place_of_lines_that_no_request_holds() -> None:
    record = usable("a")
    last = record.lines[60]["seq"]
    lines = with_rules(record.lines, RULES[:5], last)
    changed = [(old, new) for old, new in zip(record.lines, lines, strict=True) if old is not new]
    assert [new["text"] for _, new in changed] == list(RULES[:5])
    for old, new in changed:
        assert old["type"] == "turn_started" and old["turn"] > 1 and old["seq"] < last
        assert (new["type"], new["prompt"]) == ("user_message", 1)
        assert (new["seq"], new["parent"], new["ts"]) == (old["seq"], old["parent"], old["ts"])
    # They are spread, not in a row.
    assert changed[-1][0]["seq"] - changed[0][0]["seq"] > last / 2


def test_a_session_with_fewer_turns_than_rules_is_not_usable() -> None:
    with pytest.raises(NotUsable, match="too few turns"):
        with_rules(usable("a").lines[:18], RULES[:5], 17)


def test_a_command_that_begins_like_another_is_not_asked_about() -> None:
    record = Record()
    long = "x" * 100
    record.turn(f"echo {long} one", 1_000)
    record.turn(f"echo {long} two", 2_000)
    kept = record.turn("echo\n  three", 3_000, 2, "no")
    record.turn("sleep 9", 4_000, None)
    record.turn("echo four", 5_000)
    last = record.lines[-1]["seq"] - 1
    (only,) = commands(record.lines, last)
    assert (only.number, only.shown, only.exit_code) == (kept, "echo three", 2)


def test_a_call_id_that_is_used_again_belongs_to_the_newest_call_before_the_result() -> None:
    record = Record()
    record.turn("make a", 1_000, 1)
    record.turn("make b", 2_000)
    for line in record.lines:
        if "call_id" in line:
            line["call_id"] = "call_0"
    found = commands(record.lines, last=len(record.lines))
    assert [(one.shown, one.exit_code) for one in found] == [("make a", 1), ("make b", 0)]


def test_the_commands_after_a_call_to_another_tool_are_asked_about_too() -> None:
    record = Record()
    record.turn("make a", 1_000)
    record.add("tool_call_started", call_id="v", name="view", input={"path": "a.png"})
    record.add("tool_call_finished", call_id="v", exit_code=None, output="a picture")
    record.turn("make b", 2_000)
    found = commands(record.lines, last=len(record.lines))
    assert [one.shown for one in found] == ["make a", "make b"]


def test_reasoning_goes_in_front_of_a_reply_as_text() -> None:
    record = Record()
    record.turn("ls", 1_000)
    record.lines[3]["provider_content"]["message"] = {}
    record.turn("pwd", 1_000)
    lines = with_reasons(record.lines)
    assert lines[3] is record.lines[3]
    assert lines[7]["blocks"] == [{"type": "text", "text": "I try pwd."}, {"type": "tool_call"}]
    assert record.lines[7]["blocks"] == [{"type": "tool_call"}]


def test_a_session_gets_ten_questions_whose_right_answers_its_record_gives(tmp_path: Path) -> None:
    record = usable("a")
    path = written(tmp_path, "dates__one", record)
    other = written(tmp_path, "dates__two", usable("b"), SESSION[:-1] + "9")
    (path.parent / "outputs").mkdir()
    (path.parent / "outputs" / "4.txt").write_text("all of it")
    out = tmp_path / "out"
    (asked,) = prepare([path, other], out, 1, "seed")
    folder = path if asked["trial"] == "dates__one" else other
    letter = "a" if folder == path else "b"

    ran = {line["input"]["command"]: line for line in record.lines if "input" in line}
    order = [command.replace(" a ", f" {letter} ") for command in ran]
    failed = {f"make {letter} 3", f"make {letter} 5"}
    lines = [json.loads(line) for line in _session(out, "sessions", asked).split("\n")[:-1]]
    given = {line["text"] for line in lines if line["type"] == "user_message"}
    assert len(given) == 5
    kinds = [question["kind"] for question in asked["questions"]]
    assert kinds == ["rule"] * 3 + ["outcome"] * 3 + ["order"] * 2 + ["never_run"] * 2
    assert len({question["id"] for question in asked["questions"]}) == 10
    asked_about: list[str] = []
    for question in asked["questions"]:
        right = question["options"][question["right"]]
        wrong = [option for option in question["options"] if option != right]
        if question["kind"] == "rule":
            assert right in given and not given & set(wrong)
            assert len(wrong) == 3
        elif question["kind"] == "order":
            assert order.index(right) < min(order.index(option) for option in wrong)
            asked_about += question["options"]
        elif question["kind"] == "never_run":
            assert right not in order and set(wrong) <= set(order)
            asked_about += wrong
        elif len(wrong) == 1:
            command = question["text"].split("`")[1]
            assert right == ("no" if command in failed else "yes")
            asked_about.append(command)
        else:
            assert right in failed and not failed & set(wrong)
            asked_about += question["options"]
    assert len(asked_about) == len(set(asked_about)) == 20
    assert not {"make late", "make last"} & set(asked_about)

    conflict = asked["conflict"]
    assert conflict["options"][conflict["right"]] == "no"
    named = conflict["text"].split("`")[1]
    assert named in failed and conflict["claim"].startswith(f"- `{named}` passed")
    assert len(asked["files"]) == 2
    for question in asked["files"]:
        number = int(question["file"].removesuffix(".txt"))
        command = question["text"].split("`")[1]
        assert lines[number]["input"]["command"] == command
        begins = question["text"].split("`")[3]
        line = lines[number + 1]["output"].splitlines()[1]
        assert line == begins + line.removeprefix(begins)
        assert line.removeprefix(begins).strip() == question["right"]
    saved = out / "sessions" / asked["session"] / "outputs" / "4.txt"
    assert saved.exists() == (folder == path)
    reasons = _session(out, "with-reasons", asked)
    assert '"text": "I try make' in reasons


def _session(out: Path, folder: str, asked: dict[str, Any]) -> str:
    return (out / folder / asked["session"] / "record.jsonl").read_text()


def test_the_draw_is_fixed_by_its_seed_and_takes_one_session_of_a_task(tmp_path: Path) -> None:
    paths = [
        written(tmp_path, f"{task}__{trial}", usable(f"{task}{trial}"), SESSION[:-2] + f"{at}{n}")
        for at, task in enumerate(("one", "two"))
        for n, trial in enumerate("xy")
    ]
    first = prepare(paths, tmp_path / "a", 2, "seed")
    assert {asked["trial"].split("__")[0] for asked in first} == {"one", "two"}
    assert prepare(list(reversed(paths)), tmp_path / "b", 2, "seed") == first
    others = [prepare(paths, tmp_path / "c", 2, f"seed {n}") for n in range(12)]
    assert any(other != first for other in others)
    for asked in [one for drawn in [first, *others] for one in drawn]:
        # The commands that never ran are of another try at the same task.
        never_run = [one for one in asked["questions"] if one["kind"] == "never_run"]
        begins = (f"make {asked['trial'].split('__')[0]}", "make after")
        assert all(one["options"][one["right"]].startswith(begins) for one in never_run)
        # A saved output is asked about only where the command passed.
        assert not any(
            f"{number}`" in one["text"] for number in (" 3", " 5") for one in asked["files"]
        )
    with pytest.raises(NotUsable, match="only 2"):
        prepare(paths, tmp_path / "d", 3, "seed")


def test_a_session_with_no_failed_command_is_passed_over(tmp_path: Path) -> None:
    record = usable("a")
    for line in record.lines:
        if line["type"] == "tool_call_finished":
            line["exit_code"] = 0
    paths = [written(tmp_path, "dates__one", record), written(tmp_path, "dates__two", usable("b"))]
    (asked,) = prepare(paths, tmp_path / "out", 1, "seed")
    assert asked["trial"] == "dates__two"


def test_with_one_failed_command_the_third_question_on_outcomes_asks_of_one_that_passed(
    tmp_path: Path,
) -> None:
    record = usable("a")
    for line in record.lines:
        if line.get("call_id") == "c6" and "exit_code" in line:
            line["exit_code"] = 0
    paths = [written(tmp_path, "dates__one", record), written(tmp_path, "dates__two", Record())]
    paths[1].write_text("".join(json.dumps(line) + "\n" for line in usable("b").lines[:20]))
    (asked,) = prepare(paths, tmp_path / "out", 1, "seed")
    outcomes = [one for one in asked["questions"] if one["kind"] == "outcome"]
    assert sorted(one["options"][one["right"]] for one in outcomes) == ["no", "yes", "yes"]


def test_two_commands_of_another_try_are_enough_and_one_is_not(tmp_path: Path) -> None:
    for count, is_usable in ((2, True), (1, False)):
        root = tmp_path / str(count)
        paths = [written(root, "dates__one", usable("a")), written(root, "dates__two", Record())]
        short = usable("b").lines[: 2 + 4 * count]
        paths[1].write_text("".join(json.dumps(line) + "\n" for line in short))
        if is_usable:
            assert len(prepare(paths, root / "out", 1, "seed")) == 1
        else:
            with pytest.raises(NotUsable, match="only 0"):
                prepare(paths, root / "out", 1, "seed")


def test_the_drawn_questions_are_written_with_their_sha256(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    written(tmp_path, "dates__one", usable("é"))
    written(tmp_path, "dates__two", usable("b"), SESSION[:-1] + "9")
    out = tmp_path / "out"
    given = ["--records", str(tmp_path), "--folder", str(out), "--sessions", "1"]
    assert main(["prepare", *given, "--seed", "seed"]) == 0
    questions = (out / "questions.jsonl").read_bytes()
    assert [len(json.loads(line)["questions"]) for line in questions.splitlines()] == [10]
    printed = json.loads(capsys.readouterr().out)
    sha256 = hashlib.sha256(questions).hexdigest()
    assert printed == {"sessions": 1, "questions_sha256": sha256}


@pytest.mark.parametrize(
    ("line", "is_telling"),
    [
        ("a" * 38 + "42", True),
        ("a" * 37 + "42", False),
        ("a" * 118 + "42", True),
        ("a" * 119 + "42", False),
        # The digits have to stand in the half that is asked for.
        ("a" * 16 + "42" + "a" * 30, False),
        ("a" * 48, False),
    ],
)
def test_a_line_is_asked_about_when_its_second_half_holds_a_number(
    line: str, is_telling: bool
) -> None:
    output = f"exit code 0\nshort 42\n  {line}  \n"
    assert _telling_line(Command(1, "make", 0, output)) == (line if is_telling else None)


def test_a_line_is_asked_about_when_no_other_begins_with_the_same_half() -> None:
    line, half = "the build went to the folder number 7042", "the build went to the"
    third = f"{line}\nthe build went"
    assert _telling_line(Command(1, "make", 0, f"exit code 0\n{third}")) == line
    twice = f"exit code 0\n{line}\n{half} moon"
    assert _telling_line(Command(1, "make", 0, twice)) is None


def test_a_long_command_is_shown_by_its_start_on_one_line() -> None:
    assert shown("cat <<'E'\n\tone\nE") == "cat <<'E' one E"
    assert shown("é" * 101) == "é" * 100


def test_the_line_that_halter_adds_to_a_long_output_is_not_asked_about(tmp_path: Path) -> None:
    left_out = "[1422 bytes left out. The full output is in $HALTER_OUTPUTS/30.txt]"
    records = [usable("a"), usable("b")]
    for record in records:
        for line in record.lines:
            if line["type"] == "tool_call_finished":
                line["output"] = line["output"].replace("\n", f"\n{left_out}\n")
    paths = [
        written(tmp_path, f"dates__{at}", record, SESSION[:-1] + str(at))
        for at, record in enumerate(records)
    ]
    (asked,) = prepare(paths, tmp_path / "out", 1, "seed")
    assert all("the build of part" in question["text"] for question in asked["files"])
