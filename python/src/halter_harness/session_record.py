"""What the eval tool reads from a Halter session record: the build, the profile, the tokens, the
end reason, the models that answered and the commands that ran.

A record is one JSON object per line, as `schemas/record.schema.json` describes. A last line cut
short by a kill is skipped, the way Halter itself treats it.
"""

import json
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

# The lines that carry the usage of one model call: a reply, a call that failed after it spent
# tokens, and a call stopped part way.
_USAGE_LINES = ("assistant_message", "model_call_failed", "model_call_stopped")


@dataclass(frozen=True)
class RecordTokens:
    """Every token a session's model calls used, failed and stopped calls included."""

    uncached_input: int
    cached_input: int
    cache_write: int
    output: int


@dataclass(frozen=True)
class SessionRecord:
    """The parts of one session record that a result needs."""

    version: str
    commit: str
    dirty: bool
    profile_sha256: str
    profile: dict[str, Any]
    tokens: RecordTokens
    recorded_cost_usd: float
    end_reason: str | None
    models: frozenset[str]
    backend_ids: frozenset[str]
    commands: tuple[str, ...]


def read_record(path: Path) -> SessionRecord | str:
    """Read a session record, or say why it can't be read.

    The end reason is the last prompt's, or None when the session was killed before any prompt
    ended. A record whose first line is not the session's start is refused.
    """
    try:
        lines = _lines(path.read_text())
    except (OSError, UnicodeDecodeError, ValueError) as error:
        return f"{path}: can't be read: {error}"
    if not lines or lines[0].get("type") != "session_started":
        return f"{path}: does not start with the session's first line"
    first = lines[0]
    try:
        return SessionRecord(
            version=first["halter"]["version"],
            commit=first["halter"]["commit"],
            dirty=first["halter"]["dirty"],
            profile_sha256=first["profile_sha256"],
            profile=first["profile"],
            tokens=_tokens(lines),
            recorded_cost_usd=sum(
                line.get("cost_usd") or 0.0 for line in lines if line["type"] in _USAGE_LINES
            ),
            end_reason=_end_reason(lines),
            models=frozenset(
                line["model"] for line in lines if line["type"] == "assistant_message"
            ),
            backend_ids=frozenset(
                line["backend"]
                for line in lines
                if line["type"] == "assistant_message" and line.get("backend")
            ),
            commands=tuple(
                line["input"]["command"]
                for line in lines
                if line["type"] == "tool_call_started"
                and line["name"] == "shell"
                and isinstance(line.get("input"), dict)
                and isinstance(line["input"].get("command"), str)
            ),
        )
    except (KeyError, TypeError) as error:
        return f"{path}: a line lacks a field the eval tool reads: {error}"


def _lines(text: str) -> list[dict[str, Any]]:
    """Parse every line, dropping a last line that a kill cut short. Raises ValueError otherwise."""
    raw = text.splitlines()
    lines = []
    for number, line in enumerate(raw):
        try:
            lines.append(json.loads(line))
        except json.JSONDecodeError as error:
            if number == len(raw) - 1:
                break
            raise ValueError(f"line {number} is not JSON: {error}") from error
    return lines


def _tokens(lines: Sequence[dict[str, Any]]) -> RecordTokens:
    """Sum the usage of every model call, so a trial killed before its prompt ended still counts."""
    usages = [line["usage"] for line in lines if line["type"] in _USAGE_LINES and line.get("usage")]
    return RecordTokens(
        uncached_input=sum(usage["input_tokens"] for usage in usages),
        cached_input=sum(usage["cache_read_tokens"] for usage in usages),
        cache_write=sum(usage["cache_write_tokens"] for usage in usages),
        output=sum(usage["output_tokens"] for usage in usages),
    )


def _end_reason(lines: Sequence[dict[str, Any]]) -> str | None:
    """Return the reason the last prompt ended, or None when no prompt ended."""
    ended = [line for line in lines if line["type"] == "prompt_ended"]
    return ended[-1]["reason"] if ended else None
