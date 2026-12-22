"""Tests for the crash table, with a small stand-in for the halter binary."""

import json
import sys
from pathlib import Path

import pytest

from halter_harness import crash_table
from halter_harness.crash_table import KillPoint, PointResult, at_point, kill_points, main, table
from halter_harness.halter_session import SessionFailed

STAND_IN = Path(__file__).with_name("made_up_halter.py")


def halter(folder: Path, fault: str = "") -> Path:
    """A program that behaves as halter does, but for `fault`."""
    program = folder / "bin" / "halter"
    program.parent.mkdir()
    source = STAND_IN.read_text(encoding="utf-8")
    # Without the site packages it starts in half the time.
    program.write_text(f"#!{sys.executable} -IS\n{source}", encoding="utf-8")
    program.chmod(0o755)
    (program.parent / "fault").write_text(fault, encoding="utf-8")
    return program


def test_the_points_are_each_line_but_the_first_and_each_payment(tmp_path: Path) -> None:
    points = kill_points(halter(tmp_path), tmp_path / "out")

    names = [point.name for point in points]
    # The session has 1 prompt, 9 calls of 3 lines, the last reply and the end.
    assert names[:4] == ["before:1", "after:1", "before:2", "after:2"]
    assert len(names) == len(set(names)) == 2 * (1 + 9 * 3 + 1 + 1) + 5
    assert points[4] == KillPoint("before:3", "just before tool_call_started of a payment", None)
    assert points[-1] == KillPoint(
        "during:pay_p5", "while a payment's request is on its way", "pay_p5"
    )
    kinds = {point.kind for point in points}
    assert "just after tool_call_finished of an edit" in kinds
    assert "just before tool_call_started of a file command" in kinds
    assert "just after prompt_ended" in kinds


def test_no_table_is_made_when_the_session_fails_with_no_kill(tmp_path: Path) -> None:
    with pytest.raises(SessionFailed, match="with no kill Halter exits with 1"):
        kill_points(halter(tmp_path, "fails"), tmp_path / "out")


@pytest.mark.parametrize("fault", ["forgets-a-payment", "forgets-the-edits"])
def test_no_table_is_made_when_the_session_goes_wrong_with_no_kill(
    tmp_path: Path, fault: str
) -> None:
    with pytest.raises(SessionFailed, match="with no kill the session pays"):
        kill_points(halter(tmp_path, fault), tmp_path / "out")


@pytest.mark.parametrize(
    ("name", "call", "paid_at_kill", "unknown_and_paid", "unknown_and_not_paid"),
    [
        ("before:1", None, 0, 0, 0),
        ("after:1", None, 0, 0, 0),
        ("after:3", None, 0, 0, 1),
        ("during:pay_p2", "pay_p2", 1, 1, 0),
        ("before:4", None, 1, 1, 0),
        ("after:29", None, 5, 0, 0),
        ("after:30", None, 5, 0, 0),
    ],
)
def test_a_session_killed_at_a_point_is_resumed_and_counted(
    tmp_path: Path,
    name: str,
    call: str | None,
    paid_at_kill: int,
    unknown_and_paid: int,
    unknown_and_not_paid: int,
) -> None:
    result = at_point(halter(tmp_path), tmp_path / "out", KillPoint(name, "a kind", call))

    assert result == PointResult(
        point=name,
        kind="a kind",
        paid_at_kill=paid_at_kill,
        unknown_and_paid=unknown_and_paid,
        unknown_and_not_paid=unknown_and_not_paid,
        paid_once=5,
        broken=(),
    )


def test_a_payment_sent_again_by_the_resume_is_found(tmp_path: Path) -> None:
    point = KillPoint("before:4", "a kind", None)

    result = at_point(halter(tmp_path, "runs-again"), tmp_path / "out", point)

    assert result.paid_once == 4
    assert result.broken == (
        "pay_p1 sent POST p1 2 times",
        "pay_p1 has the results ['completed'] and not one unknown",
        "p1 was paid 2 times",
    )


@pytest.mark.parametrize(
    ("fault", "problem"),
    [
        ("never-dies", "Halter was not killed. Was it built with its crash points?"),
        ("breaks-the-record", "the record cannot be read: "),
    ],
)
def test_a_point_that_cannot_be_judged_says_why(tmp_path: Path, fault: str, problem: str) -> None:
    result = at_point(
        halter(tmp_path, fault), tmp_path / "out", KillPoint("before:4", "a kind", None)
    )

    [said] = result.broken
    assert said.startswith(problem)
    assert result == PointResult("before:4", "a kind", 0, 0, 0, 0, (said,))


def test_a_folder_the_session_left_in_the_workspace_is_found(tmp_path: Path) -> None:
    point = KillPoint("before:4", "a kind", None)

    result = at_point(halter(tmp_path, "leaves-a-folder"), tmp_path / "out", point)

    assert result.broken == ("left-over holds 'no text: not a file'",)


def test_a_payment_that_was_never_made_is_found(tmp_path: Path) -> None:
    point = KillPoint("before:4", "a kind", None)

    result = at_point(halter(tmp_path, "forgets-a-payment"), tmp_path / "out", point)

    assert result.paid_once == 4
    assert result.broken == ("p3 was paid 0 times",)


@pytest.mark.parametrize("name", ["after:12", "before:13"])
def test_a_file_command_that_was_cut_off_is_told_what_it_changed(tmp_path: Path, name: str) -> None:
    result = at_point(halter(tmp_path), tmp_path / "out", KillPoint(name, "a kind", None))

    assert result.broken == ()


def test_a_result_that_names_no_file_for_a_made_one_is_found(tmp_path: Path) -> None:
    point = KillPoint("before:13", "a kind", None)

    result = at_point(halter(tmp_path, "names-no-files"), tmp_path / "out", point)

    [said] = result.broken
    assert said.startswith("write_report is unknown and does not say: ")


def test_a_file_that_misses_its_edit_is_found(tmp_path: Path) -> None:
    point = KillPoint("before:4", "a kind", None)

    result = at_point(halter(tmp_path, "forgets-the-edits"), tmp_path / "out", point)

    assert [text.split(" holds ")[0] for text in result.broken] == ["notes.md"]


def made_up(point: str, kind: str, paid_at_kill: int, *broken: str) -> PointResult:
    return PointResult(point, kind, paid_at_kill, 1, 0, 4 if broken else 5, broken)


def test_the_table_has_a_row_for_each_kind_of_point() -> None:
    results = [
        made_up("before:4", "early", 3),
        made_up("after:9", "late", 5),
        made_up("before:8", "early", 1, "a call ran twice"),
    ]

    assert table(results).splitlines()[2:] == [
        "| early | 2 | 1 to 3 | 2 | 0 | 1 | 1 |",
        "| late | 1 | 5 to 5 | 1 | 0 | 1 | 0 |",
    ]


def two_points(monkeypatch: pytest.MonkeyPatch) -> None:
    """Have the command kill at two points only, since each one starts two processes."""
    points = [
        KillPoint("before:4", "early", None),
        KillPoint("during:pay_p2", "on its way", "pay_p2"),
    ]
    monkeypatch.setattr(crash_table, "kill_points", lambda _halter, _folder: points)


def test_the_command_writes_each_point_and_says_every_rule_held(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    two_points(monkeypatch)
    out = tmp_path / "out"

    status = main(["--halter", str(halter(tmp_path)), "--out", str(out)])

    said = capsys.readouterr().out
    assert status == 0
    assert said.endswith("\n\n2 kill points. Every rule held.\n")
    points = [json.loads(line) for line in (out / "points.jsonl").read_text().splitlines()]
    assert [point["point"] for point in points] == ["before:4", "during:pay_p2"]
    assert (out / "before-4" / "ledger.jsonl").exists()


def test_the_command_fails_and_names_the_point_when_a_rule_broke(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    two_points(monkeypatch)
    program = halter(tmp_path, "runs-again")

    status = main(["--halter", str(program), "--out", str(tmp_path / "out"), "--at-once", "1"])

    said = capsys.readouterr().out
    assert status == 1
    assert "\nbefore:4: pay_p1 sent POST p1 2 times\n" in said
    assert said.endswith("2 kill points. A rule broke.\n")


def test_the_command_says_why_no_table_could_be_made(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    status = main(["--halter", str(halter(tmp_path, "fails")), "--out", str(tmp_path / "out")])

    assert status == 1
    assert capsys.readouterr().err.startswith("halter-crash-table: with no kill Halter exits")


def test_a_folder_that_is_there_already_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    with pytest.raises(SystemExit):
        main(["--halter", "halter", "--out", str(tmp_path)])
    assert "is there already" in capsys.readouterr().err
