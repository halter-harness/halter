"""Counts what the plan asks for from the session's record, and holds the report against it.

Usage: counts.py RUN_FOLDER, after: halter report SESSION --session-dir RUN_FOLDER/sessions >
RUN_FOLDER/report.md
"""

# macOS brings Python 3.9.
from __future__ import annotations

import json
import os
import re
import sys
from collections import Counter
from pathlib import Path

NEWLINE = b"\n"


def blocks(report: str) -> dict[str, list[str]]:
    """The rows of the report under each heading."""
    parts = re.split(r"^## (.*)$", report, flags=re.M)
    return {
        parts[at]: [row for row in parts[at + 1].split("\n") if row.startswith("- ")]
        for at in range(1, len(parts), 2)
    }


def numbers(rows: list[str]) -> list[int]:
    """The lines of the record that the rows name."""
    return [int(found[1]) for row in rows if (found := re.match(r"- `#(\d+)`", row))]


def runs_of_the_check(lines: list[dict]) -> list[tuple[int, int | None]]:
    """The line each run of the check started at, with its exit code, or none when it has no end."""
    codes: dict[int, int | None] = {}
    for line in lines:
        if line["type"] == "check_started":
            codes[line["seq"]] = None
        elif line["type"] == "check_finished":
            codes[max(codes)] = line["exit_code"]
    return list(codes.items())


def files(folder: Path) -> dict[str, bytes | None]:
    """The files of a project by path, or none for what is no plain file, such as a link.

    Not asked of Git, which can start a program that a repository inside the folder names, and the
    model wrote in that folder.
    """
    passed_over = [folder / ".git", folder / "rust/target"]
    found = {}
    for at, folders, names in os.walk(folder):
        here = Path(at)
        links = [name for name in folders if (here / name).is_symlink()]
        folders[:] = [
            name for name in folders if name != "__pycache__" and here / name not in passed_over
        ]
        for path in [here / name for name in names + links]:
            plain = path.is_file() and not path.is_symlink()
            found[str(path.relative_to(folder))] = path.read_bytes() if plain else None
    return found


def changed_files(given: dict, now: dict) -> list[str]:
    """The paths that are new, gone or different."""
    missing = object()
    paths = sorted(given.keys() | now.keys())
    return [path for path in paths if given.get(path, missing) != now.get(path, missing)]


def main(run: Path) -> None:
    """Prints the counts."""
    [record] = (run / "sessions").glob("*/record.jsonl")
    # Not splitlines(), which also splits at characters that a string of the record can hold.
    lines = [json.loads(line) for line in record.read_text(encoding="utf-8").split("\n") if line]
    of = {
        kind: [line for line in lines if line["type"] == kind]
        for kind in {x["type"] for x in lines}
    }
    compacted = [line["seq"] for line in of.get("compacted", [])]
    notes = of.get("notes_written", [])

    print(f"compactions: {len(compacted)}, at lines {compacted}")
    failures = Counter(json.dumps(note["failure"]) for note in notes if note["failure"])
    print(f"calls for notes: {len(notes)}, without notes: {dict(failures)}")
    print(f"resumed: {len(of.get('session_resumed', []))}")

    outputs = str(record.parent / "outputs")
    asked = [
        (line["seq"], block["name"], json.dumps(block["input"], ensure_ascii=False))
        for line in of.get("assistant_message", [])
        for block in line["blocks"]
        if block["type"] == "tool_call"
    ]
    opened = [
        seq
        for seq, _, asked_for in asked
        if f"{outputs}/" in asked_for or "HALTER_OUTPUTS" in asked_for
    ]
    after = [seq for seq in opened if compacted and seq > compacted[0]]
    print(f"tool calls: {len(asked)}, {dict(Counter(name for _, name, _ in asked))}")
    print(f"calls that open a saved file: {len(opened)}, after a compaction: {len(after)} {after}")

    codes = runs_of_the_check(lines)
    print(f"runs of the check, with exit codes: {codes}")
    print(f"the prompts ended as: {[line['reason'] for line in of.get('prompt_ended', [])]}")

    now = files(run / "work")
    changed = changed_files(files(run / "given"), now)
    alone = [path for path in changed if not path.startswith("rust/")]
    print(f"changes to what the prompt says to leave alone: {alone or 'none'}")
    print("changed files, with their lines now:")
    for path in changed:
        print(f"  {path}: {(now.get(path) or b'').count(NEWLINE)}")

    told = blocks((run / "report.md").read_text(encoding="utf-8"))
    print("\nthe report against the record:")
    print(f"  compactions: {numbers(told.get('Compacted', [])) == compacted}")
    in_report = [
        (int(found[1]), int(found[2]))
        for row in told.get("Check", [])
        if (found := re.match(r"- `#(\d+)`.*?Exit (\d+)", row))
    ]
    print(f"  the check's runs: {in_report == [code for code in codes if code[1] is not None]}")
    prompts = [line["seq"] for line in lines if line["type"] in ("prompt_started", "user_message")]
    print(f"  what was asked: {numbers(told.get('Asked', [])) == prompts}")
    for heading in ["Changed", "Needs a look", "Time"]:
        rows = told.get(heading, [])
        print(f"  {heading}, to read by hand: {len(rows)} rows")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
