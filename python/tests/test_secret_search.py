"""Tests for the search that keeps a key out of uploaded job files."""

import gzip
import os
from collections.abc import Sequence
from pathlib import Path
from typing import BinaryIO

import pytest

from halter_harness import secret_search
from halter_harness.secret_search import (
    Unreadable,
    files_holding,
    mask_secrets,
    secrets_from_settings,
)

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


def test_a_link_is_named_and_never_followed_or_read(tmp_path: Path):
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "model.env").write_text(f"DEEPSEEK_API_KEY={KEY}\n")
    agent = tmp_path / "jobs" / "task-1__abc" / "agent"
    agent.mkdir(parents=True)
    (agent / "trajectory.json").symlink_to(outside / "model.env")
    (agent / "planted-folder").symlink_to(outside)

    found = files_holding(tmp_path / "jobs", [KEY])

    assert found == ["task-1__abc/agent/planted-folder", "task-1__abc/agent/trajectory.json"]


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


def test_a_quoted_settings_value_is_searched_without_its_quotes(tmp_path: Path):
    settings = tmp_path / "model.env"
    settings.write_text(f'A="{KEY}"\nB=\'second-key\'\nC="half\n')

    assert secrets_from_settings(settings) == [KEY, "second-key", '"half']


def test_a_key_in_a_name_is_found_and_never_printed(tmp_path: Path):
    (tmp_path / "agent" / KEY).mkdir(parents=True)
    (tmp_path / "agent" / KEY / "out.txt").write_text(KEY)
    (tmp_path / f"log-{KEY}.txt").write_text("clean")

    found = files_holding(tmp_path, [KEY])

    assert found == ["agent/<key>", "agent/<key>/out.txt", "log-<key>.txt"]


def test_a_key_inside_a_packed_archive_is_found(tmp_path: Path):
    upload = tmp_path / "task-1__abc" / ".harbor-upload"
    upload.mkdir(parents=True)
    with gzip.open(upload / "trial.tar.gz", "wb") as archive:
        archive.write(b"agent/trajectory.json\0" + KEY.encode())

    assert files_holding(tmp_path, [KEY]) == ["task-1__abc/.harbor-upload/trial.tar.gz"]


def test_a_torn_archive_is_refused(tmp_path: Path):
    packed = gzip.compress(b"x" * 1000)
    (tmp_path / "trial.tar.gz").write_bytes(packed[: len(packed) // 2])

    with pytest.raises(Unreadable, match=r"trial.tar.gz could not be read: EOFError$"):
        files_holding(tmp_path, [KEY])


def test_a_file_removed_during_the_search_is_passed_over(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "gone-before-open.log").write_text(KEY)
    (tmp_path / "kept.log").write_text(KEY)
    open_file = os.open

    def remove_first(path: str, flags: int) -> int:
        if str(path).endswith("gone-before-open.log"):
            os.remove(path)
        return open_file(path, flags)

    monkeypatch.setattr(os, "open", remove_first)

    assert files_holding(tmp_path, [KEY]) == ["kept.log"]


def test_a_folder_removed_during_the_search_is_passed_over(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "task-1__abc").mkdir()
    (tmp_path / "kept.log").write_text(KEY)
    list_folder = os.scandir

    def gone(path: str) -> object:
        if str(path).endswith("task-1__abc"):
            raise FileNotFoundError(2, "No such file or directory", str(path))
        return list_folder(path)

    monkeypatch.setattr(os, "scandir", gone)

    assert files_holding(tmp_path, [KEY]) == ["kept.log"]


def test_a_file_that_cannot_be_read_is_refused_with_the_key_in_its_path_masked(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / KEY).mkdir()
    (tmp_path / KEY / "trial.log").write_text("clean")

    def refuse(path: object, flags: int) -> int:
        raise PermissionError(13, "Permission denied", str(path))

    monkeypatch.setattr(os, "open", refuse)

    with pytest.raises(Unreadable) as refusal:
        files_holding(tmp_path, [KEY])
    assert str(refusal.value) == f"{tmp_path}/<key>/trial.log could not be read: PermissionError"


def test_quotes_are_dropped_only_as_one_matching_pair(tmp_path: Path):
    settings = tmp_path / "model.env"
    settings.write_text('A=""\nB="\nC=\'mixed"\nD="x"\n')

    assert secrets_from_settings(settings) == ['"', "'mixed\"", "x"]


def test_comments_and_lines_without_a_value_are_left_out(tmp_path: Path):
    settings = tmp_path / "model.env"
    settings.write_text(f"# OLD_KEY=not-a-secret\nexport\nDEEPSEEK_API_KEY={KEY}\n")

    assert secrets_from_settings(settings) == [KEY]


def test_a_key_in_a_file_of_any_suffix_is_found(tmp_path: Path):
    for name in ("model.env", "notes.cfg", "trial.log", "no-suffix"):
        (tmp_path / name).write_text(KEY)

    assert files_holding(tmp_path, [KEY]) == ["model.env", "no-suffix", "notes.cfg", "trial.log"]


def regular_file_mode_for_everything(monkeypatch: pytest.MonkeyPatch, regular: Path) -> None:
    """Make every entry look like a regular file when listed, as if it changed after the look."""
    mode = os.stat(regular)
    monkeypatch.setattr(os, "lstat", lambda path, *args, **kwargs: mode)


def test_a_file_swapped_for_a_link_after_the_look_is_not_read(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "outside.env").write_text(KEY)
    jobs = tmp_path / "jobs"
    jobs.mkdir()
    (jobs / "trajectory.json").symlink_to(tmp_path / "outside.env")
    regular_file_mode_for_everything(monkeypatch, tmp_path / "outside.env")

    with pytest.raises(Unreadable, match=r"trajectory.json could not be read: OSError$"):
        files_holding(jobs, ["another-made-up-key"])


def test_a_file_swapped_for_a_pipe_after_the_look_is_read_without_blocking(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "regular").write_text("")
    jobs = tmp_path / "jobs"
    jobs.mkdir()
    os.mkfifo(jobs / "trial.log")
    regular_file_mode_for_everything(monkeypatch, tmp_path / "regular")

    assert files_holding(jobs, [KEY]) == []


def test_a_file_removed_before_its_look_is_passed_over(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "a-gone.log").write_text(KEY)
    (tmp_path / "b-kept.log").write_text(KEY)
    look = os.lstat

    def removed_first(path: str, *args: object, **kwargs: object) -> os.stat_result:
        if str(path).endswith("a-gone.log"):
            raise FileNotFoundError(2, "No such file or directory", str(path))
        return look(path)

    monkeypatch.setattr(os, "lstat", removed_first)

    assert files_holding(tmp_path, [KEY]) == ["b-kept.log"]


def test_a_file_that_cannot_be_looked_at_is_refused_by_name(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    (tmp_path / "trial.log").write_text("clean")
    look = os.lstat

    def refuse(path: str, *args: object, **kwargs: object) -> os.stat_result:
        if str(path).endswith("trial.log"):
            raise PermissionError(13, "Permission denied", str(path))
        return look(path)

    monkeypatch.setattr(os, "lstat", refuse)

    with pytest.raises(Unreadable, match=r"trial.log could not be read: PermissionError$"):
        files_holding(tmp_path, [KEY])


def test_each_key_in_a_plain_file_is_replaced_and_the_file_named(tmp_path: Path):
    agent = tmp_path / "checks-a" / "task-1__abc" / "agent"
    agent.mkdir(parents=True)
    (agent / "mini-swe-agent.txt").write_text(f"env:\nKEY={KEY}\nsecond-made-up-key and {KEY}\n")
    (agent / "command.txt").write_text("ls -la")

    masked = mask_secrets(tmp_path, [KEY, "second-made-up-key"])

    assert masked == ["checks-a/task-1__abc/agent/mini-swe-agent.txt"]
    assert (agent / "mini-swe-agent.txt").read_text() == "env:\nKEY=<key>\n<key> and <key>\n"
    assert (agent / "command.txt").read_text() == "ls -la"
    assert files_holding(tmp_path, [KEY, "second-made-up-key"]) == []
    assert sorted(path.name for path in agent.iterdir()) == ["command.txt", "mini-swe-agent.txt"]


def test_a_key_split_across_two_reads_is_replaced(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    monkeypatch.setattr(secret_search, "CHUNK_BYTES", 8)
    (tmp_path / "trial.log").write_text("x" * 13 + KEY + "y" * 5 + KEY)

    assert mask_secrets(tmp_path, [KEY]) == ["trial.log"]
    assert (tmp_path / "trial.log").read_text() == "x" * 13 + "<key>" + "y" * 5 + "<key>"


def test_a_replaced_file_keeps_its_mode(tmp_path: Path):
    log = tmp_path / "trial.log"
    log.write_text(KEY)
    log.chmod(0o640)

    mask_secrets(tmp_path, [KEY])

    assert log.stat().st_mode & 0o777 == 0o640


def test_a_file_without_a_key_is_left_untouched(tmp_path: Path):
    log = tmp_path / "trial.log"
    log.write_text("no key here")
    before = log.stat().st_ino

    assert mask_secrets(tmp_path, [KEY]) == []
    assert log.stat().st_ino == before


def test_a_link_a_packed_archive_and_a_key_in_a_name_are_left_for_the_search(tmp_path: Path):
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "model.env").write_text(f"DEEPSEEK_API_KEY={KEY}\n")
    jobs = tmp_path / "jobs"
    jobs.mkdir()
    (jobs / "trajectory.json").symlink_to(outside / "model.env")
    (jobs / "trial.log.gz").write_bytes(gzip.compress(KEY.encode()))
    (jobs / f"{KEY}.txt").write_text(KEY)

    assert mask_secrets(jobs, [KEY]) == []
    assert (outside / "model.env").read_text() == f"DEEPSEEK_API_KEY={KEY}\n"
    assert files_holding(jobs, [KEY]) == ["<key>.txt", "trajectory.json", "trial.log.gz"]


def test_a_file_that_cannot_be_rewritten_is_refused_and_left_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    log = tmp_path / "trial.log"
    log.write_text(KEY)

    def refuse(source: object, target: object, **descriptors: int) -> None:
        raise OSError(28, "No space left on device")

    monkeypatch.setattr("os.replace", refuse)

    with pytest.raises(Unreadable, match="trial.log could not be read: OSError$"):
        mask_secrets(tmp_path, [KEY])
    assert log.read_text() == KEY
    assert [path.name for path in tmp_path.iterdir()] == ["trial.log"]


def test_no_key_means_nothing_is_rewritten(tmp_path: Path):
    (tmp_path / "trial.log").write_text(KEY)

    assert mask_secrets(tmp_path, ["", ""]) == []
    assert (tmp_path / "trial.log").read_text() == KEY


def test_a_short_value_is_left_for_the_search_to_refuse(tmp_path: Path):
    (tmp_path / "result.json").write_text('{"model": "deepseek-flash"}')

    assert mask_secrets(tmp_path, ["deepseek-flash"]) == []
    assert (tmp_path / "result.json").read_text() == '{"model": "deepseek-flash"}'
    assert files_holding(tmp_path, ["deepseek-flash"]) == ["result.json"]


def test_a_key_inside_a_longer_key_leaves_no_part_of_the_longer_one(tmp_path: Path):
    (tmp_path / "trial.log").write_text(f"{KEY}-and-more")

    mask_secrets(tmp_path, [KEY, f"{KEY}-and-more"])

    assert (tmp_path / "trial.log").read_text() == "<key>"


def test_a_file_that_is_not_text_is_left_for_the_search_to_refuse(tmp_path: Path):
    for name, content in (
        ("archive.tar", b"\0\0" + KEY.encode()),
        ("data.bin", b"\xff" + KEY.encode()),
    ):
        (tmp_path / name).write_bytes(content)

    assert mask_secrets(tmp_path, [KEY]) == []
    assert files_holding(tmp_path, [KEY]) == ["archive.tar", "data.bin"]
    assert sorted(path.name for path in tmp_path.iterdir()) == ["archive.tar", "data.bin"]


def test_a_file_written_to_while_it_is_masked_is_refused_and_left_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    log = tmp_path / "job.log"
    log.write_text(f"{KEY}\n")
    write_masked = secret_search._write_masked

    def write_then_append(source: BinaryIO, target: BinaryIO, secrets: Sequence[bytes]) -> None:
        write_masked(source, target, secrets)
        with log.open("a") as more:
            more.write("one more line\n")

    monkeypatch.setattr(secret_search, "_write_masked", write_then_append)

    with pytest.raises(Unreadable, match="job.log changed while its key was replaced$"):
        mask_secrets(tmp_path, [KEY])
    assert log.read_text() == f"{KEY}\none more line\n"
    assert [path.name for path in tmp_path.iterdir()] == ["job.log"]


def test_a_folder_swapped_for_a_link_during_masking_never_leads_outside(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "model.env").write_text(f"DEEPSEEK_API_KEY={KEY}\n")
    jobs = tmp_path / "jobs"
    (jobs / "sub").mkdir(parents=True)
    (jobs / "big.log").write_text(KEY)
    write_masked = secret_search._write_masked

    def write_then_swap(source: BinaryIO, target: BinaryIO, secrets: Sequence[bytes]) -> None:
        write_masked(source, target, secrets)
        (jobs / "sub").rename(jobs / "sub.real")
        (jobs / "sub").symlink_to(outside)

    monkeypatch.setattr(secret_search, "_write_masked", write_then_swap)

    assert mask_secrets(jobs, [KEY]) == ["big.log"]
    assert (outside / "model.env").read_text() == f"DEEPSEEK_API_KEY={KEY}\n"
    assert [path.name for path in outside.iterdir()] == ["model.env"]


def test_a_masked_copy_already_in_place_is_refused_and_kept(tmp_path: Path):
    (tmp_path / "trial.log").write_text(KEY)
    (tmp_path / ".trial.log.masking").write_text("planted")

    with pytest.raises(Unreadable, match="trial.log could not be read: FileExistsError$"):
        mask_secrets(tmp_path, [KEY])
    assert (tmp_path / ".trial.log.masking").read_text() == "planted"
    assert (tmp_path / "trial.log").read_text() == KEY
