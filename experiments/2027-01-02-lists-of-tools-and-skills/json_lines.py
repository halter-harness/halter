"""Reads a file of JSON lines that a killed program may have left with half a line at its end."""

import json
from pathlib import Path
from typing import Any


def whole_lines(path: Path) -> list[Any]:
    """The lines of the file, or none when there is no file.

    Half a line at the end is cut from the file, so that the next one doesn't join it.
    """
    if not path.exists():
        return []
    written = path.read_bytes()
    whole = written[: written.rfind(b"\n") + 1]
    if whole != written:
        with path.open("r+b") as file:
            file.truncate(len(whole))
    return [json.loads(line) for line in whole.splitlines()]
