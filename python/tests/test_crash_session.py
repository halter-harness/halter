"""Tests for running one scripted session: what goes wrong is said with the folder it is in."""

import re
from pathlib import Path

import pytest

from halter_harness import crash_session
from halter_harness.crash_session import Session
from halter_harness.halter_session import SessionFailed


def session(folder: Path, program: str = "exit 0") -> Session:
    """A session whose halter is the shell script `program`."""
    halter = folder / "halter"
    halter.write_text(f"#!/bin/sh\n{program}\n", encoding="utf-8")
    halter.chmod(0o755)
    made = Session(halter, folder, "http://127.0.0.1:9/v1", "localhost:9")
    made.set_up()
    return made


def test_what_halter_says_and_its_status_are_kept(tmp_path: Path) -> None:
    assert session(tmp_path, 'echo "$1"; echo trouble >&2; exit 7').run(None) == 7
    assert (tmp_path / "run.log").read_text(encoding="utf-8") == "run\ntrouble\n"


def test_halter_gets_no_variable_of_the_person_who_runs_the_table(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("MADE_UP_SECRET", "made-up")
    session(tmp_path, "env").run("before:4")
    names = {
        line.split("=")[0]
        for line in (tmp_path / "run.log").read_text(encoding="utf-8").splitlines()
    }
    # The shell adds a few of its own.
    assert names - {"PWD", "SHLVL", "_", "OLDPWD"} == {
        "PATH",
        "HOME",
        "EXAMPLE_API_KEY",
        "HALTER_CRASH_AT",
    }


def test_a_halter_that_hangs_is_killed_and_named(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(crash_session, "_HALTER_SECONDS", 0.05)
    hung = session(tmp_path, "exec sleep 30")
    with pytest.raises(SessionFailed, match=f"^halter run in {re.escape(str(tmp_path))}: .*timed"):
        hung.run(None)
    assert hung._program._running is not None
    assert hung._program._running.wait(3) < 0


def test_a_halter_that_is_not_there_is_named(tmp_path: Path) -> None:
    missing = Session(tmp_path / "missing", tmp_path, "http://127.0.0.1:9/v1", "localhost:9")
    missing.set_up()
    with pytest.raises(SessionFailed, match="^halter run in .*No such file"):
        missing.run(None)


@pytest.mark.parametrize("count", [0, 2])
def test_a_folder_that_holds_not_one_record_is_refused(tmp_path: Path, count: int) -> None:
    made = session(tmp_path)
    for number in range(count):
        folder = tmp_path / "sessions" / f"s{number}"
        folder.mkdir(parents=True)
        (folder / "record.jsonl").write_text("", encoding="utf-8")
    with pytest.raises(SessionFailed, match=f"holds {count} records and not one"):
        made.record()
