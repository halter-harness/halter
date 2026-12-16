"""Tests for the guard on files read from a trial's folder."""

import os
from pathlib import Path

from halter_harness.trial_files import unreadable_reason


def test_a_plain_file_inside_the_folder_may_be_read(tmp_path: Path) -> None:
    (tmp_path / "record.jsonl").write_bytes(b"1234")
    assert unreadable_reason(tmp_path / "record.jsonl", tmp_path, 4) is None


def test_a_file_above_the_byte_limit_is_refused(tmp_path: Path) -> None:
    (tmp_path / "record.jsonl").write_bytes(b"12345")
    assert unreadable_reason(tmp_path / "record.jsonl", tmp_path, 4) == "holds more than 4 bytes"


def test_a_pipe_is_refused_without_opening_it(tmp_path: Path) -> None:
    os.mkfifo(tmp_path / "record.jsonl")
    assert unreadable_reason(tmp_path / "record.jsonl", tmp_path, 4) == "is not a plain file"


def test_a_folder_is_refused(tmp_path: Path) -> None:
    (tmp_path / "record.jsonl").mkdir()
    assert unreadable_reason(tmp_path / "record.jsonl", tmp_path, 4) == "is not a plain file"


def test_a_link_out_of_the_folder_is_refused(tmp_path: Path) -> None:
    trial = tmp_path / "trial"
    trial.mkdir()
    (tmp_path / "secret").write_text("x")
    (trial / "record.jsonl").symlink_to(tmp_path / "secret")
    assert unreadable_reason(trial / "record.jsonl", trial, 4) == "links outside the trial's folder"


def test_a_missing_file_says_why_it_cant_be_read(tmp_path: Path) -> None:
    found = unreadable_reason(tmp_path / "record.jsonl", tmp_path, 4)
    assert found is not None
    assert found.startswith("can't be read: ")
