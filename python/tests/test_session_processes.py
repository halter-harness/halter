"""Tests for ending a harness's session with everything it started."""

import os
import select
import subprocess
import sys
from pathlib import Path

import pytest

from halter_harness import session_processes
from halter_harness.session_processes import end_session

# Starts a process in a terminal session of its own, which starts one more and ends when it is told
# to orphan it. Those left hold the pipe that is their standard output, until nobody reads it.
FAMILY = """
import os, select, sys
def wait():
    waiting = select.poll()
    waiting.register(1, 0)
    waiting.poll()
if os.fork() == 0:
    os.setsid()
    if os.fork() == 0:
        os.write(1, b"x")
        wait()
        os._exit(0)
    if sys.argv[1] == "orphan":
        os._exit(0)
    wait()
    os._exit(0)
wait()
"""


def ended(pipe: int) -> bool:
    """Whether every process that held the other end of `pipe` has ended."""
    ready, _, _ = select.select([pipe], [], [], 2)
    return bool(ready) and os.read(pipe, 1) == b""


def test_a_session_ends_with_what_moved_away_and_what_was_orphaned(tmp_path: Path) -> None:
    for grandchild in ("kept", "orphan"):
        ours, theirs = tmp_path / f"{grandchild}-ours", tmp_path / f"{grandchild}-ours-too"
        families: list[tuple[subprocess.Popen[bytes], int]] = []
        try:
            for home in (ours, theirs):
                reading, writing = os.pipe()
                family = subprocess.Popen(
                    [sys.executable, "-ISc", FAMILY, grandchild],
                    env={"HOME": str(home)},
                    stdout=writing,
                )
                os.close(writing)
                families.append((family, reading))
                # The grandchild is there.
                assert os.read(reading, 1) == b"x"

            end_session(ours)
            assert ended(families[0][1]), grandchild
            assert families[1][0].poll() is None
            assert not select.select([families[1][1]], [], [], 0)[0]

            end_session(theirs, families[1][0].pid)
            assert ended(families[1][1]), grandchild
        finally:
            for family, reading in families:
                os.close(reading)
                family.wait()


def test_this_program_is_never_ended(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    signalled: list[int] = []
    monkeypatch.setattr(os, "kill", lambda process, _: signalled.append(process))
    monkeypatch.setattr(
        session_processes, "_processes", lambda: [(os.getpid(), 1, f"pytest HOME={tmp_path}")]
    )
    with pytest.raises(ValueError, match="home folder of this program"):
        end_session(tmp_path)
    assert signalled == []


def test_a_command_that_dropped_its_environment_goes_with_its_parent(tmp_path: Path) -> None:
    reading, writing = os.pipe()
    family = subprocess.Popen(
        [sys.executable, "-ISc", FAMILY, "kept"], env={"HOME": "/nonexistent"}, stdout=writing
    )
    os.close(writing)
    try:
        assert os.read(reading, 1) == b"x"
        end_session(tmp_path, family.pid)
        assert ended(reading)
    finally:
        os.close(reading)
        family.wait()
