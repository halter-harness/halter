"""Tests for reading Halter's checkpoint store, on stores that git makes."""

import json
import subprocess
from pathlib import Path

import pytest

from halter_harness.background_copy import CheckpointStore
from halter_harness.halter_session import SessionFailed


class MadeUpStore:
    """A checkpoint store in the home folder `home`."""

    def __init__(self, home: Path) -> None:
        self._folder = home / ".halter" / "checkpoints" / "one"
        self._folder.mkdir(parents=True)
        self.git("init", "--quiet", "--bare")

    def git(self, *arguments: str, given: str = "") -> str:
        who = ["-c", "user.name=example", "-c", "user.email=example"]
        command = ["git", f"--git-dir={self._folder}", *who, *arguments]
        ended = subprocess.run(command, input=given, check=True, capture_output=True, text=True)
        return ended.stdout.strip()

    def snapshot(self, files: int, **note: object) -> str:
        contents = self.git("hash-object", "-w", "--stdin", given="made up")
        names = "".join(f"100644 blob {contents}\tfile-{number}\n" for number in range(files))
        tree = self.git("mktree", given=names)
        return self.git("commit-tree", tree, "-m", json.dumps(note))


def test_the_newest_state_of_each_copy_is_found(tmp_path: Path) -> None:
    store = CheckpointStore(tmp_path)
    assert store.copies() == {}
    assert store.bytes_used() == 0

    made = MadeUpStore(tmp_path)
    assert store.copies() == {}
    first, second = made.snapshot(1), made.snapshot(2)
    made.git("update-ref", "refs/programs/a", first)
    made.git("update-ref", "refs/programs/b", second)
    made.git("update-ref", "refs/sessions/c", second)

    assert store.copies() == {"refs/programs/a": first, "refs/programs/b": second}
    assert store.files_in(second) == 2
    assert store.bytes_used() > 0


def test_a_snapshot_that_names_an_unknown_folder_is_not_whole(tmp_path: Path) -> None:
    store, made = CheckpointStore(tmp_path), MadeUpStore(tmp_path)

    assert not store.is_whole(made.snapshot(1, not_known=["src"]))
    assert store.is_whole(made.snapshot(1, not_known=[]))
    assert store.is_whole(made.snapshot(1))


def test_a_snapshot_that_is_not_there_is_a_failure(tmp_path: Path) -> None:
    MadeUpStore(tmp_path)
    with pytest.raises(SessionFailed, match="the checkpoint store can't be read: git ls-tree"):
        CheckpointStore(tmp_path).files_in("0" * 40)
