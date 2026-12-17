"""Tests for the search that keeps a key out of uploaded job files."""

import os
from pathlib import Path

import pytest

from halter_harness import secret_search
from halter_harness.secret_search import Unreadable, files_holding, secrets_from_settings

KEY = "made-up-model-key-0123456789"


def test_each_file_holding_a_key_is_named_relative_to_the_folder(tmp_path: Path):
    trial = tmp_path / "checks-a" / "task-1__abc" / "agent"
    trial.mkdir(parents=True)
    (trial / "trajectory.json").write_text(f'{{"env": "KEY={KEY}"}}')
    (trial / "command.txt").write_text("ls -la")
    (tmp_path / "checks-a" / "job.log").write_text(f"started with {KEY}\n")

    found = files_holding(tmp_path, [KEY])

    assert found == ["checks-a/job.log", "checks-a/task-1__abc/agent/trajectory.json"]


def test_no_file_is_named_when_no_key_is_written(tmp_path: Path):
    (tmp_path / "trial.log").write_text("made-up-model-key-012345678 is one short")

    assert files_holding(tmp_path, [KEY]) == []


def test_a_key_split_across_two_reads_is_found(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setattr(secret_search, "CHUNK_BYTES", 8)
    (tmp_path / "trial.log").write_text("x" * 13 + KEY + "y" * 5)

    assert files_holding(tmp_path, [KEY]) == ["trial.log"]


def test_a_one_character_key_split_across_reads_is_found(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setattr(secret_search, "CHUNK_BYTES", 4)
    (tmp_path / "trial.log").write_text("abcdefgZ")

    assert files_holding(tmp_path, ["Z"]) == ["trial.log"]


def test_any_of_several_keys_is_found(tmp_path: Path):
    (tmp_path / "trial.log").write_text("second-made-up-key")

    assert files_holding(tmp_path, [KEY, "second-made-up-key"]) == ["trial.log"]


def test_a_link_is_not_followed_or_read(tmp_path: Path):
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "model.env").write_text(f"DEEPSEEK_API_KEY={KEY}\n")
    jobs = tmp_path / "jobs"
    jobs.mkdir()
    (jobs / "planted").symlink_to(outside / "model.env")
    (jobs / "planted-folder").symlink_to(outside)

    assert files_holding(jobs, [KEY]) == []


def test_a_named_pipe_is_skipped_without_blocking(tmp_path: Path):
    os.mkfifo(tmp_path / "pipe")

    assert files_holding(tmp_path, [KEY]) == []


def test_a_file_that_cannot_be_opened_is_refused_by_name(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "trial.log").write_text("nothing here")

    def refuse(path: object, flags: int) -> int:
        raise PermissionError(13, "Permission denied", str(path))

    monkeypatch.setattr(os, "open", refuse)

    with pytest.raises(Unreadable, match=r"trial.log could not be read: PermissionError$"):
        files_holding(tmp_path, [KEY])


def test_a_folder_that_cannot_be_listed_is_refused_by_name(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "task-1__abc").mkdir()
    list_folder = os.scandir

    def refuse_trial(path: str) -> object:
        if str(path).endswith("task-1__abc"):
            raise PermissionError(13, "Permission denied", str(path))
        return list_folder(path)

    monkeypatch.setattr(os, "scandir", refuse_trial)

    with pytest.raises(Unreadable, match=r"task-1__abc could not be read: PermissionError$"):
        files_holding(tmp_path, [KEY])


def test_no_key_means_nothing_is_read(tmp_path: Path):
    (tmp_path / "trial.log").write_text("anything")

    assert files_holding(tmp_path, ["", ""]) == []


def test_settings_values_are_read_and_names_comments_and_blanks_left_out(tmp_path: Path):
    settings = tmp_path / "model.env"
    settings.write_text(f"# the model key\n\nDEEPSEEK_API_KEY={KEY}\nEMPTY=\nOTHER = two=parts \n")

    assert secrets_from_settings(settings) == [KEY, "two=parts"]


def test_a_missing_settings_file_is_refused_without_its_contents(tmp_path: Path):
    with pytest.raises(Unreadable, match=r"model.env could not be read: FileNotFoundError$"):
        secrets_from_settings(tmp_path / "model.env")
