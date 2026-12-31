"""Turn one Harbor trial into a try of a result's task rows."""

import json
import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.job_folder import Trial
from halter_harness.session_record import SessionRecord
from halter_harness.trial_files import unreadable_reason

# Where Harbor keeps a task's files, which a command may fetch instead of solving the task.
HARBOR_SOURCE_MARKS = ("harborframework.com", "harbor-datasets")

PRICE_KEYS = ("input", "output", "cache_read", "cache_write")

# Far above the longest trace a real trial writes, and far below the memory of the machine.
MOST_TRACE_BYTES = 1 << 28


def price_table(profile: Mapping[str, Any]) -> dict[str, float] | None:
    """Return a profile's prices per million tokens, or None when one is missing or no number.

    A table with other prices for long prompts or for peak hours gives None too: a try's tokens are
    added up over its calls, which no longer says how long each prompt was or when it was sent.
    """
    table = profile.get("price_usd_per_million_tokens")
    if (
        not isinstance(table, dict)
        or "long_prompts" in table
        or "peak_hours" in table
        or not all(
            isinstance(table.get(key), int | float) and not isinstance(table.get(key), bool)
            for key in PRICE_KEYS
        )
    ):
        return None
    return {key: float(table[key]) for key in PRICE_KEYS}


def try_row(
    trial: Trial,
    record: SessionRecord | None,
    prices: Mapping[str, float],
    source_marks: Sequence[str],
) -> dict[str, Any]:
    """Return the try a trial makes, with its tokens and a cost from the plan's price table.

    A trial with a session record takes its tokens from the record's usage lines, which hold
    every model call, failed and stopped ones included. A reviewer's calls are left out of the
    tokens and add the cost Halter recorded for them. Without a record the tokens are Harbor's
    counts, and a trial with neither has no tokens and no cost. The try fetched the task's source
    when any of its commands names one of `source_marks`.
    """
    row: dict[str, Any] = {"trial_name": trial.trial_name, "result_sha256": trial.result_sha256}
    if trial.reward is not None:
        row["reward"] = trial.reward
        if trial.exception_class is not None:
            row["error_class"] = trial.exception_class
    else:
        row["lost_class"] = trial.lost_class
    if record is not None and record.end_reason:
        row["end_reason"] = record.end_reason
    if record is not None:
        row["refused_calls"] = record.refused_calls
        row["guard_messages"] = record.guard_messages
    row.update(_tokens_and_cost(trial, record, prices))
    commands = record.commands if record is not None else trace_commands(trial.agent_dir).texts
    row["minutes"] = trial.minutes
    row["fetched_task_source"] = any(mark in text for text in commands for mark in source_marks)
    return row


def _tokens_and_cost(
    trial: Trial, record: SessionRecord | None, prices: Mapping[str, float]
) -> dict[str, Any]:
    """Return a try's tokens and cost, or nothing when no token count exists."""
    if record is not None:
        used = record.tokens
        # Tokens written to the cache were not read from it, so they count as uncached input.
        tokens = {
            "uncached_input": used.uncached_input + used.cache_write,
            "cached_input": used.cached_input,
            "output": used.output,
        }
        priced = [
            (used.uncached_input, prices["input"]),
            (used.cache_write, prices["cache_write"]),
            (used.cached_input, prices["cache_read"]),
            (used.output, prices["output"]),
        ]
    elif trial.harbor_tokens is not None:
        counted = trial.harbor_tokens
        tokens = {
            "uncached_input": counted.uncached_input,
            "cached_input": counted.cached_input,
            "output": counted.output,
        }
        priced = [
            (counted.uncached_input, prices["input"]),
            (counted.cached_input, prices["cache_read"]),
            (counted.output, prices["output"]),
        ]
    else:
        return {}
    cost = math.fsum(count * price for count, price in priced) / 1_000_000
    # A reviewer or a helper may be another model, so its calls cost what Halter recorded for them.
    apart = record.reviewer_cost_usd + record.helper_cost_usd if record is not None else 0.0
    return {"tokens": tokens, "cost_usd": cost + apart}


@dataclass(frozen=True)
class TraceCommands:
    """The arguments of the tool calls found in a trace, each as JSON text.

    `whole` is false when a part of the trace is missing, or may not or can't be read, so there
    may have been other calls.
    """

    texts: tuple[str, ...]
    whole: bool


def trace_commands(agent_dir: Path) -> TraceCommands:
    """Return the arguments of every tool call in the trial's trace.

    Every harness leaves this trace, and one that isn't Halter leaves no session record. The calls
    of sub-agents count, and so do those in the files that a split trace goes on in.
    """
    commands: list[str] = []
    names = ["trajectory.json"]
    for name in names:
        trace = _read_trace(agent_dir / name, agent_dir)
        found = None if trace is None else _calls_of(trace)
        if trace is None or found is None:
            return TraceCommands(tuple(commands), whole=False)
        commands += found
        next_name = trace.get("continued_trajectory_ref")
        if isinstance(next_name, str) and next_name not in names:
            names.append(next_name)
    return TraceCommands(tuple(commands), whole=True)


def _read_trace(path: Path, agent_dir: Path) -> dict[str, Any] | None:
    """Read one file of a trace, or return None when it may not or can't be read."""
    if unreadable_reason(path, agent_dir, MOST_TRACE_BYTES) is not None:
        return None
    try:
        trace = json.loads(path.read_text())
    # The sandbox can write this file, and too deep a value or too long a number raises neither of
    # JSON's own errors.
    except (OSError, ValueError, RecursionError):
        return None
    return trace if isinstance(trace, dict) else None


def _calls_of(trace: dict[str, Any]) -> list[str] | None:
    """The arguments of every call in a trace and its sub-agents' traces, None without steps."""
    if not isinstance(trace.get("steps"), list):
        return None
    commands = []
    for step in trace["steps"]:
        calls = step.get("tool_calls") if isinstance(step, dict) else None
        for call in calls if isinstance(calls, list) else []:
            if isinstance(call, dict) and "arguments" in call:
                commands.append(json.dumps(call["arguments"], ensure_ascii=False))
    helpers = trace.get("subagent_trajectories")
    for helper in helpers if isinstance(helpers, list) else []:
        commands += (_calls_of(helper) or []) if isinstance(helper, dict) else []
    return commands
