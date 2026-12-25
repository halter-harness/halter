"""Turn the trace of a mini-swe-agent try into the lines of a Halter record, for the inspector.

They hold what the inspector is shown of a session: the user's words, the commands with the end of
each one's output, and the last words. The rest of a record, such as the tokens, is left out, so
nothing else should be counted from them.
"""

import json
from collections.abc import Sequence
from typing import Any

# What mini-swe-agent writes around the task. Its own advice below the task is no user's words.
_BEFORE_TASK = "Please solve this issue: "
_AFTER_TASK = "\n\nYou can execute bash commands"


class NotConverted(Exception):
    """The trace is not one that mini-swe-agent leaves, for the reason given."""


def record_lines(trace: Any) -> list[dict[str, Any]]:
    """The record of `trace`, which is a trajectory.json that Harbor wrote for mini-swe-agent.

    Raises NotConverted when it is of another shape.
    """
    try:
        steps = trace["steps"]
        prompt = {"type": "prompt_started", "prompt": 1, "text": _task(steps[1]["message"])}
        replies = [step for step in steps if step["source"] == "agent"]
        entries = [_first_line(replies[0]["model_name"]), prompt] if replies else []
        for turn, step in enumerate(replies, start=1):
            entries += _of_reply(turn, step)
        times = [step["timestamp"] for step in replies]
    except (KeyError, IndexError, TypeError, AttributeError, ValueError) as error:
        raise NotConverted(f"it is no trace of mini-swe-agent: {error!r}") from error
    if not times:
        raise NotConverted("it holds no reply")
    return [
        {"seq": seq, "parent": seq - 1 if seq else None, "ts": times[0], **entry}
        for seq, entry in enumerate(entries)
    ]


def _first_line(model: str) -> dict[str, Any]:
    """Line 0, which every record needs. Only the model in it is the try's own."""
    unknown = "0" * 64
    settings = {"provider": "openai-compatible", "id": model, "max_output_tokens": 1}
    return {
        "type": "session_started",
        "schema_version": 3,
        "session_id": "mini-swe-agent",
        "mode": "headless",
        "halter": {"version": "0.0.0", "commit": "unknown", "dirty": False},
        "profile_sha256": unknown,
        "profile": {"schema_version": 1, "model": settings},
        "prompt": {"version": 1, "sha256": unknown, "text": "Not kept."},
        "tools": [],
        "limits": {"max_turns": 1, "max_seconds": 1},
        "workspace": "/",
    }


def _task(message: str) -> str:
    """The task's words, without what mini-swe-agent writes around them."""
    if not message.startswith(_BEFORE_TASK) or _AFTER_TASK not in message:
        raise ValueError("its first message is not the one mini-swe-agent sends")
    return message.removeprefix(_BEFORE_TASK).rsplit(_AFTER_TASK, 1)[0]


def _of_reply(turn: int, step: dict[str, Any]) -> list[dict[str, Any]]:
    """The lines of one reply and of the commands it ran."""
    calls = step.get("tool_calls") or []
    results = (step.get("observation") or {}).get("results", [])
    said = [{"type": "text", "text": step["message"]}] if step["message"] else []
    blocks = said + [
        {
            "type": "tool_call",
            "id": call["tool_call_id"],
            "name": "shell",
            "input": {"command": call["arguments"]["command"]},
        }
        for call in calls
    ]
    reply = {
        "type": "assistant_message",
        "turn": turn,
        "stop": "tool_use" if calls else "end_turn",
        "blocks": blocks,
        "model": step["model_name"],
        "provider_content": {"provider": "openai-compatible", "message": None},
    }
    # The last command only says that the work is done, and mini-swe-agent keeps no result of it.
    return [reply, *_of_calls(calls, results)]


def _of_calls(
    calls: Sequence[dict[str, Any]], results: Sequence[dict[str, Any]]
) -> list[dict[str, Any]]:
    """The two lines of each command that has a result."""
    lines = []
    for call, result in zip(calls, results, strict=False):
        exit_code, output = _result(result["content"])
        call_id = call["tool_call_id"]
        lines += [
            {
                "type": "tool_call_started",
                "call_id": call_id,
                "name": "shell",
                "input": {"command": call["arguments"]["command"]},
            },
            {
                "type": "tool_call_finished",
                "call_id": call_id,
                "status": "completed",
                "output": f"exit code {exit_code}\n{output}",
                "exit_code": exit_code,
                "bytes_left_out": 0,
            },
        ]
    return lines


def _result(content: str) -> tuple[int, str]:
    """A command's exit code and what it printed, of which only the two ends are kept when it was
    long."""
    said = json.loads(content)
    output = said.get("output")
    return said["returncode"], said["output_tail"] if output is None else output
