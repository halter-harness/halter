"""What the eval tool reads from a Halter session record: the build, the profile, the tokens, the
end reason, the models that answered, the commands that ran and the calls the boundary refused.

A record is one JSON object per line, as `schemas/record.schema.json` describes. A last line cut
short by a kill is skipped, the way Halter itself treats it. Every line is read, those on a
branch that a rewind left included: its tokens were paid for and its commands ran. The sandbox can
write the folder a record sits in, so every field read is checked for its type before it is used.
"""

from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from itertools import chain
from pathlib import Path
from typing import Any

from halter_harness.atif_trace import RecordNotTraceable
from halter_harness.atif_trace import read_record as read_lines
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason

# The lines that carry the usage of one model call: a reply, a call that failed after it spent
# tokens, a call stopped part way, and the calls for notes and for a title.
_USAGE_LINES = (
    "assistant_message",
    "model_call_failed",
    "model_call_stopped",
    "notes_written",
    "part_titled",
)
# The line that carries the usage of one review: a question put to the reviewer model, which may
# be another model at other prices.
_REVIEW_LINE = "approval_reviewed"
_USAGE_KEYS = ("input_tokens", "cache_read_tokens", "cache_write_tokens", "output_tokens")

_Lines = list[dict[str, Any]]


@dataclass(frozen=True)
class RecordTokens:
    """Every token a session's model calls used, failed and stopped calls included."""

    uncached_input: int
    cached_input: int
    cache_write: int
    output: int


@dataclass(frozen=True)
class SessionRecord:
    """The parts of one session record that a result needs.

    `tokens` are the session's own model calls. A reviewer's calls are kept apart in
    `reviewer_tokens` with the cost Halter recorded for them, since the reviewer may be another
    model that the plan's prices don't cover. So are the calls of the helpers, in `helper_tokens`.
    `recorded_cost_usd` holds all of them. `commands` holds those of the helpers too, after the
    session's own.
    """

    version: str
    commit: str
    dirty: bool
    profile_sha256: str
    profile: dict[str, Any]
    tokens: RecordTokens
    reviewer_tokens: RecordTokens
    reviewer_cost_usd: float
    helper_tokens: RecordTokens
    helper_cost_usd: float
    recorded_cost_usd: float
    end_reason: str | None
    models: frozenset[str]
    backend_ids: frozenset[str]
    commands: tuple[str, ...]
    refused_calls: int
    guard_messages: int


class _WrongShape(Exception):
    """A field the eval tool reads is missing or of the wrong type."""


def read_record(path: Path, through_seq: int | None = None) -> SessionRecord | str | None:
    """Read a session record, say why it can't be read, or return None when it holds no line.

    With `through_seq` only the lines up to the one with that number count, so the tokens are those
    the session had used by then.

    None means the record has no complete line at all, which a kill right after Halter created
    the file leaves. The end reason is the last prompt's, or None when the session was killed
    before any prompt ended. A record whose first line is not the session's start, or names a
    format this package does not know, is refused. So is one whose model was changed part way: a
    result belongs to one profile, and the plan's prices cover that one alone.

    Each helper has a record of its own beside this one, which is read too. One that a kill left
    without a line, or without its file, had done nothing yet. One that can't be read makes the
    whole record unreadable.
    """
    try:
        lines = read_lines(path)
    except OSError as error:
        return f"{path}: can't be read: {error}"
    except RecordNotTraceable as error:
        return str(error)
    if not lines:
        return None
    if lines[0].get("type") != "session_started":
        return f"{path}: does not start with the session's first line"
    try:
        if through_seq is not None:
            lines = [line for line in lines if _field(line, "seq", int) <= through_seq]
        return _session_record(lines, _helper_records(path.parent, lines))
    except _WrongShape as error:
        return f"{path}: {error}"


def _helper_records(session: Path, lines: Sequence[dict[str, Any]]) -> dict[int, _Lines]:
    """Return the lines of each helper's own record, by the helper's number. Raises _WrongShape."""
    records: dict[int, _Lines] = {}
    for line in lines:
        if line.get("type") != "helper_started":
            continue
        number = _field(line, "helper", int)
        path = session / "helpers" / str(number) / "record.jsonl"
        if not path.exists() and not path.is_symlink():
            records[number] = []
            continue
        reason = unreadable_reason(path, session, MOST_RECORD_BYTES)
        if reason is not None:
            raise _WrongShape(f"the record of helper {number} {reason}")
        try:
            records[number] = read_lines(path)
        except (OSError, RecordNotTraceable) as error:
            raise _WrongShape(f"the record of helper {number} can't be read: {error}") from error
    return records


def _helper_usage(
    lines: Sequence[dict[str, Any]], helpers: Mapping[int, _Lines]
) -> list[dict[str, Any]]:
    """Return what the helpers' calls used, as lines with a usage and a cost. Raises _WrongShape.

    The line that ends a helper adds its calls up. A session killed while one ran has no such line,
    so those calls come from the helper's own record.
    """
    ended = {
        _field(line, "helper", int): _field(line, "used", dict)
        for line in lines
        if line.get("type") == "helper_ended"
    }
    left = (record for number, record in helpers.items() if number not in ended)
    calls = (line for record in left for line in record if _has_usage(line))
    return [*ended.values(), *calls]


def _has_usage(line: dict[str, Any]) -> bool:
    return line.get("type") in (*_USAGE_LINES, _REVIEW_LINE)


def _session_record(
    lines: Sequence[dict[str, Any]], helper_records: Mapping[int, _Lines]
) -> SessionRecord:
    """Read the parts a result needs from a record's lines and those of its helpers.

    Raises _WrongShape.
    """
    first = lines[0]
    if any(line.get("type") == "session_changed" and "profile" in line for line in lines):
        raise _WrongShape("its model was changed part way, so it is no run of one profile")
    build = _field(first, "halter", dict)
    replies = [line for line in lines if line.get("type") == "assistant_message"]
    usage_lines = [line for line in lines if line.get("type") in _USAGE_LINES]
    review_lines = [line for line in lines if line.get("type") == _REVIEW_LINE]
    helpers = _helper_usage(lines, helper_records)
    ended = [line for line in lines if line.get("type") == "prompt_ended"]
    return SessionRecord(
        version=_field(build, "version", str),
        commit=_field(build, "commit", str),
        dirty=_field(build, "dirty", bool),
        profile_sha256=_field(first, "profile_sha256", str),
        profile=_field(first, "profile", dict),
        tokens=_tokens(usage_lines),
        reviewer_tokens=_tokens(review_lines),
        reviewer_cost_usd=sum(_cost(line) for line in review_lines),
        helper_tokens=_tokens(helpers),
        helper_cost_usd=sum(_cost(used) for used in helpers),
        recorded_cost_usd=sum(_cost(used) for used in usage_lines + review_lines + helpers),
        end_reason=_field(ended[-1], "reason", str) if ended else None,
        models=frozenset(_field(line, "model", str) for line in replies),
        backend_ids=frozenset(
            _field(line, "backend", str) for line in replies if line.get("backend") is not None
        ),
        commands=_commands([*lines, *chain(*helper_records.values())]),
        refused_calls=_refused_calls(lines),
        guard_messages=sum(line.get("type") == "guard_message" for line in lines),
    )


def _field[T](line: dict[str, Any], key: str, kind: type[T]) -> T:
    """Return a field of a line, which must be present and of the given type."""
    value = line.get(key)
    # True and false are numbers to Python, but never a count in a record.
    if not isinstance(value, kind) or (kind is not bool and isinstance(value, bool)):
        raise _WrongShape(f"a line's {key} is missing or not a {kind.__name__}")
    return value


def _tokens(usage_lines: Sequence[dict[str, Any]]) -> RecordTokens:
    """Sum the usage of the lines, so a trial killed before its prompt ended still counts."""
    usages = [_field(line, "usage", dict) for line in usage_lines if line.get("usage") is not None]
    sums = {key: sum(_field(usage, key, int) for usage in usages) for key in _USAGE_KEYS}
    return RecordTokens(
        uncached_input=sums["input_tokens"],
        cached_input=sums["cache_read_tokens"],
        cache_write=sums["cache_write_tokens"],
        output=sums["output_tokens"],
    )


def _cost(line: dict[str, Any]) -> float:
    """Return the cost a usage line shows, nothing when it shows none."""
    cost = line.get("cost_usd")
    if cost is None:
        return 0.0
    if isinstance(cost, bool) or not isinstance(cost, int | float):
        raise _WrongShape("a line's cost_usd is not a number")
    return float(cost)


def _commands(lines: Sequence[dict[str, Any]]) -> tuple[str, ...]:
    """Return the text of every command the model started, also as a background job."""
    return tuple(
        line["input"]["command"]
        for line in lines
        if line.get("type") == "tool_call_started"
        and line.get("name") in ("shell", "job")
        and isinstance(line.get("input"), dict)
        and isinstance(line["input"].get("command"), str)
    )


def _refused_calls(lines: Sequence[dict[str, Any]]) -> int:
    """Count the calls the session's boundary refused: by a rule, by a setting or by a no."""
    finished = [line for line in lines if line.get("type") == "tool_call_finished"]
    return sum(_field(line, "status", str) == "refused" for line in finished)
