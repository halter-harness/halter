"""Count how Halter's sessions end and how its tools fail, per model, over the jobs of a run.

Each graded trial's session record is read with its grade. The counts are the ones the
failure-mix measurement fixes thresholds for: sessions that said they were done and failed,
failed sessions with an empty last reply or a call repeated three times in a row, tool calls that
went wrong, edit failures by cause, file writes by route, write commands that stopped on a syntax
error, and how much of the output was reasoning. Each guard message is counted too, by what the
model did after it.

Tool calls are taken from the model's replies and paired with their result lines by id, because
a call the boundary refused never writes a start line. A record that can't be read stops the
whole count, since a count over part of a run would mislead.
"""

import argparse
import json
import sys
from collections import Counter, defaultdict, deque
from collections.abc import Iterator, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.arm_reading import MOST_RECORD_BYTES
from halter_harness.atif_trace import RecordNotTraceable, read_record, reasoning_characters
from halter_harness.job_folder import JobRefused, Trial, read_job
from halter_harness.shell_writes import ROUTES, stopped_on_syntax_error, write_route
from halter_harness.trial_files import unreadable_reason

# The lines that carry the usage of one of the session's own model calls.
_USAGE_LINES = (
    "assistant_message",
    "model_call_failed",
    "model_call_stopped",
    "notes_written",
)
# How many times in a row the same call must be made to count as repeated.
_REPEATS = 3
# Why an edit call failed, read from the text its result showed the model.
_EDIT_CAUSES = (
    ("was not found in", "text_not_found"),
    ("times in", "text_found_more_than_once"),
    ("does not exist", "no_such_file"),
)
# Every count, in the order it is printed. Each is a number of sessions, calls or characters.
COUNTS = (
    "graded_sessions",
    "failed_sessions",
    "completed_and_failed",
    "failed_with_empty_last_reply",
    "failed_with_a_call_repeated",
    "replies",
    "tool_calls",
    "malformed_calls",
    "rejected_calls",
    "shell_calls",
    "shell_timed_out",
    "shell_non_zero_exit",
    "edit_calls",
    "edit_failed",
    "edit_failed_text_not_found",
    "edit_failed_text_found_more_than_once",
    "edit_failed_no_such_file",
    "edit_failed_input_does_not_fit",
    "edit_failed_other",
    "writes_by_edit",
    *(f"writes_by_{route}" for route in ROUTES),
    "shell_writes",
    "shell_writes_with_syntax_error",
    "output_tokens",
    "replies_with_reasoning",
    "reasoning_characters",
    "written_characters",
    "guard_messages",
    "after_guard_no_call",
    "after_guard_reading_only",
    "after_guard_changes",
)


class CountFailed(Exception):
    """A job or a record could not be read, so nothing is counted."""


class WrongShape(CountFailed):
    """A field the count reads is missing or of the wrong type."""


@dataclass
class _Call:
    """One tool call from a reply, with the line that gave its result once it is found."""

    name: str
    # The tool and its input as one text, so two calls compare equal when both are the same.
    asked: str
    input: Any
    malformed: bool
    result: dict[str, Any] | None = None


@dataclass(frozen=True)
class CountedSession:
    """One graded session's counts, with the model and job they belong to."""

    model: str
    job_name: str
    counts: Counter[str]


def read_sessions(job_folders: Sequence[Path]) -> Iterator[CountedSession]:
    """Count each graded trial of each job. Raises CountFailed naming the job or trial.

    A lost trial has no grade and is not counted. A graded trial must have left exactly one
    session record that can be read.
    """
    for folder in job_folders:
        job = read_job(folder)
        if isinstance(job, JobRefused):
            raise CountFailed(f"{folder}: " + "; ".join(job.reasons))
        for trial in job.trials:
            if trial.reward is None:
                continue
            lines = _record_lines(trial)
            try:
                model = _model_of(lines[0])
                counts = count_session(lines, failed=trial.reward == 0)
            except WrongShape as error:
                raise CountFailed(f"{trial.trial_name}: {error}") from error
            yield CountedSession(model=model, job_name=job.name, counts=counts)


def _record_lines(trial: Trial) -> list[dict[str, Any]]:
    """Read the lines of the one record a graded trial left. Raises CountFailed."""
    paths = sorted(trial.agent_dir.glob("halter/*/record.jsonl"))
    if len(paths) != 1:
        raise CountFailed(f"{trial.trial_name} left {len(paths)} session records, not one")
    reason = unreadable_reason(paths[0], trial.agent_dir, MOST_RECORD_BYTES)
    if reason is not None:
        raise CountFailed(f"{trial.trial_name}: its session record {reason}")
    try:
        lines = read_record(paths[0])
    except (OSError, RecordNotTraceable) as error:
        raise CountFailed(f"{trial.trial_name}: {error}") from error
    if not lines or lines[0].get("type") != "session_started":
        raise CountFailed(f"{trial.trial_name}: its record does not start with the session")
    return lines


def _model_of(first: dict[str, Any]) -> str:
    """The model the session's profile names. Raises WrongShape."""
    model = _field(_field(first, "profile", dict), "model", dict)
    return _field(model, "id", str)


def count_session(lines: Sequence[dict[str, Any]], failed: bool) -> Counter[str]:
    """Count one graded session's record. Raises WrongShape on a field of the wrong type.

    `failed` is the grade: a grader that ran out of time has already been read as a fail.
    """
    replies = [line for line in lines if line.get("type") == "assistant_message"]
    calls = _calls(lines)
    counts: Counter[str] = Counter(graded_sessions=1, failed_sessions=int(failed))
    if failed:
        ended = [line for line in lines if line.get("type") == "prompt_ended"]
        last_reason = _field(ended[-1], "reason", str) if ended else None
        counts["completed_and_failed"] = int(last_reason == "completed")
        counts["failed_with_empty_last_reply"] = int(bool(replies) and _is_empty(replies[-1]))
        counts["failed_with_a_call_repeated"] = int(_has_repeats(calls))
    counts["replies"] = len(replies)
    counts.update(_call_counts(calls))
    counts.update(_output_counts(lines, replies))
    counts.update(_after_guards(lines))
    return counts


def _after_guards(lines: Sequence[dict[str, Any]]) -> Counter[str]:
    """Count each guard message by what the model did after it, until its prompt ended: no
    further call, only calls that changed no file, or at least one call that wrote one and
    completed. A write that failed, or that the boundary refused, changed nothing."""
    counts: Counter[str] = Counter()
    for at, line in enumerate(lines):
        if line.get("type") != "guard_message":
            continue
        counts["guard_messages"] += 1
        rest = lines[at + 1 :]
        end = next(
            (index for index, later in enumerate(rest) if later.get("type") == "prompt_ended"),
            len(rest),
        )
        calls = _calls(rest[:end])
        if not calls:
            counts["after_guard_no_call"] += 1
        elif any(_writes(call) for call in calls):
            counts["after_guard_changes"] += 1
        else:
            counts["after_guard_reading_only"] += 1
    return counts


def _writes(call: _Call) -> bool:
    """Whether a call wrote a file: an edit, or a shell command with a write route, that
    completed."""
    if _status(call) != "completed":
        return False
    if call.name == "edit":
        return True
    command = call.input.get("command") if isinstance(call.input, dict) else None
    return call.name == "shell" and isinstance(command, str) and write_route(command) is not None


def _calls(lines: Sequence[dict[str, Any]]) -> list[_Call]:
    """Every tool call the replies asked for, in order, each with its result line.

    A server may give a call in a later turn the id of an earlier one, so a result line goes to
    the oldest call with its id that has no result yet.
    """
    calls: list[_Call] = []
    waiting: defaultdict[str, deque[_Call]] = defaultdict(deque)
    for line in lines:
        if line.get("type") == "assistant_message":
            for block in _blocks(line):
                asked = _asked_call(block)
                if asked is not None:
                    calls.append(asked)
                    waiting[_field(block, "id", str)].append(asked)
        elif line.get("type") == "tool_call_finished":
            call_id = line.get("call_id")
            if isinstance(call_id, str) and waiting[call_id]:
                waiting[call_id].popleft().result = line
    return calls


def _asked_call(block: dict[str, Any]) -> _Call | None:
    """The call a reply's block asks for, None for a block that asks for none."""
    kind = block.get("type")
    if kind not in ("tool_call", "malformed_tool_call"):
        return None
    name = _field(block, "name", str)
    malformed = kind == "malformed_tool_call"
    given = _field(block, "arguments", str) if malformed else block.get("input")
    return _Call(name, json.dumps([name, given], sort_keys=True), given, malformed)


def _blocks(reply: dict[str, Any]) -> list[dict[str, Any]]:
    """A reply's blocks, each checked to be an object. Raises WrongShape."""
    blocks = _field(reply, "blocks", list)
    if not all(isinstance(block, dict) for block in blocks):
        raise WrongShape("a reply's block is not an object")
    return blocks


def _is_empty(reply: dict[str, Any]) -> bool:
    """Whether a reply asked for no tool and wrote no text but white space."""
    for block in _blocks(reply):
        if block.get("type") != "text":
            return False
        if _field(block, "text", str).strip():
            return False
    return True


def _has_repeats(calls: Sequence[_Call]) -> bool:
    """Whether the same call, tool and input alike, was asked for three or more times in a row."""
    run = 0
    for index, call in enumerate(calls):
        run = run + 1 if index and call.asked == calls[index - 1].asked else 1
        if run >= _REPEATS:
            return True
    return False


def _call_counts(calls: Sequence[_Call]) -> Counter[str]:
    """Count the calls that went wrong, the edit failures and the file writes."""
    counts: Counter[str] = Counter(tool_calls=len(calls))
    for call in calls:
        status = _status(call)
        counts["malformed_calls"] += call.malformed
        counts["rejected_calls"] += status == "rejected"
        if call.name == "edit":
            counts.update(_edit_counts(call, status))
        elif call.name == "shell":
            counts.update(_shell_counts(call, status))
    return counts


def _status(call: _Call) -> str | None:
    """How the call ended, or None when the record holds no result for it."""
    return None if call.result is None else _field(call.result, "status", str)


def _output(call: _Call) -> str:
    """The text the call's result showed the model, empty when there is none."""
    return "" if call.result is None else _field(call.result, "output", str)


def _edit_counts(call: _Call, status: str | None) -> Counter[str]:
    """Count an edit call as a write, and its failure by cause when it failed."""
    counts: Counter[str] = Counter(edit_calls=1, writes_by_edit=1)
    if status not in ("failed", "rejected"):
        return counts
    counts["edit_failed"] = 1
    if status == "rejected":
        counts["edit_failed_input_does_not_fit"] = 1
        return counts
    output = _output(call)
    cause = next((cause for text, cause in _EDIT_CAUSES if text in output), "other")
    counts[f"edit_failed_{cause}"] = 1
    return counts


def _shell_counts(call: _Call, status: str | None) -> Counter[str]:
    """Count a shell call's timeout, its exit status and, when it writes a file, its route."""
    counts: Counter[str] = Counter(shell_calls=1, shell_timed_out=int(status == "timed_out"))
    if status == "completed":
        exit_code = call.result.get("exit_code") if call.result else None
        counts["shell_non_zero_exit"] = int(isinstance(exit_code, int) and exit_code != 0)
    command = call.input.get("command") if isinstance(call.input, dict) else None
    route = write_route(command) if isinstance(command, str) else None
    if route is not None:
        counts["shell_writes"] = 1
        counts[f"writes_by_{route}"] = 1
        stopped = stopped_on_syntax_error(_output(call), route)
        counts["shell_writes_with_syntax_error"] = int(stopped)
    return counts


def _output_counts(
    lines: Sequence[dict[str, Any]], replies: Sequence[dict[str, Any]]
) -> Counter[str]:
    """Count the output tokens, and the characters of reasoning against all the model wrote."""
    counts: Counter[str] = Counter()
    for line in lines:
        if line.get("type") in _USAGE_LINES and line.get("usage") is not None:
            counts["output_tokens"] += _field(_field(line, "usage", dict), "output_tokens", int)
    for reply in replies:
        reasoning = _reasoning_characters(reply)
        counts["replies_with_reasoning"] += reasoning > 0
        counts["reasoning_characters"] += reasoning
        counts["written_characters"] += reasoning + sum(map(_written, _blocks(reply)))
    return counts


def _reasoning_characters(reply: dict[str, Any]) -> int:
    """The characters of reasoning a reply's host sent as plain text, 0 when it sent none."""
    content = reply.get("provider_content")
    if not isinstance(content, dict) or "message" not in content or "provider" not in content:
        return 0
    return reasoning_characters(content)


def _written(block: dict[str, Any]) -> int:
    """How many characters the model wrote in one block of a reply."""
    kind = block.get("type")
    if kind == "text":
        return len(_field(block, "text", str))
    if kind == "malformed_tool_call":
        return len(_field(block, "arguments", str))
    return len(json.dumps(block.get("input"), ensure_ascii=False))


def _field[T](line: dict[str, Any], key: str, kind: type[T]) -> T:
    """Return a field, which must be present and of the given type. Raises WrongShape."""
    value = line.get(key)
    # True and false are numbers to Python, and no field this count reads is a flag.
    if not isinstance(value, kind) or isinstance(value, bool):
        raise WrongShape(f"a line's {key} is missing or not a {kind.__name__}")
    return value


def shares(counts: Counter[str]) -> dict[str, float | None]:
    """The shares the measurement's thresholds are read against, None where nothing was counted.

    The three guards' shares are of all graded sessions, not of the failed ones.
    """
    return {
        "completed_and_failed": _share(counts, "completed_and_failed", "graded_sessions"),
        "failed_with_empty_last_reply": _share(
            counts, "failed_with_empty_last_reply", "graded_sessions"
        ),
        "failed_with_a_call_repeated": _share(
            counts, "failed_with_a_call_repeated", "graded_sessions"
        ),
        "writes_by_edit": _share(counts, "writes_by_edit", "edit_calls", "shell_writes"),
        "edit_calls_failed": _share(counts, "edit_failed", "edit_calls"),
        "shell_writes_with_syntax_error": _share(
            counts, "shell_writes_with_syntax_error", "shell_writes"
        ),
        "reasoning_of_written": _share(counts, "reasoning_characters", "written_characters"),
    }


def _share(counts: Counter[str], part: str, *whole: str) -> float | None:
    total = sum(counts[name] for name in whole)
    return counts[part] / total if total else None


def tables(sessions: Iterator[CountedSession]) -> dict[str, Any]:
    """Sum the sessions' counts per model, over all its jobs and for each job on its own."""
    by_model: defaultdict[str, Counter[str]] = defaultdict(Counter)
    by_model_and_job: defaultdict[str, defaultdict[str, Counter[str]]] = defaultdict(
        lambda: defaultdict(Counter)
    )
    for session in sessions:
        by_model[session.model].update(session.counts)
        by_model_and_job[session.model][session.job_name].update(session.counts)
    return {
        model: {
            "all": _table(by_model[model]),
            "jobs": {
                job: _table(counts) for job, counts in sorted(by_model_and_job[model].items())
            },
        }
        for model in sorted(by_model)
    }


def _table(counts: Counter[str]) -> dict[str, Any]:
    return {"counts": {name: counts[name] for name in COUNTS}, "shares": shares(counts)}


def main(argv: Sequence[str] | None = None) -> int:
    """Print the counts as one JSON object. Exit 0 when counted, 1 when a job or record failed."""
    parser = argparse.ArgumentParser(
        prog="halter-failure-mix",
        description="Count how Halter's sessions end and how its tools fail, per model.",
    )
    parser.add_argument("jobs", type=Path, nargs="+", help="a finished Harbor job folder")
    arguments = parser.parse_args(argv)
    try:
        counted = tables(read_sessions(arguments.jobs))
    except CountFailed as error:
        print(f"halter-failure-mix: {error}", file=sys.stderr)
        return 1
    print(json.dumps(counted, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
