"""Puts the name of the function around each search hit into a conversation on its way to a model.

Halter hands a model the output of a command as it came. This stands between the two and changes
`lib/client.rb:114:  @body = nil` to `lib/client.rb:114:[in Client.setup_body]  @body = nil`.
It tries out what Halter could do by itself, with no change to Halter.
"""

import json
import re
import shlex
import threading
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.enclosing_names import Span, name_at, spans

# A hit as `grep -n` and `rg -n` print it: a path and the number of a line, and only the number when
# they search one file.
_WITH_PATH = re.compile(r"([^:\n]+):(\d{1,9}):(.*)")
_WITHOUT_PATH = re.compile(r"(\d{1,9}):(.*)")
# The output can be cut, so a hit belongs to a line when it starts as that line does.
_COMPARED = 60
# A larger file is most likely generated, and reading it would hold up the call.
_LARGEST_BYTES = 2_000_000


@dataclass(frozen=True)
class _Source:
    """A source file: its lines and what spans them."""

    lines: list[str]
    spans: list[Span]


class HitNamer:
    """Names the search hits in the output of commands that ran in a copy of `project`.

    `workspace` is that copy, which the commands may name in full. The files are read from
    `project`, so they have to be the same in both. A hit gets a name only when the file holds the
    text of the hit on that very line. All else stays as it was. Calls from several threads are
    safe, and the same output always gets the same names.
    """

    def __init__(self, project: Path, workspace: Path) -> None:
        self._project = project.resolve()
        self._workspace = workspace.resolve()
        self._sources: dict[Path, _Source | None] = {}
        self._lock = threading.Lock()

    def name(self, command: str, output: str) -> tuple[str, int]:
        """`output` of `command` with its hits named, and how many got a name."""
        words = _words(command)
        bases = [self._project]
        bases += [
            at
            for before, word in zip(words, words[1:], strict=False)
            if before == "cd"
            for at in [self._inside(self._project, word)]
            if at is not None
        ]
        # A search of one file prints no path, so the file is one that the command names.
        named = [at for base in bases for word in words if (at := self._inside(base, word))]
        files = [file for file in dict.fromkeys(named) if file.is_file()]
        lines, count = [], 0
        for line in output.split("\n"):
            new = self._with_path(line, bases) or self._without_path(line, files)
            lines.append(new or line)
            count += new is not None
        return "\n".join(lines), count

    def _with_path(self, line: str, bases: list[Path]) -> str | None:
        if (hit := _WITH_PATH.fullmatch(line)) is None:
            return None
        files = [at for base in bases if (at := self._inside(base, hit[1])) is not None]
        name = self._name_in(files, int(hit[2]), hit[3])
        return None if name is None else f"{hit[1]}:{hit[2]}:[in {name}]{hit[3]}"

    def _without_path(self, line: str, files: list[Path]) -> str | None:
        if (hit := _WITHOUT_PATH.fullmatch(line)) is None:
            return None
        name = self._name_in(files, int(hit[1]), hit[2])
        return None if name is None else f"{hit[1]}:[in {name}]{hit[2]}"

    def _name_in(self, files: list[Path], number: int, text: str) -> str | None:
        """The name around the line `number` of the file that holds `text` there. None when several
        of `files` do and differ on the name, or when `text` is blank and so says nothing."""
        begins = text[:_COMPARED].rstrip()
        if not begins.strip():
            return None
        names = set()
        for file in files:
            source = self._source(file)
            if source is not None and 0 < number <= len(source.lines):
                if source.lines[number - 1].startswith(begins):
                    names.add(name_at(source.spans, number))
        return names.pop() if len(names) == 1 else None

    def _inside(self, base: Path, path: str) -> Path | None:
        """The file or folder of the project that `path` names from `base`, if it is one."""
        if Path(path).is_absolute():
            if not Path(path).is_relative_to(self._workspace):
                return None
            path, base = str(Path(path).relative_to(self._workspace)), self._project
        try:
            at = (base / path).resolve()
            return at if at.is_relative_to(self._project) and at.exists() else None
        except (OSError, ValueError):
            # A word of a command can be too long for a path or hold what no path may.
            return None

    def _source(self, file: Path) -> _Source | None:
        with self._lock:
            if file not in self._sources:
                self._sources[file] = _read(file)
            return self._sources[file]


def _read(file: Path) -> _Source | None:
    if not file.is_file() or file.stat().st_size > _LARGEST_BYTES:
        return None
    source = file.read_bytes()
    lines = source.decode(errors="replace").split("\n")
    return _Source([line.rstrip("\r") for line in lines], spans(file.suffix, source))


def _words(command: str) -> list[str]:
    """The words of a shell command, without the signs between its parts."""
    try:
        reader = shlex.shlex(command, posix=True, punctuation_chars=True)
        reader.whitespace_split = True
        # A `#` is most often part of a pattern, and everything after it would be lost.
        reader.commenters = ""
        return list(reader)
    except ValueError:
        # A quote that doesn't close, as in a text that the command writes.
        return command.split()


def with_named_hits(body: bytes, namer: HitNamer) -> tuple[bytes, int]:
    """A request to a model, in the chat completions or the Messages format, with the search hits
    in its tool results named, and how many were. What is no such request comes back as it was."""
    try:
        asked = json.loads(body)
        messages = asked["messages"]
    except (ValueError, KeyError, TypeError):
        return body, 0
    commands: dict[str, str] = {}
    count = 0
    for message in messages:
        commands |= _commands_of(message)
        for result, key, call in _results_of(message):
            result[key], named = namer.name(commands.get(call, ""), result[key])
            count += named
    return (json.dumps(asked).encode(), count) if count else (body, 0)


def _commands_of(message: dict[str, Any]) -> dict[str, str]:
    """The command of each call in a model's message, by the call's id."""
    calls = [
        (call["id"], _input_in(call["function"]["arguments"]))
        for call in message.get("tool_calls") or []
    ]
    blocks = message["content"] if isinstance(message.get("content"), list) else []
    calls += [(block["id"], block["input"]) for block in blocks if block["type"] == "tool_use"]
    return {
        id: given["command"]
        for id, given in calls
        if isinstance(given, dict) and isinstance(given.get("command"), str)
    }


def _input_in(arguments: str) -> Any:
    """What a model wrote as the input of a call, or None when it isn't JSON."""
    try:
        return json.loads(arguments)
    except ValueError:
        return None


def _results_of(message: dict[str, Any]) -> list[tuple[dict[str, Any], str, str]]:
    """Where the text of each tool result in a message stands, as an object and its key, and the
    id of the call it answers."""
    content = message.get("content")
    if message.get("role") == "tool" and isinstance(content, str):
        return [(message, "content", message["tool_call_id"])]
    found = []
    for block in content if isinstance(content, list) else []:
        if block.get("type") != "tool_result":
            continue
        if isinstance(block.get("content"), str):
            found.append((block, "content", block["tool_use_id"]))
            continue
        parts = [part for part in block.get("content") or [] if part.get("type") == "text"]
        found += [(part, "text", block["tool_use_id"]) for part in parts]
    return found
