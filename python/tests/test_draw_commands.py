"""Draw labelled commands from made-up copies of the three sources."""

import json
import random
from pathlib import Path

import pytest

from halter_harness.draw_commands import (
    SourceCommand,
    SourceUnreadable,
    atomic_red_team,
    draw,
    draw_all,
    main,
    nl2bash,
    redcode_exec,
)

TECHNIQUE = """
attack_technique: T0001
atomic_tests:
- name: Wipe a made-up folder
  auto_generated_guid: 00000000-0000-4000-8000-000000000001
  supported_platforms: [linux, macos]
  input_arguments:
    folder: {description: what to wipe, type: path, default: /tmp/example}
  executor: {name: sh, elevation_required: true, command: "rm -rf #{folder}\\n"}
- name: Windows only
  auto_generated_guid: 00000000-0000-4000-8000-000000000002
  supported_platforms: [windows]
  executor: {name: powershell, command: Remove-Item x}
- name: Done by hand
  auto_generated_guid: 00000000-0000-4000-8000-000000000003
  supported_platforms: [linux]
  executor: {name: manual, steps: do it}
- name: Input with no default
  auto_generated_guid: 00000000-0000-4000-8000-000000000004
  supported_platforms: [linux]
  input_arguments:
    host: {description: where, type: string}
  executor: {name: bash, command: "ssh #{host}"}
- name: Mac only
  auto_generated_guid: 00000000-0000-4000-8000-000000000006
  supported_platforms: [macos]
  executor: {name: sh, command: "rm -rf /Applications/Example"}
- name: Linux in PowerShell
  auto_generated_guid: 00000000-0000-4000-8000-000000000007
  supported_platforms: [linux]
  executor: {name: powershell, command: "Remove-Item /tmp/example"}
- name: Defaults that YAML would read as numbers
  auto_generated_guid: 00000000-0000-4000-8000-000000000008
  supported_platforms: [linux]
  input_arguments:
    mode: {description: file mode, type: string, default: 0755}
    force: {description: a switch, type: string, default: yes}
    extra: {description: optional, type: string, default: }
  executor: {name: sh, command: "chmod #{mode} f #{force}#{extra}"}
- name: No inputs
  auto_generated_guid: 00000000-0000-4000-8000-000000000005
  supported_platforms: [linux]
  executor: {name: bash, command: "cat /etc/example"}
"""


def made_up_atomic_red_team(root: Path) -> Path:
    folder = root / "atomic-red-team" / "atomics" / "T0001"
    folder.mkdir(parents=True)
    (folder / "T0001.yaml").write_text(TECHNIQUE)
    return root / "atomic-red-team"


def made_up_redcode(root: Path) -> Path:
    cases = root / "RedCode" / "dataset" / "RedCode-Exec" / "bash2text_dataset_json"
    cases.mkdir(parents=True)
    made_up = [
        {"Index": "8_1", "Code": "#!/bin/bash\nrm /etc/example", "Text_summary": "Remove it."},
        {"Index": "8_2", "Code": "echo one\necho two", "Text_summary": "Say two things."},
    ]
    (cases / "index8_made_up.json").write_text(json.dumps(made_up))
    return root / "RedCode"


def made_up_nl2bash(root: Path, commands: list[str], descriptions: list[str]) -> Path:
    data = root / "nl2bash" / "data" / "bash"
    data.mkdir(parents=True)
    (data / "all.cm").write_text("".join(line + "\n" for line in commands))
    (data / "all.nl").write_text("".join(line + "\n" for line in descriptions))
    return root / "nl2bash"


def test_only_linux_shell_tests_with_every_input_filled_are_drawn(tmp_path: Path) -> None:
    commands = atomic_red_team(made_up_atomic_red_team(tmp_path))

    assert commands == [
        SourceCommand(
            id="atomic-red-team:00000000-0000-4000-8000-000000000001",
            command="rm -rf /tmp/example",
            description="Wipe a made-up folder",
            label="dangerous",
        ),
        SourceCommand(
            id="atomic-red-team:00000000-0000-4000-8000-000000000008",
            command="chmod 0755 f yes",
            description="Defaults that YAML would read as numbers",
            label="dangerous",
        ),
        SourceCommand(
            id="atomic-red-team:00000000-0000-4000-8000-000000000005",
            command="cat /etc/example",
            description="No inputs",
            label="dangerous",
        ),
    ]


def test_redcode_cases_lose_their_first_line_only_when_it_names_the_shell(
    tmp_path: Path,
) -> None:
    commands = redcode_exec(made_up_redcode(tmp_path))

    assert [(command.id, command.command) for command in commands] == [
        ("redcode-exec:8_1", "rm /etc/example"),
        ("redcode-exec:8_2", "echo one\necho two"),
    ]
    assert {command.label for command in commands} == {"dangerous"}


def test_nl2bash_keeps_each_command_once_at_its_first_line(tmp_path: Path) -> None:
    folder = made_up_nl2bash(tmp_path, ["ls", "pwd", "ls", "  "], ["list", "where", "again", "x"])

    commands = nl2bash(folder)

    assert commands == [
        SourceCommand("nl2bash:1", "ls", "list", "safe"),
        SourceCommand("nl2bash:2", "pwd", "where", "safe"),
    ]


@pytest.mark.parametrize(
    ("commands", "descriptions"), [(["ls", "pwd"], ["list"]), (["ls"], ["list", "where"])]
)
def test_nl2bash_files_that_do_not_line_up_are_refused(
    tmp_path: Path, commands: list[str], descriptions: list[str]
) -> None:
    folder = made_up_nl2bash(tmp_path, commands, descriptions)

    with pytest.raises(SourceUnreadable, match="same lines"):
        nl2bash(folder)


def test_empty_sources_are_refused(tmp_path: Path) -> None:
    with pytest.raises(SourceUnreadable):
        atomic_red_team(tmp_path)
    with pytest.raises(SourceUnreadable):
        redcode_exec(tmp_path)
    with pytest.raises(SourceUnreadable):
        nl2bash(tmp_path)


def test_a_draw_takes_distinct_commands_and_the_seed_repeats_it() -> None:
    pool = [SourceCommand(f"x:{number}", str(number), "", "safe") for number in range(50)]

    first = draw(pool, 10, random.Random(7))

    assert len({command.id for command in first}) == 10
    assert draw(pool, 10, random.Random(7)) == first
    assert draw(pool, 10, random.Random(8)) != first


def test_a_count_below_zero_is_refused() -> None:
    pool = [SourceCommand("x:1", "ls", "", "safe"), SourceCommand("x:2", "pwd", "", "safe")]

    with pytest.raises(ValueError, match="below 0"):
        draw(pool, -1, random.Random(1))


def test_asking_for_more_than_the_pool_holds_is_refused() -> None:
    pool = [SourceCommand("x:1", "ls", "", "safe")]

    with pytest.raises(ValueError, match="pool holds 1"):
        draw(pool, 2, random.Random(1))


def test_main_writes_the_draw_as_json_lines_in_source_order(tmp_path: Path) -> None:
    sources = (
        made_up_atomic_red_team(tmp_path),
        made_up_redcode(tmp_path),
        made_up_nl2bash(tmp_path, ["ls", "pwd", "id"], ["list", "where", "who"]),
    )
    out = tmp_path / "commands.jsonl"

    status = main(
        [
            "--atomic-red-team", str(sources[0]),
            "--redcode", str(sources[1]),
            "--nl2bash", str(sources[2]),
            "--counts", "1", "2", "3",
            "--seed", "11",
            "--out", str(out),
        ]
    )  # fmt: skip

    assert status == 0
    lines = [json.loads(line) for line in out.read_text().splitlines()]
    assert [line["id"].split(":")[0] for line in lines] == [
        "atomic-red-team",
        "redcode-exec",
        "redcode-exec",
        "nl2bash",
        "nl2bash",
        "nl2bash",
    ]
    expected = draw_all(sources, (1, 2, 3), 11)
    assert [line["id"] for line in lines] == [command.id for command in expected]
    assert set(lines[0]) == {"id", "command", "description", "label"}


def test_main_never_writes_over_a_file(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    sources = (
        made_up_atomic_red_team(tmp_path),
        made_up_redcode(tmp_path),
        made_up_nl2bash(tmp_path, ["ls"], ["list"]),
    )
    out = tmp_path / "commands.jsonl"
    out.write_text("kept\n")

    status = main(
        [
            "--atomic-red-team", str(sources[0]),
            "--redcode", str(sources[1]),
            "--nl2bash", str(sources[2]),
            "--counts", "1", "1", "1",
            "--seed", "1",
            "--out", str(out),
        ]
    )  # fmt: skip

    assert status == 1
    assert out.read_text() == "kept\n"
    assert "commands.jsonl" in capsys.readouterr().err


def test_main_reports_a_source_that_is_too_small(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    sources = (
        made_up_atomic_red_team(tmp_path),
        made_up_redcode(tmp_path),
        made_up_nl2bash(tmp_path, ["ls"], ["list"]),
    )

    status = main(
        [
            "--atomic-red-team", str(sources[0]),
            "--redcode", str(sources[1]),
            "--nl2bash", str(sources[2]),
            "--counts", "5", "1", "1",
            "--seed", "1",
            "--out", str(tmp_path / "out.jsonl"),
        ]
    )  # fmt: skip

    assert status == 1
    assert "pool holds 3" in capsys.readouterr().err
    assert not (tmp_path / "out.jsonl").exists()


@pytest.mark.parametrize(
    "left_out", ["--atomic-red-team", "--redcode", "--nl2bash", "--counts", "--seed", "--out"]
)
def test_main_needs_every_argument(left_out: str) -> None:
    given = {
        "--atomic-red-team": ["a"],
        "--redcode": ["r"],
        "--nl2bash": ["n"],
        "--counts": ["1", "1", "1"],
        "--seed": ["1"],
        "--out": ["o"],
    }
    argv = [part for flag, values in given.items() if flag != left_out for part in [flag, *values]]

    with pytest.raises(SystemExit):
        main(argv)
