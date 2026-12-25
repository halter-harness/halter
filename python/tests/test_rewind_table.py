"""Tests for the rewind table, with a small stand-in for the halter binary."""

import json
import sys
from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest

from halter_harness import made_up_workspace, rewind_script, rewind_table, rewound_session
from halter_harness.halter_session import SessionFailed
from halter_harness.made_up_workspace import FEWEST_FILES, Look
from halter_harness.rewind_script import (
    CHANGES,
    Change,
    Maker,
    Outcome,
    changes,
    prompts,
)
from halter_harness.rewind_table import (
    ManyFiles,
    Row,
    SizeResult,
    count_many_files,
    main,
    measure,
    outcome,
    table,
)
from halter_harness.rewound_session import Session, Waits, failed_calls, snapshot_waits

RESTORES = [
    path
    for change in CHANGES
    if change.expected in (Outcome.RESTORED, Outcome.DAMAGED)
    for path in change.paths
]
LEFT_ALONE = [
    "data/second.bin",
    "build/one.o",
    "build/two.o",
    "other-session.txt",
    "cut-command.txt",
    "cut-user-1.txt",
    "cut-user-2.txt",
    "halter-then-user.txt",
    "user-then-halter.txt",
]


def receipt(**fields: Any) -> dict[str, Any]:
    """A receipt that names nothing but what `fields` give, by the receipt's own names."""
    lists = (
        "ignored_folders",
        "changed_large_files",
        "unreadable_files",
        "nested_repositories",
        "outside_folders",
    )
    return {
        "left_alone": [{"path": path} for path in fields.get("left_alone", [])],
        "not_tracked": {name: fields.get(name, []) for name in lists},
        "repository": fields.get("repository"),
        "outside": fields.get("outside", []),
    }


def full_receipt(**fields: Any) -> dict[str, Any]:
    """The receipt the design asks for, with `fields` in place of its own."""
    named = {
        "left_alone": LEFT_ALONE,
        "ignored_folders": ["build", "dist"],
        "changed_large_files": ["data/first.bin"],
        "unreadable_files": ["unreadable.txt"],
        "nested_repositories": ["vendor/library"],
        "outside_folders": ["/made-up/cache/project", "/made-up/temp/session"],
        "repository": {
            "before": {"commit": "2"},
            "now": {"commit": "1"},
            "other_references_changed": True,
        },
        "outside": [{"command": "curl '…?call=pay'", "hosts": ["localhost:1"]}],
    }
    return receipt(**(named | fields))


def halter(folder: Path, fault: str = "", **behaviour: Any) -> Path:
    """A program that rewinds as the design asks, but for `fault` and `behaviour`."""
    program = folder / "bin" / "halter"
    program.parent.mkdir()
    here = Path(__file__).parent
    source = (here / "made_up_rewinder.py").read_text(encoding="utf-8")
    # Without the site packages it starts in half the time.
    program.write_text(f"#!{sys.executable} -EsSB\n{source}", encoding="utf-8")
    program.chmod(0o755)
    (program.parent / "made_up_halter.py").write_bytes((here / "made_up_halter.py").read_bytes())
    told = {
        "fault": fault,
        "restores": RESTORES,
        "receipt": full_receipt(),
        "litters": None,
        "before_the_copy": 0,
        "asks": None,
        "loses_track": False,
    }
    told |= behaviour
    (program.parent / "behaviour.json").write_text(json.dumps(told), encoding="utf-8")
    return program


@pytest.fixture(autouse=True)
def _on_a_disk_that_minds_letter_case(monkeypatch: pytest.MonkeyPatch) -> None:
    # The stand-in puts back what a list says, which is the same on every system.
    monkeypatch.setattr(rewind_table, "changes", lambda: changes("linux"))
    monkeypatch.setattr(rewound_session, "prompts", lambda url: prompts(url, "linux"))


@pytest.fixture(autouse=True)
def _with_small_big_files(monkeypatch: pytest.MonkeyPatch) -> None:
    # The stand-in has no size limit, and git takes a while over big ones.
    monkeypatch.setattr(made_up_workspace, "_KIBIBYTES_IN_A_BIG_FILE", 1)


def test_a_halter_that_rewinds_as_designed_passes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    out = tmp_path / "out"
    arguments = ["--halter", str(halter(tmp_path)), "--out", str(out)]

    assert main([*arguments, "--files", str(FEWEST_FILES)]) == 0

    said = capsys.readouterr().out
    assert said.startswith(
        f"| Change | Expected | {FEWEST_FILES} files, whole | {FEWEST_FILES} files, early |\n"
    )
    assert "| The user edits a file while a command runs | damaged | damaged | damaged |" in said
    assert said.endswith("\nEverything went as the design says.\n")
    sizes = [json.loads(line) for line in (out / "sizes.jsonl").read_text().splitlines()]
    assert [size["files"] for size in sizes] == [FEWEST_FILES, FEWEST_FILES]
    assert [size["session"] for size in sizes] == ["whole", "early"]
    whole, early = sizes
    assert 0 < whole["copy_seconds"] < 60
    assert early["copy_seconds"] is None
    assert 0 < whole["rewind_seconds"] < 60
    assert len(whole["rows"]) == len(CHANGES)
    assert whole["strays"] == whole["not_undone"] == whole["not_rewound_again"] == []
    # Each of the 28 calls waits before it, the first call of each of the five runs apart, and
    # after it, but for the one that was cut off.
    assert len(whole["waits"]["after_resume"]) == 4
    assert len(whole["waits"]["before"]) == 28 - 5
    assert len(whole["waits"]["after"]) == 28 - 1
    # The run that is killed has copied everything by then too.
    assert whole["files_copied"] == [1, 2, 3, 4, 5]


def test_what_a_rewind_forgets_or_breaks_is_said(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    restores = [path for path in RESTORES if path != "edited.txt"]
    program = halter(
        tmp_path,
        "undo-forgets",
        restores=[*restores, "user-only.txt"],
        litters="script.sh.bak",
        receipt=full_receipt(nested_repositories=[]),
    )
    arguments = ["--halter", str(program), "--out", str(tmp_path / "out")]

    assert main([*arguments, "--files", str(FEWEST_FILES), "--sessions", "whole"]) == 1

    said = capsys.readouterr().out
    assert "| The edit tool changes a file | restored | missed in silence |" in said
    assert (
        "| A file in a nested repository changes | named as not restored | missed in silence |"
        in said
    )
    assert (
        "| The user edits a file Halter never touches, and creates one | kept for the user "
        "| damaged |" in said
    )
    assert f"\n{FEWEST_FILES} files, whole: the undo left different: 'user-only.txt'\n" in said
    assert f"\n{FEWEST_FILES} files, whole: no change explains: 'script.sh.bak'\n" in said
    assert "the second rewind left different" not in said
    assert said.endswith("\nNot everything went as the design says.\n")


def test_a_change_before_the_copy_may_be_named_and_one_after_it_may_not(tmp_path: Path) -> None:
    program = halter(
        tmp_path,
        before_the_copy=1,
        restores=[path for path in RESTORES if path not in ("edited.txt", "created.txt")],
        receipt=full_receipt(left_alone=[*LEFT_ALONE, "edited.txt", "created.txt"]),
    )

    result = measure(program, tmp_path / "out", FEWEST_FILES, Session.EARLY)

    edited, created, *_others = result.rows
    assert (edited.outcome, edited.before_the_copy) == (Outcome.NAMED, True)
    assert edited.is_as_designed()
    assert (created.outcome, created.before_the_copy) == (Outcome.NAMED, False)
    assert not created.is_as_designed()


def test_a_question_about_a_command_is_answered_with_yes(tmp_path: Path) -> None:
    program = halter(tmp_path, asks="remove")

    result = measure(program, tmp_path / "out", FEWEST_FILES, Session.EARLY)

    assert result.is_as_designed()
    assert (tmp_path / "out" / "run-1-answer-1.log").exists()


@pytest.mark.parametrize("loses_track", [False, True])
def test_many_files_written_at_once_are_rewound_after_the_whole_session(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, loses_track: bool
) -> None:
    monkeypatch.setattr(rewind_table, "MANY_FILES_AT", FEWEST_FILES)
    monkeypatch.setattr(rewind_table, "MANY_FILES", 30)
    monkeypatch.setattr(rewind_script, "MANY_FILES", 30)
    restores = [*RESTORES, "many-files/aaaa"]
    program = halter(tmp_path, restores=restores, loses_track=loses_track)

    result = measure(program, tmp_path / "out", FEWEST_FILES, Session.WHOLE)

    assert result.many_files == ManyFiles(removed=1, named=0, missed=29, lost_track=loses_track)
    assert not result.is_as_designed()


def test_a_large_command_that_goes_wrong_keeps_what_was_found_before_it(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(rewind_table, "MANY_FILES_AT", FEWEST_FILES)
    program = halter(tmp_path, "many-files-fail")
    arguments = ["--halter", str(program), "--out", str(tmp_path / "out")]

    assert main([*arguments, "--files", str(FEWEST_FILES), "--sessions", "whole"]) == 1

    said = capsys.readouterr().out
    assert "files written at once | these calls failed: ['many_files'] |" in said
    assert "| The edit tool changes a file | restored | restored |" in said
    assert said.endswith("\nNot everything went as the design says.\n")


def test_files_left_by_a_rewind_are_named_by_themselves_or_by_their_folder(tmp_path: Path) -> None:
    folder = tmp_path / "many-files"
    folder.mkdir()
    for name in ("one", "two"):
        (folder / name).touch()

    def named(receipt: dict[str, Any]) -> int:
        return count_many_files(folder, receipt, lost_track=True).named

    assert named(receipt()) == 0
    assert named(receipt(left_alone=["many-files/two"])) == 1
    assert named(receipt(ignored_folders=["many-files"])) == 2


def test_a_second_rewind_that_ends_elsewhere_is_said(tmp_path: Path) -> None:
    result = measure(
        halter(tmp_path, "then-forgets"), tmp_path / "out", FEWEST_FILES, Session.EARLY
    )

    assert result.not_undone == ()
    assert "edited.txt" in result.not_rewound_again
    assert not result.is_as_designed()


@pytest.mark.parametrize(
    ("fault", "problem"),
    [
        ("never-dies", "Halter was not killed: see .*run-4.log"),
        ("second-fails", "the second session failed: see .*other.log"),
        ("call-fails", r"these calls failed: \['rename'\]"),
        ("snapshot-fails", "a snapshot failed: .*'made up'"),
    ],
)
def test_a_session_that_goes_wrong_makes_no_table(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], fault: str, problem: str
) -> None:
    with pytest.raises(SessionFailed, match=problem):
        measure(halter(tmp_path, fault), tmp_path / "out", FEWEST_FILES, Session.EARLY)


def test_a_halter_that_fails_is_said_and_makes_no_table(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    program = tmp_path / "halter"
    program.write_text("#!/bin/sh\nexit 9\n", encoding="utf-8")
    program.chmod(0o755)
    arguments = ["--halter", str(program), "--out", str(tmp_path / "out")]

    assert main([*arguments, "--files", str(FEWEST_FILES), "--sessions", "whole"]) == 1

    said = capsys.readouterr()
    assert said.out == ""
    assert "halter-rewind-table: halter exits with 9: see " in said.err


@pytest.mark.parametrize(
    ("arguments", "problem"),
    [
        (["--files", str(FEWEST_FILES - 1)], f"a workspace has at least {FEWEST_FILES} files"),
        (["--out", "."], ". is there already"),
    ],
)
def test_a_run_that_cannot_start_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], arguments: list[str], problem: str
) -> None:
    with pytest.raises(SystemExit):
        main(["--halter", "halter", "--out", str(tmp_path / "out"), *arguments])
    assert problem in capsys.readouterr().err


ONE, TWO, THREE = (Look("file", 0o644, holds) for holds in ("one", "two", "three"))


@pytest.mark.parametrize(
    ("maker", "after", "left_alone", "expected"),
    [
        (Maker.HALTER, ONE, [], Outcome.RESTORED),
        (Maker.HALTER, TWO, ["folder/file"], Outcome.NAMED),
        (Maker.HALTER, TWO, ["folder"], Outcome.NAMED),
        (Maker.HALTER, TWO, ["folder/file.txt", "fold"], Outcome.MISSED),
        (Maker.HALTER, THREE, ["folder/file"], Outcome.DAMAGED),
        (Maker.HALTER, None, [], Outcome.DAMAGED),
        (Maker.USER, TWO, [], Outcome.KEPT),
        (Maker.USER, TWO, ["folder/file"], Outcome.NAMED),
        (Maker.USER, ONE, [], Outcome.DAMAGED),
        (Maker.USER_NEAR_HALTER, TWO, ["folder/file"], Outcome.KEPT),
        (Maker.USER_NEAR_HALTER, TWO, [], Outcome.MISSED),
        (Maker.USER_NEAR_HALTER, ONE, ["folder/file"], Outcome.DAMAGED),
    ],
)
def test_an_outcome_follows_from_the_files_and_the_receipt(
    maker: Maker, after: Look | None, left_alone: list[str], expected: Outcome
) -> None:
    change = Change("a change", maker, ("folder",), Outcome.RESTORED, "a_call")
    left = {} if after is None else {"folder/file": after}

    found = outcome(
        change,
        {"folder/file": ONE, "folder-2": ONE},
        {"folder/file": TWO, "folder-2": TWO},
        left | {"folder-2": THREE},
        receipt(left_alone=left_alone),
    )

    assert found is expected


def test_a_change_of_many_paths_is_named_only_when_each_is() -> None:
    change = Change("a change", Maker.HALTER, ("one", "two"), Outcome.NAMED, "a_call")
    before, worked = {"one": ONE, "two": ONE}, {"one": TWO, "two": TWO}

    def found(*named: str) -> Outcome:
        return outcome(change, before, worked, worked, receipt(left_alone=named))

    assert found("one", "two") is Outcome.NAMED
    assert found("one") is Outcome.MISSED


@pytest.mark.parametrize(
    ("left_alone", "expected"),
    [([], Outcome.DAMAGED), (["one"], Outcome.DAMAGED), (["two"], Outcome.NAMED)],
)
def test_a_change_put_back_in_part_is_named_when_the_rest_is(
    left_alone: list[str], expected: Outcome
) -> None:
    change = Change("a change", Maker.HALTER, ("one", "two"), Outcome.RESTORED, "a_call")
    before, worked = {"one": ONE, "two": ONE}, {"one": TWO, "two": TWO}
    half_back = {"one": ONE, "two": TWO}
    told = receipt(left_alone=left_alone)
    assert outcome(change, before, worked, half_back, told) is expected


def test_a_renamed_file_that_is_gone_under_both_names_is_damaged() -> None:
    change = Change("a rename", Maker.HALTER, ("old", "new"), Outcome.RESTORED, "a_call")
    told = receipt(left_alone=["old"])
    assert outcome(change, {"old": ONE}, {"new": ONE}, {}, told) is Outcome.DAMAGED
    assert outcome(change, {"old": ONE}, {"new": ONE, "old": TWO}, {"old": TWO}, told) is (
        Outcome.DAMAGED
    )
    # What the change itself made anew may go.
    assert outcome(change, {"old": ONE}, {"new": TWO}, {}, told) is Outcome.NAMED


def test_a_change_where_nothing_was_saved_yet_is_named() -> None:
    change = Change("a change", Maker.HALTER, ("src/one",), Outcome.NAMED, "a_call")
    before, worked = {"src/one": ONE}, {"src/one": TWO}
    told = receipt()
    told["not_tracked"]["not_known"] = ["src"]
    assert outcome(change, before, worked, worked, told) is Outcome.NAMED


def test_a_name_with_a_newline_is_named_as_a_receipt_writes_it() -> None:
    change = Change("a change", Maker.HALTER, ("two\nlines",), Outcome.RESTORED, "a_call")
    worked = {"two\nlines": ONE}
    told = receipt(left_alone=["two\\x0alines"])
    assert outcome(change, {}, worked, worked, told) is Outcome.NAMED


def test_a_deleted_folder_is_named_by_its_files() -> None:
    change = Change("a change", Maker.HALTER, ("one",), Outcome.NAMED, "a_call")
    folder = Look("folder", 0o755, "")
    before = {"one": folder, "one/deep": folder, "one/deep/file": ONE}

    def found(before: dict[str, Look], *named: str) -> Outcome:
        return outcome(change, before, {}, {}, receipt(left_alone=named))

    assert found(before, "one/deep/file") is Outcome.NAMED
    assert found(before | {"one/file": ONE}, "one/deep/file") is Outcome.MISSED
    assert found({"one": folder}) is Outcome.MISSED


def test_a_change_the_session_did_not_make_is_no_outcome() -> None:
    change = Change("a change", Maker.HALTER, ("one",), Outcome.RESTORED, "a_call")
    with pytest.raises(SessionFailed, match="the session did not do this: a change"):
        outcome(change, {"one": ONE}, {"one": ONE}, {"one": ONE}, receipt())


@pytest.mark.parametrize(
    ("change", "fields"),
    [
        ("git commit moves the branch", {"repository": None}),
        ("A file is written to the session's temporary folder", {"outside_folders": []}),
        (
            "A file is written to the session's temporary folder",
            {"outside_folders": ["/made-up/cache/project"]},
        ),
        ("curl reaches a service", {"outside": []}),
        ("curl reaches a service", {"outside": [{"command": "x?call=pay", "hosts": []}]}),
        ("curl reaches a service", {"outside": [{"command": "x", "hosts": ["localhost:1"]}]}),
        (
            "git commit moves the branch",
            {
                "repository": {
                    "before": {"commit": "1"},
                    "now": {"commit": "2"},
                    "other_references_changed": False,
                }
            },
        ),
        (
            "git commit moves the branch",
            {
                "repository": {
                    "before": {"commit": "1"},
                    "now": {"commit": "1"},
                    "other_references_changed": True,
                }
            },
        ),
    ],
)
def test_what_happens_beside_the_files_has_to_be_named_in_full(
    change: str, fields: dict[str, Any]
) -> None:
    [row] = [made for made in CHANGES if made.what.startswith(change)]
    before, worked = {".git/HEAD": ONE}, {".git/HEAD": TWO}

    assert outcome(row, before, worked, worked, full_receipt()) is Outcome.NAMED
    assert outcome(row, before, worked, worked, full_receipt(**fields)) is Outcome.MISSED


def test_only_a_mac_has_the_rename_that_changes_letter_case() -> None:
    def commands(system: str) -> list[Any]:
        steps = [step for steps in prompts("http://localhost:1", system) for step in steps]
        return [step.call.input for step in steps]

    assert len(changes("darwin")) == len(changes("linux")) + 1
    assert changes("darwin")[-1].expected is Outcome.MISSED
    [more] = [command for command in commands("darwin") if command not in commands("linux")]
    assert more == {"command": "mv letter-case.txt Letter-Case.txt"}


def call_lines() -> list[dict[str, Any]]:
    """The record of a call that ran for 100 ms, one that failed and one that was cut off."""
    ended = "tool_call_finished"
    lines: list[dict[str, Any]] = [
        {"ts": "00.000", "type": "assistant_message"},
        {"ts": "00.500", "type": "tool_call_started"},
        {"ts": "00.850", "type": ended, "status": "completed", "exit_code": 0, "duration_ms": 100},
        {"ts": "01.000", "type": "assistant_message"},
        {"ts": "01.125", "type": "tool_call_started"},
        {"ts": "01.250", "type": ended, "status": "completed", "exit_code": 1, "duration_ms": 0},
        {"ts": "02.000", "type": "tool_call_started"},
        {"ts": "09.000", "type": ended, "status": "unknown", "exit_code": None},
        {"ts": "09.000", "type": ended, "status": "failed", "exit_code": None, "duration_ms": 0},
        {"ts": "09.000", "type": ended, "status": "completed", "exit_code": None, "duration_ms": 0},
    ]
    return [
        line | {"ts": f"2027-01-01T00:00:{line['ts']}Z", "call_id": f"call_{number}"}
        for number, line in enumerate(lines)
    ]


def test_the_wait_for_a_snapshot_leaves_out_what_the_call_took() -> None:
    waits = snapshot_waits(call_lines())
    assert waits.first == pytest.approx(0.5)
    assert waits.after_resume == ()
    assert waits.before == pytest.approx([0.125, 0.75], abs=1e-6)
    assert waits.after == pytest.approx([0.25, 0.125, 0, 0], abs=1e-6)


def test_the_first_wait_after_a_resume_is_kept_apart() -> None:
    lines = call_lines()
    lines.insert(4, {"ts": "2027-01-01T00:00:01.050Z", "type": "session_resumed"})

    waits = snapshot_waits(lines)

    assert waits.first == pytest.approx(0.5)
    assert waits.after_resume == pytest.approx([0.075], abs=1e-6)
    assert waits.before == pytest.approx([0.75], abs=1e-6)
    assert waits.after == pytest.approx([0.25, 0.125, 0, 0], abs=1e-6)


def test_a_session_with_no_call_has_no_waits() -> None:
    with pytest.raises(SessionFailed, match="the session made no call"):
        snapshot_waits(call_lines()[:1])


def test_a_call_that_ended_badly_is_found_and_one_cut_off_is_not() -> None:
    assert failed_calls(call_lines()) == ["call_5", "call_8"]


def size(files: int, outcomes: list[Outcome], before: list[float], **found: Any) -> SizeResult:
    rows = tuple(
        Row(f"change {number}", found, Outcome.RESTORED) for number, found in enumerate(outcomes)
    )
    result = SizeResult(
        files=files,
        session=Session.WHOLE,
        rows=rows,
        waits=Waits(9.0, (0.5, 1.5), tuple(before), (0.3, 0.1, 0.2)),
        copy_seconds=81.25,
        files_copied=(12_000,),
        store_bytes=3 * 1024 * 1024 // 2,
        rewind_seconds=1.25,
        strays=(),
        not_undone=(),
        not_rewound_again=(),
    )
    return replace(result, **found)


def test_the_table_has_a_column_for_each_session_and_counts_each_outcome() -> None:
    waits = [n / 100 for n in range(40, 0, -1)]
    many = ManyFiles(removed=99_000, named=1_000, missed=0, lost_track=True)
    whole = size(100_000, [Outcome.RESTORED, Outcome.RESTORED], waits, many_files=many)
    early = size(
        100_000,
        [Outcome.NAMED, Outcome.DAMAGED],
        [0.3, 0.1, 0.2],
        session=Session.EARLY,
        copy_seconds=None,
        files_copied=(12_000, 100_000),
    )
    rows = (replace(early.rows[0], before_the_copy=True), early.rows[1])

    assert table([whole, replace(early, rows=rows)]) == (
        "| Change | Expected | 100,000 files, whole | 100,000 files, early |\n"
        "| --- | --- | --- | --- |\n"
        "| change 0 | restored | restored | named as not restored, before the copy |\n"
        "| change 1 | restored | restored | damaged |\n"
        "\n"
        "|  | 100,000 files, whole | 100,000 files, early |\n"
        "| --- | --- | --- |\n"
        "| Restored | 2 | 0 |\n"
        "| Kept for the user | 0 | 0 |\n"
        "| Named as not restored | 0 | 1 |\n"
        "| Missed in silence | 0 | 0 |\n"
        "| Damaged | 0 | 1 |\n"
        "| First command waited for | 9.00 s | 9.00 s |\n"
        "| First command after a resume, longest | 1.50 s | 1.50 s |\n"
        "| Later wait before a call, median | 0.205 s | 0.200 s |\n"
        "| Later wait before a call, 95th percentile | 0.380 s | 0.300 s |\n"
        "| Wait after a call, median | 0.200 s | 0.200 s |\n"
        "| Wait after a call, 95th percentile | 0.300 s | 0.300 s |\n"
        "| Workspace copied after | 81.2 s |  |\n"
        "| Files copied at the end of each run | 12,000 | 12,000, 100,000 |\n"
        "| Store | 1.5 MiB | 1.5 MiB |\n"
        "| Rewind | 1.25 s | 1.25 s |\n"
        "| 100,000 files written at once | 99,000 removed, 1,000 named, 0 missed, "
        "snapshot of a part of the workspace |  |"
    )
    assert whole.is_as_designed()
    assert not early.is_as_designed()


def test_a_large_command_that_leaves_a_file_in_silence_is_not_as_designed() -> None:
    many = ManyFiles(removed=99_999, named=0, missed=1, lost_track=False)
    result = size(100_000, [Outcome.RESTORED], [0.1], many_files=many)
    assert not result.is_as_designed()
    assert "| 99,999 removed, 0 named, 1 missed, snapshot of the whole workspace |" in table(
        [result]
    )


@pytest.mark.parametrize("found", ["strays", "not_undone", "not_rewound_again"])
def test_one_path_that_is_not_accounted_for_is_not_as_designed(found: str) -> None:
    assert size(300, [Outcome.RESTORED], [0.1]).is_as_designed()
    assert not size(300, [Outcome.RESTORED], [0.1], **{found: ("a",)}).is_as_designed()
