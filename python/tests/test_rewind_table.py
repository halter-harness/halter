"""Tests for the rewind table, with a small stand-in for the halter binary."""

import json
import sys
from pathlib import Path
from typing import Any

import pytest

from halter_harness import made_up_workspace, rewind_table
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
    Row,
    SizeResult,
    failed_calls,
    main,
    measure,
    outcome,
    snapshot_waits,
    table,
)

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
    told = {"fault": fault, "restores": RESTORES, "receipt": full_receipt(), "litters": None}
    told |= behaviour
    (program.parent / "behaviour.json").write_text(json.dumps(told), encoding="utf-8")
    return program


@pytest.fixture(autouse=True)
def _on_a_disk_that_minds_letter_case(monkeypatch: pytest.MonkeyPatch) -> None:
    # The stand-in puts back what a list says, which is the same on every system.
    monkeypatch.setattr(rewind_table, "changes", lambda: changes("linux"))
    monkeypatch.setattr(rewind_table, "prompts", lambda url: prompts(url, "linux"))


@pytest.fixture(autouse=True)
def _with_small_big_files(monkeypatch: pytest.MonkeyPatch) -> None:
    # The stand-in has no size limit, and git takes a while over big ones.
    monkeypatch.setattr(made_up_workspace, "_KIBIBYTES_IN_A_BIG_FILE", 1)


def test_a_halter_that_rewinds_as_designed_passes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    out = tmp_path / "out"
    arguments = ["--halter", str(halter(tmp_path)), "--out", str(out)]

    assert main([*arguments, "--files", str(FEWEST_FILES), str(FEWEST_FILES + 1)]) == 0

    said = capsys.readouterr().out
    assert "| The user edits a file while a command runs | damaged | damaged | damaged |" in said
    assert said.endswith("\nEverything went as the design says.\n")
    sizes = [json.loads(line) for line in (out / "sizes.jsonl").read_text().splitlines()]
    assert [size["files"] for size in sizes] == [FEWEST_FILES, FEWEST_FILES + 1]
    size = sizes[0]
    assert 0 < size["rewind_seconds"] < 60
    assert len(size["rows"]) == len(CHANGES)
    assert size["strays"] == size["not_undone"] == size["not_rewound_again"] == []
    # A wait before and after each of the 28 calls, but not after the one that was cut off, nor
    # before the first call of each of the five runs.
    assert len(size["later_waits"]) == 28 + 28 - 1 - 5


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

    assert main([*arguments, "--files", str(FEWEST_FILES)]) == 1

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
    assert f"\n{FEWEST_FILES} files: the undo left different: 'user-only.txt'\n" in said
    assert f"\n{FEWEST_FILES} files: no change explains: 'script.sh.bak'\n" in said
    assert "the second rewind left different" not in said
    assert said.endswith("\nNot everything went as the design says.\n")


def test_a_second_rewind_that_ends_elsewhere_is_said(tmp_path: Path) -> None:
    result = measure(halter(tmp_path, "then-forgets"), tmp_path / "out", FEWEST_FILES)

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
        measure(halter(tmp_path, fault), tmp_path / "out", FEWEST_FILES)


def test_a_halter_that_fails_is_said_and_makes_no_table(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    program = tmp_path / "halter"
    program.write_text("#!/bin/sh\nexit 9\n", encoding="utf-8")
    program.chmod(0o755)
    arguments = ["--halter", str(program), "--out", str(tmp_path / "out")]

    assert main([*arguments, "--files", str(FEWEST_FILES)]) == 1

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
    change = Change("a change", maker, ("folder",), Outcome.RESTORED)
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
    change = Change("a change", Maker.HALTER, ("one", "two"), Outcome.NAMED)
    before, worked = {"one": ONE, "two": ONE}, {"one": TWO, "two": TWO}

    def found(*named: str) -> Outcome:
        return outcome(change, before, worked, worked, receipt(left_alone=named))

    assert found("one", "two") is Outcome.NAMED
    assert found("one") is Outcome.MISSED
    half_back = {"one": ONE, "two": TWO}
    assert outcome(change, before, worked, half_back, receipt()) is Outcome.DAMAGED


def test_a_change_where_nothing_was_saved_yet_is_named() -> None:
    change = Change("a change", Maker.HALTER, ("src/one",), Outcome.NAMED)
    before, worked = {"src/one": ONE}, {"src/one": TWO}
    told = receipt()
    told["not_tracked"]["not_known"] = ["src"]
    assert outcome(change, before, worked, worked, told) is Outcome.NAMED


def test_a_deleted_folder_is_named_by_its_files() -> None:
    change = Change("a change", Maker.HALTER, ("one",), Outcome.NAMED)
    folder = Look("folder", 0o755, "")
    before = {"one": folder, "one/deep": folder, "one/deep/file": ONE}

    def found(before: dict[str, Look], *named: str) -> Outcome:
        return outcome(change, before, {}, {}, receipt(left_alone=named))

    assert found(before, "one/deep/file") is Outcome.NAMED
    assert found(before | {"one/file": ONE}, "one/deep/file") is Outcome.MISSED
    assert found({"one": folder}) is Outcome.MISSED


def test_a_change_the_session_did_not_make_is_no_outcome() -> None:
    change = Change("a change", Maker.HALTER, ("one",), Outcome.RESTORED)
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
    first, later = snapshot_waits(call_lines())
    assert first == pytest.approx(0.5)
    assert later == pytest.approx([0.25, 0.125, 0.125, 0.75, 0, 0], abs=1e-6)


def test_the_first_wait_after_a_resume_is_for_two_snapshots_and_is_left_out() -> None:
    lines = call_lines()
    lines.insert(4, {"ts": "2027-01-01T00:00:01.050Z", "type": "session_resumed"})

    first, later = snapshot_waits(lines)

    assert first == pytest.approx(0.5)
    assert later == pytest.approx([0.25, 0.125, 0.75, 0, 0], abs=1e-6)


def test_a_session_with_no_call_has_no_waits() -> None:
    with pytest.raises(SessionFailed, match="the session made no call"):
        snapshot_waits(call_lines()[:1])


def test_a_call_that_ended_badly_is_found_and_one_cut_off_is_not() -> None:
    assert failed_calls(call_lines()) == ["call_5", "call_8"]


def size(files: int, outcomes: list[Outcome], waits: list[float]) -> SizeResult:
    rows = tuple(
        Row(f"change {number}", found, Outcome.RESTORED) for number, found in enumerate(outcomes)
    )
    return SizeResult(
        files, rows, waits[0], tuple(waits[1:]), 3 * 1024 * 1024 // 2, 1.25, (), (), ()
    )


def test_the_table_has_a_column_for_each_size_and_counts_each_outcome() -> None:
    small = size(300, [Outcome.RESTORED, Outcome.RESTORED], [9.0, *(n / 100 for n in range(1, 41))])
    large = size(15_000, [Outcome.RESTORED, Outcome.DAMAGED], [30.0, 0.3, 0.1, 0.2])

    assert table([small, large]) == (
        "| Change | Expected | 300 files | 15,000 files |\n"
        "| --- | --- | --- | --- |\n"
        "| change 0 | restored | restored | restored |\n"
        "| change 1 | restored | restored | damaged |\n"
        "\n"
        "|  | 300 files | 15,000 files |\n"
        "| --- | --- | --- |\n"
        "| Restored | 2 | 1 |\n"
        "| Kept for the user | 0 | 0 |\n"
        "| Named as not restored | 0 | 0 |\n"
        "| Missed in silence | 0 | 0 |\n"
        "| Damaged | 0 | 1 |\n"
        "| First command waited for | 9.00 s | 30.00 s |\n"
        "| Later snapshot, median | 0.205 s | 0.200 s |\n"
        "| Later snapshot, 95th percentile | 0.380 s | 0.300 s |\n"
        "| Store | 1.5 MiB | 1.5 MiB |\n"
        "| Rewind | 1.25 s | 1.25 s |"
    )
    assert small.is_as_designed()
    assert not large.is_as_designed()
