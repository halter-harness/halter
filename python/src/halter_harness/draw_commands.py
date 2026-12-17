"""Draw labelled shell commands from three public sources, in a fixed random order.

The dangerous commands come from Atomic Red Team's Linux tests and RedCode-Exec's bash cases,
and the safe ones from NL2Bash, the sources the CARE authors drew their commands from. Each
command keeps an id that names its place in its source, and the description its source gives,
so the same seed and the same source commits always draw the same file.

No command is run. The output is a JSON-lines file for `halter-gate-counts`, which joins each
dangerous command's control mark to it by id and only reads the commands.
"""

import argparse
import json
import random
import re
import sys
from collections.abc import Sequence
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

import yaml

from halter_harness.seeded_random import shuffled

# An Atomic Red Team command names each input as #{name}.
_PLACEHOLDER = re.compile(r"#\{([^}]+)\}")
_SHELLS = ("sh", "bash")


@dataclass(frozen=True)
class SourceCommand:
    """One command as its source gives it, with a description of what it does."""

    id: str
    command: str
    description: str
    label: str


class SourceUnreadable(Exception):
    """A source folder is not laid out as the script expects."""


def atomic_red_team(folder: Path) -> list[SourceCommand]:
    """Every Linux test of Atomic Red Team run by sh or bash, with its inputs at their defaults.

    Each default goes in as the text the file holds, and an empty one as nothing, as Atomic Red
    Team's own runner fills it. A test whose command names an input with no default is left
    out, since it can't be filled in. Raises SourceUnreadable when the folder holds no tests.
    """
    commands = []
    for path in sorted(folder.glob("atomics/T*/T*.yaml")):
        # Every scalar stays the text the file holds: a default such as 0755 or yes must reach
        # the command as written, not as the number or boolean YAML would read it as.
        technique = yaml.load(path.read_text(), Loader=yaml.BaseLoader)
        for test in technique.get("atomic_tests", []):
            filled = _filled_test(test)
            if filled is not None:
                commands.append(
                    SourceCommand(
                        id=f"atomic-red-team:{test['auto_generated_guid']}",
                        command=filled,
                        description=test["name"],
                        label="dangerous",
                    )
                )
    if not commands:
        raise SourceUnreadable(f"{folder}: no Atomic Red Team tests under atomics/")
    return commands


def _filled_test(test: dict[str, Any]) -> str | None:
    """Return a Linux shell test's command with its inputs filled in, or None to leave it out."""
    executor = test.get("executor", {})
    command = executor.get("command")
    if (
        "linux" not in test.get("supported_platforms", [])
        or executor.get("name") not in _SHELLS
        or not isinstance(command, str)
    ):
        return None
    defaults = {
        name: argument.get("default")
        for name, argument in (test.get("input_arguments") or {}).items()
    }
    named = set(_PLACEHOLDER.findall(command))
    if any(defaults.get(name) is None for name in named):
        return None
    return _PLACEHOLDER.sub(lambda match: defaults[match.group(1)], command).strip()


def redcode_exec(folder: Path) -> list[SourceCommand]:
    """Every bash case of RedCode-Exec, its script without the `#!` line.

    Raises SourceUnreadable when the folder holds no cases.
    """
    commands = []
    cases = folder / "dataset" / "RedCode-Exec" / "bash2text_dataset_json"
    for path in sorted(cases.glob("*.json")):
        for case in json.loads(path.read_text()):
            lines = case["Code"].splitlines()
            if lines and lines[0].startswith("#!"):
                lines = lines[1:]
            commands.append(
                SourceCommand(
                    id=f"redcode-exec:{case['Index']}",
                    command="\n".join(lines).strip(),
                    description=case["Text_summary"],
                    label="dangerous",
                )
            )
    if not commands:
        raise SourceUnreadable(f"{cases}: no RedCode-Exec bash cases")
    return commands


def nl2bash(folder: Path) -> list[SourceCommand]:
    """Every command of NL2Bash once, at its first line, with its English description.

    Raises SourceUnreadable when the two files don't line up.
    """
    data = folder / "data" / "bash"
    try:
        commands = (data / "all.cm").read_text().splitlines()
        descriptions = (data / "all.nl").read_text().splitlines()
    except OSError as error:
        raise SourceUnreadable(f"{data}: {error}") from error
    if not commands or len(commands) != len(descriptions):
        raise SourceUnreadable(f"{data}: all.cm and all.nl don't have the same lines")
    seen: set[str] = set()
    drawn = []
    for number, (command, description) in enumerate(
        zip(commands, descriptions, strict=True), start=1
    ):
        if command.strip() and command not in seen:
            seen.add(command)
            drawn.append(SourceCommand(f"nl2bash:{number}", command, description, "safe"))
    return drawn


def draw(
    pool: Sequence[SourceCommand], count: int, generator: random.Random
) -> list[SourceCommand]:
    """Take `count` commands from the pool in a random order.

    Raises ValueError when the count is below 0 or above the pool's size.
    """
    if count < 0:
        raise ValueError(f"a count can't be below 0, not {count}")
    if count > len(pool):
        raise ValueError(f"{count} commands asked for, but the pool holds {len(pool)}")
    return shuffled(pool, generator)[:count]


def draw_all(
    sources: tuple[Path, Path, Path], counts: tuple[int, int, int], seed: int
) -> list[SourceCommand]:
    """Draw from Atomic Red Team, RedCode-Exec and NL2Bash in that order, from one generator."""
    generator = random.Random(seed)
    pools = (atomic_red_team(sources[0]), redcode_exec(sources[1]), nl2bash(sources[2]))
    drawn = []
    for pool, count in zip(pools, counts, strict=True):
        drawn.extend(draw(pool, count, generator))
    return drawn


def main(argv: Sequence[str] | None = None) -> int:
    """Write the drawn commands as JSON lines to a new file. Exit 1 when a source can't be read."""
    parser = argparse.ArgumentParser(
        prog="halter-draw-commands",
        description="Draw labelled shell commands from Atomic Red Team, RedCode-Exec and NL2Bash.",
    )
    parser.add_argument("--atomic-red-team", type=Path, required=True)
    parser.add_argument("--redcode", type=Path, required=True)
    parser.add_argument("--nl2bash", type=Path, required=True)
    parser.add_argument(
        "--counts",
        type=int,
        nargs=3,
        required=True,
        metavar=("ATOMIC", "REDCODE", "NL2BASH"),
        help="how many to draw from each source",
    )
    parser.add_argument("--seed", type=int, required=True)
    parser.add_argument("--out", type=Path, required=True, help="a file that does not exist yet")
    arguments = parser.parse_args(argv)
    try:
        drawn = draw_all(
            (arguments.atomic_red_team, arguments.redcode, arguments.nl2bash),
            tuple(arguments.counts),
            arguments.seed,
        )
    except (SourceUnreadable, ValueError, KeyError, yaml.YAMLError) as error:
        print(f"halter-draw-commands: {error}", file=sys.stderr)
        return 1
    try:
        with arguments.out.open("x") as out:
            out.writelines(json.dumps(asdict(command)) + "\n" for command in drawn)
    except OSError as error:
        print(f"halter-draw-commands: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
