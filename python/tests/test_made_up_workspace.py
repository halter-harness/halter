"""Tests for the made-up workspace and for looking at what every path in one is."""

import subprocess
from pathlib import Path

import pytest

from halter_harness.made_up_workspace import FEWEST_FILES, MEBIBYTE, Look, look, make_workspace


def plain_files(looks: dict[str, Look]) -> dict[str, Look]:
    """The files that are not a repository's own."""
    return {
        path: found
        for path, found in looks.items()
        if found.kind == "file" and ".git" not in Path(path).parts
    }


def test_a_workspace_has_the_files_asked_for_and_is_the_same_each_time(tmp_path: Path) -> None:
    # A hundred and one plain source files take a second folder.
    for name in ("one", "two"):
        make_workspace(tmp_path / name, FEWEST_FILES + 101)

    one, two = (plain_files(look(tmp_path / name)) for name in ("one", "two"))

    assert len(one) == FEWEST_FILES + 101
    assert one == two
    assert {"source/part-0000/file-99.txt", "source/part-0001/file-00.txt"} <= one.keys()
    assert len({found.holds for path, found in one.items() if path.startswith("source/")}) == 101


def test_a_workspace_holds_what_makes_a_rewind_hard(tmp_path: Path) -> None:
    make_workspace(tmp_path, FEWEST_FILES)

    found = look(tmp_path)
    assert found["keys/deleted.pem"].mode == found["keys/opened.pem"].mode == 0o600
    assert found["link"] == Look("link", 0, "link-before.txt")
    assert found["empty"].kind == "folder"
    assert not any(path.startswith("empty/") for path in found)
    assert (tmp_path / "data/first.bin").stat().st_size == 12 * MEBIBYTE
    assert b"\r\n" in (tmp_path / "windows.txt").read_bytes()

    def git(folder: str, *arguments: str) -> list[str]:
        command = ["git", "-C", str(tmp_path / folder), *arguments]
        return subprocess.run(command, capture_output=True, check=True, text=True).stdout.split()

    tracked = git(".", "ls-files")
    assert "windows.txt" in tracked
    assert not {".env", "build/one.o", "dist/package.txt"} & set(tracked)
    assert git("vendor/library", "ls-files") == ["library.py"]
    assert git(".", "branch", "--format=%(refname:short)") == ["main", "spare"]
    assert git(".", "rev-list", "--count", "HEAD") == ["1"]
    # Git must not pack in the background while the workspace is looked at.
    for repository in (".", "vendor/library"):
        assert git(repository, "config", "--local", "gc.auto") == ["0"]
        assert git(repository, "config", "--local", "maintenance.auto") == ["false"]


def test_the_settings_of_the_person_who_runs_it_are_not_read(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    settings = tmp_path / "settings"
    settings.write_text("this is not a git configuration\n", encoding="utf-8")
    monkeypatch.setenv("GIT_CONFIG_GLOBAL", str(settings))
    monkeypatch.setenv("GIT_DIR", str(tmp_path / "elsewhere"))

    make_workspace(tmp_path / "workspace", FEWEST_FILES)

    assert not (tmp_path / "elsewhere").exists()


def test_a_git_that_fails_is_not_passed_over(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    git = tmp_path / "bin" / "git"
    git.parent.mkdir()
    git.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
    git.chmod(0o755)
    monkeypatch.setenv("PATH", str(git.parent))

    with pytest.raises(subprocess.CalledProcessError):
        make_workspace(tmp_path / "workspace", FEWEST_FILES)


def test_every_kind_of_difference_changes_a_look(tmp_path: Path) -> None:
    path = tmp_path / "it"

    def seen() -> Look:
        return look(tmp_path)["it"]

    path.write_text("one", encoding="utf-8")
    path.chmod(0o644)
    looks = [seen()]
    path.write_text("two", encoding="utf-8")
    looks.append(seen())
    path.chmod(0o600)
    looks.append(seen())
    path.unlink()
    path.mkdir()
    looks.append(seen())
    path.rmdir()
    path.symlink_to("one")
    looks.append(seen())
    path.unlink()
    path.symlink_to("two")
    looks.append(seen())

    assert len(set(looks)) == len(looks)
    assert [found.kind for found in looks] == ["file", "file", "file", "folder", "link", "link"]


def test_a_file_that_cannot_be_read_still_has_a_look(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (tmp_path / "closed").write_text("text", encoding="utf-8")
    (tmp_path / "closed").chmod(0)

    def refuse(*_: object) -> None:
        raise PermissionError

    # The person who runs the tests may be allowed to read every file.
    monkeypatch.setattr("builtins.open", refuse)

    assert look(tmp_path)["closed"] == Look("file", 0, "")
