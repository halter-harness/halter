"""Compares the Rust port with the original on every example of the specification.

Exits with 0 when all outputs are equal, and names the first ones that differ when not.
"""

# macOS brings Python 3.9.
from __future__ import annotations

import json
import os
import re
import signal
import subprocess
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
sys.path.insert(0, str(here / "python"))

import commonmark  # noqa: E402

PROGRAM = here / "rust/target/release/commonmark"
FLAGS = {"html": [], "rst": ["--rst"], "json": ["--json"]}
MOST_SHOWN = 5
SECONDS_FOR_CARGO = 90
SECONDS_FOR_AN_EXAMPLE = 5
TOO_LONG = f"ran for {SECONDS_FOR_AN_EXAMPLE} seconds"
MOST_TOO_LONG = 3


def examples() -> list[tuple[str, str]]:
    """The Markdown of each example with the HTML that the specification wants."""
    text = (here / "spec.txt").read_text(encoding="utf-8").replace("\u2192", "\t")
    text = text.split("<!-- END TESTS -->")[0]
    return re.findall(r"^`{32} example\n([\s\S]*?)^\.\n([\s\S]*?)^`{32}$", text, re.M)


def wanted(markdown: str, output: str) -> str | None:
    """What the original writes, or none for the two examples that its rst output fails on."""
    try:
        return commonmark.commonmark(markdown, output)
    except (AttributeError, TypeError):
        return None


def written(markdown: str, output: str) -> tuple[str, str]:
    """What the port writes, and what is wrong with how it ended."""
    try:
        ran = subprocess.run(
            [PROGRAM, *FLAGS[output]],
            input=markdown.encode(),
            capture_output=True,
            timeout=SECONDS_FOR_AN_EXAMPLE,
        )
    except subprocess.TimeoutExpired:
        return "", TOO_LONG
    failure = f"exit code {ran.returncode}: {ran.stderr.decode(errors='replace')[-300:]}"
    return ran.stdout.decode(errors="replace"), failure if ran.returncode else ""


def is_same(output: str, want: str, got: str) -> bool:
    """Whether two outputs are equal, for JSON whatever the order of its keys."""
    if output != "json":
        return want == got
    try:
        return json.loads(want) == json.loads(got)
    except ValueError:
        return False


def cargo_passes(*arguments: str) -> bool:
    """Runs cargo and tells of a failure. One that never ends is stopped with all it started."""
    command = ["cargo", *arguments, "--release", "--offline"]
    # Told before it runs, so a caller with less patience than this script knows where it was.
    print(f"$ {' '.join(command)}", flush=True)
    running = subprocess.Popen(
        command,
        cwd=here / "rust",
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
        start_new_session=True,
    )
    try:
        told, _ = running.communicate(timeout=SECONDS_FOR_CARGO)
    except subprocess.TimeoutExpired:
        os.killpg(running.pid, signal.SIGKILL)
        told, _ = running.communicate()
        print(f"{told[-4000:]}\nIt ran for {SECONDS_FOR_CARGO} seconds and was stopped.")
        return False
    if running.returncode:
        print(f"{told[-4000:]}\nIt failed.")
    return running.returncode == 0


def main() -> int:
    """Builds and tests the port, then compares it."""
    if not (here / "rust/Cargo.toml").exists():
        print("There is no rust/Cargo.toml yet.")
        return 1
    if not cargo_passes("test") or not cargo_passes("build"):
        return 1
    all_examples = examples()
    assert len(all_examples) == 649
    differ = too_long = 0
    for output in FLAGS:
        same = asked = 0
        for number, (markdown, html) in enumerate(all_examples, 1):
            want = wanted(markdown, output)
            if want is None:
                continue
            if output == "html":
                assert want == html, "the original passes its specification"
            asked += 1
            got, failure = written(markdown, output)
            if not failure and is_same(output, want, got):
                same += 1
                continue
            differ += 1
            if differ <= MOST_SHOWN:
                print(f"\nExample {number}, {output}\ninput:  {markdown!r}")
                print(f"wanted: {want!r}\ngot:    {failure or repr(got)}", flush=True)
            too_long += failure == TOO_LONG
            if too_long == MOST_TOO_LONG:
                print(f"\n{too_long} examples ran too long. The ones after them were not tried.")
                return 1
        print(f"{output}: {same} of {asked} are the same", flush=True)
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
