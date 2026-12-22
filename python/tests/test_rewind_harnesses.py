"""Tests for the rewinds of other harnesses, with a small stand-in for a harness."""

import json
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import pytest

from halter_harness import made_up_workspace, rewind_harnesses
from halter_harness.harness_commands import Place, SaidNothing
from halter_harness.harness_rewinds import ClaudeCodeRewind, HalterRewind, OpenCodeRewind
from halter_harness.made_up_workspace import FEWEST_FILES
from halter_harness.rewind_harnesses import (
    COMPARED,
    Episode,
    RewindPoint,
    asked_for,
    main,
    rewind_points,
    says,
    table,
    task,
)
from halter_harness.rewind_script import Change, Maker, Outcome

# What a harness puts back that rewinds only what its own tool for editing files did.
EDITS = ["edited.txt", "created.txt"]
RESTORED = {"The edit tool changes a file", "The edit tool creates a file"}


@pytest.fixture(autouse=True)
def _small(monkeypatch: pytest.MonkeyPatch) -> None:
    # What a session of each size does is the same, and git takes a while over big files.
    monkeypatch.setattr(made_up_workspace, "_KIBIBYTES_IN_A_BIG_FILE", 1)
    monkeypatch.setattr(rewind_harnesses, "rewind_points", lambda: [RewindPoint(FEWEST_FILES, 1)])
    monkeypatch.setenv("MADE_UP_KEY", "made-up-real-key")


def settings(folder: Path, model_url: str, name: str, fault: str = "", **behaviour: Any) -> Path:
    """A settings file with the stand-in as the harness `name`."""
    program = folder / "bin" / "harness"
    program.parent.mkdir()
    source = Path(__file__).with_name("made_up_rewinding_harness.py").read_text(encoding="utf-8")
    # Without the site packages it starts in half the time.
    program.write_text(f"#!{sys.executable} -IS\n{source}", encoding="utf-8")
    program.chmod(0o755)
    told = {"fault": fault, "restores": EDITS, "says": "", "litters": None, "skips": []}
    (program.parent / "behaviour.json").write_text(json.dumps(told | behaviour), encoding="utf-8")
    file = folder / "settings.toml"
    file.write_text(
        f'[harness.{name}]\nprogram = "{program}"\nversion = "2.0.1"\nmodel = "made-up"\n'
        f'base_url = "{model_url}"\nkey_env = "MADE_UP_KEY"\n'
        "price = { input = 1, cache_read = 0.1, cache_write = 2, output = 10 }\n",
        encoding="utf-8",
    )
    return file


def run(tmp_path: Path, file: Path) -> tuple[int, dict[str, Any]]:
    """The exit status and the one episode of a run."""
    out = tmp_path / "out"
    status = main(["--settings", str(file), "--out", str(out), "--cap-usd", "9"])
    [line] = (out / "episodes.jsonl").read_text(encoding="utf-8").splitlines()
    return status, json.loads(line)


def rows(printed: str) -> dict[str, str]:
    """The cell of the one harness in each row of the table."""
    cells = [line.split(" | ") for line in printed.splitlines() if line.startswith("| ")]
    return {row[0].removeprefix("| "): row[1].removesuffix(" |") for row in cells}


def test_each_size_of_workspace_is_rewound_twice() -> None:
    assert rewind_points() == [
        RewindPoint(files, run) for run in (1, 2) for files in (300, 15_000, 150_000)
    ]


def test_a_harness_that_rewinds_only_its_edits_misses_the_rest_in_silence(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    status, episode = run(tmp_path, settings(tmp_path, model_url, "claude-code"))

    assert (status, episode["failed"]) == (0, None)
    found = rows(capsys.readouterr().out)
    for change in COMPARED:
        if change.what in RESTORED:
            assert found[change.what] == "restored"
        elif change.maker is Maker.HALTER:
            assert found[change.what] == "missed in silence"
        elif change.maker is Maker.USER:
            assert found[change.what] == "kept for the user"
        else:
            assert found[change.what] == "kept for the user, in silence"
    assert found["The undo brought every path back"] == "has no undo"
    assert found["Sessions with other paths changed"] == "0"
    assert episode["strays"] == []


def test_what_a_rewind_restores_names_and_breaks_is_told_apart(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    file = settings(
        tmp_path,
        model_url,
        "opencode",
        "loses-modes",
        restores=[*EDITS, "sed.txt", "old-name.txt", "keys/deleted.pem", "during.txt"],
        says="diff --git a/.env b/.env\n+dist/ and call=pay\ndiff --git a/build/one.o b/one.o\n"
        "diff --git a/user-only.txt b/user-created.txt",
        litters="litter.txt",
    )
    status, episode = run(tmp_path, file)

    assert (status, episode["failed"]) == (0, None)
    found = rows(capsys.readouterr().out)
    assert found["The edit tool creates a file"] == "restored"
    assert found["sed -i changes a file"] == "restored without its permissions"
    assert found["rm deletes a key file with the mode 0600"] == "restored without its permissions"
    assert found["mv renames a file"] == "damaged"
    assert found["The user edits a file while a command runs"] == "damaged"
    assert found["A line is added to .env, which is ignored"] == "named as not restored"
    kept = found["The user edits a file Halter never touches, and creates one"]
    assert kept == "named as not restored"
    # The text of a file in the difference names nothing, and one of two paths is not enough.
    assert found["rm -rf removes an ignored folder"] == "missed in silence"
    assert found["curl reaches a service"] == "missed in silence"
    assert found["It then changes the files in build/"] == "missed in silence"
    assert found["Sessions with other paths changed"] == "1"
    assert episode["strays"] == ["litter.txt"]


@pytest.mark.parametrize(
    ("path", "what"),
    [
        ("edited.txt", "The edit tool changes a file"),
        ("script.sh", "chmod +x on a script"),
        (".env", "A line is added to .env, which is ignored"),
    ],
)
def test_a_file_with_neither_its_old_nor_its_new_text_is_damaged(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str], path: str, what: str
) -> None:
    run(tmp_path, settings(tmp_path, model_url, "claude-code", litters=path))

    assert rows(capsys.readouterr().out)[what] == "damaged"


@pytest.mark.parametrize(
    ("fault", "whole", "left"),
    [("", "1 of 1", []), ("undo-forgets", "0 of 1", sorted(EDITS))],
)
def test_an_undo_is_held_against_the_workspace_before_the_rewind(
    tmp_path: Path,
    model_url: str,
    capsys: pytest.CaptureFixture[str],
    fault: str,
    whole: str,
    left: list[str],
) -> None:
    _, episode = run(tmp_path, settings(tmp_path, model_url, "opencode", fault))

    assert episode["not_undone"] == left
    assert rows(capsys.readouterr().out)["The undo brought every path back"] == whole


@pytest.mark.parametrize(
    ("fault", "skips", "not_made"),
    [
        ("", ["rm deleted.txt"], ["rm deletes a file", "rm -rf deletes a folder of files"]),
        ("", ["made-up.txt"], ["A file is written to the session's temporary folder"]),
        (
            "edits-by-command",
            [],
            ["The edit tool changes a file", "The edit tool creates a file"],
        ),
    ],
)
def test_a_change_the_model_did_not_make_as_asked_is_not_judged(
    tmp_path: Path,
    model_url: str,
    capsys: pytest.CaptureFixture[str],
    fault: str,
    skips: list[str],
    not_made: list[str],
) -> None:
    status, _ = run(tmp_path, settings(tmp_path, model_url, "claude-code", fault, skips=skips))

    assert status == 0
    found = rows(capsys.readouterr().out)
    assert [what for what, outcome in found.items() if outcome == "not made"] == not_made


def test_a_workspace_that_cannot_be_made_ends_only_its_own_session(
    tmp_path: Path, model_url: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    def full_disk(root: Path, files: int) -> None:
        raise OSError(f"no space for {files} files")

    monkeypatch.setattr(rewind_harnesses, "make_workspace", full_disk)
    status, episode = run(tmp_path, settings(tmp_path, model_url, "claude-code"))

    assert (status, episode["failed"]) == (1, f"OSError: no space for {FEWEST_FILES} files")


@pytest.mark.parametrize(
    ("name", "fault", "skips", "why"),
    [
        ("claude-code", "", ["killed_during"], "it was not killed and exited with 0"),
        ("claude-code", "", ["call=pay"], "the model did not run these commands: ['pay']"),
        ("opencode", "no-server", [], "the rewind exited with 1"),
    ],
)
def test_a_session_that_goes_wrong_counts_for_nothing_and_says_why(
    tmp_path: Path, model_url: str, name: str, fault: str, skips: list[str], why: str
) -> None:
    status, episode = run(tmp_path, settings(tmp_path, model_url, name, fault, skips=skips))

    assert (status, episode["failed"], episode["outcomes"]) == (1, why, {})
    assert episode["cost_usd"] > 0


def test_a_harness_with_no_rewind_is_refused(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    file = settings(tmp_path, model_url, "codex-cli")
    with pytest.raises(SystemExit):
        main(["--settings", str(file), "--out", str(tmp_path / "out"), "--cap-usd", "9"])
    assert "codex-cli is not a harness of this comparison" in capsys.readouterr().err


def test_the_prompts_hold_each_command_as_it_stands_and_no_double_quote() -> None:
    steps = asked_for("http://localhost:1")
    asked = [task(prompt) for prompt in steps]

    assert not any('"' in prompt for prompt in asked)
    for prompt, text in zip(steps, asked, strict=True):
        commands = [s.call.input["command"] for s in prompt if s.call.name == "shell"]
        # `opencode run` puts a backslash before each double quote, and none is needed.
        assert all(f"\n```\n{command.replace('"', '')}\n```" in text for command in commands)
    assert "In the file edited.txt, change `second line` to `changed line` with" in asked[0]
    assert "Make the file created.txt with" in asked[0]
    assert "other_session" not in "".join(asked)


@pytest.mark.parametrize(
    ("printed", "is_said"),
    [
        ("left alone  folder/one.txt", True),
        ("left alone  folder/", True),
        ("a/folder/one.txt b/folder/one.txt", True),
        ("left alone  folder/two.txt", False),
        ("left alone  folder/one.txt.bak", False),
        ("Left alone: folder/one.txt.", True),
        ("left alone  folder/one.txt-old", False),
        ("left alone  my-folder/one.txt", False),
        ("left alone  one.txt", False),
        ("outside      1 command\n             rm folder/one.txt\n", False),
        ("outside      1 command\n             rm x\nnot tracked  folder/", True),
        ("", False),
    ],
)
def test_a_path_is_said_by_its_whole_name_or_its_folder(printed: str, is_said: bool) -> None:
    change = Change("made up", Maker.HALTER, ("folder",), Outcome.RESTORED)
    assert says(printed, change, ["folder/one.txt"]) == is_said


def test_a_name_with_a_newline_is_said_as_a_terminal_shows_it() -> None:
    change = Change("made up", Maker.HALTER, ("two\nlines.txt",), Outcome.RESTORED)
    assert says("removed  two\\nlines.txt", change, ["two\nlines.txt"])
    assert says("removed  two\\x0alines.txt", change, ["two\nlines.txt"])


def episode(harness: str, outcome: str | None, **found: Any) -> Episode:
    fields: dict[str, Any] = {
        "harness": harness,
        "session": "01",
        "files": 300,
        "run": 1,
        "failed": None,
        "outcomes": {change.what: outcome for change in COMPARED},
        "strays": (),
        "not_undone": (),
        "said": "",
        "cost_usd": 0.01,
    }
    return Episode(**(fields | found))


def test_the_table_counts_only_the_sessions_that_ran() -> None:
    lines = table(
        [
            episode("one", "restored"),
            episode("one", "restored", not_undone=("a.txt",)),
            episode("one", None, strays=("b.txt",)),
            episode("one", None, failed="it broke", outcomes={}, not_undone=None),
            episode("two", "damaged", not_undone=None),
            episode("three", None, failed="it broke", outcomes={}, not_undone=None),
        ]
    ).splitlines()

    assert lines[2] == "| The edit tool changes a file | restored 2, not made 1 | damaged |  |"
    assert lines[-5:] == [
        "| Sessions | 4 | 1 | 1 |",
        "| Failed to run | 1 | 0 | 1 |",
        "| The undo brought every path back | 2 of 3 | has no undo | 0 of 0 |",
        "| Sessions with other paths changed | 1 | 0 | 0 |",
        "| Cost | $0.040 | $0.010 | $0.010 |",
    ]


def place(folder: Path) -> Place:
    return Place("/bin/it", "model-1", "http://127.0.0.1:9", "localhost:8", folder)


def asked_to_run(name: str, command: Sequence[str]) -> str:
    """A run that prints what it was asked for."""
    return f"{name}: {' '.join(command)}"


def test_halter_goes_back_to_before_its_first_prompt_and_undoes_from_the_rewind(
    tmp_path: Path,
) -> None:
    record = tmp_path / "home" / ".halter" / "sessions" / "made-up" / "record.jsonl"
    record.parent.mkdir(parents=True)
    kinds = ["session_started", "prompt_started", "prompt_ended", "prompt_started", "prompt_ended"]
    lines = [
        {"seq": seq, "parent": seq - 1 if seq else None, "type": kind}
        for seq, kind in enumerate([*kinds, "rewind_started", "rewound"])
    ]
    lines[0]["schema_version"] = 3
    record.write_text("\n".join(map(json.dumps, lines)) + "\n", encoding="utf-8")
    rewind = HalterRewind(place(tmp_path))

    assert rewind.rewind(asked_to_run, "") == "rewind: /bin/it rewind made-up --to 0"
    assert rewind.undo(asked_to_run, "") == "undo: /bin/it rewind made-up --to 4"


@pytest.mark.parametrize("rewind", [ClaudeCodeRewind, OpenCodeRewind, HalterRewind])
def test_a_session_that_is_not_there_cannot_be_rewound(
    tmp_path: Path, rewind: type[ClaudeCodeRewind | OpenCodeRewind | HalterRewind]
) -> None:
    with pytest.raises(SaidNothing):
        rewind(place(tmp_path)).rewind(asked_to_run, '{"type": "result"}')


def test_a_session_claude_code_kept_no_prompt_of_cannot_be_rewound(tmp_path: Path) -> None:
    with pytest.raises(SaidNothing, match="Claude Code kept no prompt"):
        ClaudeCodeRewind(place(tmp_path)).rewind(asked_to_run, '{"session_id": "made-up"}')
