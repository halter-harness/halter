"""Check that a mini-swe-agent trace becomes lines of a Halter record."""

import copy
import json
from pathlib import Path
from typing import Any

import pytest
from jsonschema import Draft202012Validator

from halter_harness.mini_swe_record import NotConverted, record_lines

SCHEMA = Path(__file__).parents[2] / "schemas/record.schema.json"
TIME = "2027-01-10T09:00:00Z"


def step(message: str, *results: tuple[str, dict[str, Any]], calls: int | None = None) -> Any:
    """A reply that runs each command and gets its result. With `calls`, only the first few of the
    commands got one."""
    return {
        "source": "agent",
        "timestamp": TIME,
        "message": message,
        "model_name": "example-model-1",
        "tool_calls": [
            {"tool_call_id": f"call-{command}", "arguments": {"command": command}}
            for command, _ in results
        ],
        "observation": {
            "results": [{"content": json.dumps(result)} for _, result in results[:calls]]
        },
    }


TRACE = {
    "steps": [
        {"source": "system", "message": "You are a helpful assistant."},
        {
            "source": "user",
            "message": "Please solve this issue: Count the days.\n\nYou can execute bash commands "
            "is a sentence of it.\n\nYou can execute bash commands and edit files.",
        },
        step("I look.", ("ls", {"returncode": 0, "output": "a.py\n"})),
        step(
            "",
            ("cat big", {"returncode": 1, "output_head": "start", "output_tail": "end"}),
            ("submit", {"returncode": 0, "output": ""}),
            calls=1,
        ),
        {**step("It is done."), "tool_calls": None, "observation": None},
    ]
}


def test_a_trace_becomes_lines_the_records_schema_takes() -> None:
    """Halter reads them as it reads its own."""
    lines = record_lines(TRACE)
    validator = Draft202012Validator(json.loads(SCHEMA.read_text()))
    for line in lines:
        validator.validate(line)
    assert [line["seq"] for line in lines] == list(range(len(lines)))
    assert [line["parent"] for line in lines] == [None, *range(len(lines) - 1)]


def test_the_task_the_commands_and_the_last_words_are_kept() -> None:
    """The agent's own advice is cut off, and the last command has no result."""
    lines = record_lines(TRACE)
    task = "Count the days.\n\nYou can execute bash commands is a sentence of it."
    assert lines[0]["type"] == "session_started"
    assert lines[0]["profile"]["model"]["id"] == "example-model-1"
    assert (lines[1]["type"], lines[1]["prompt"], lines[1]["text"]) == ("prompt_started", 1, task)
    results = [
        (line["call_id"], line["exit_code"], line["output"])
        for line in lines
        if line["type"] == "tool_call_finished"
    ]
    assert results == [
        ("call-ls", 0, "exit code 0\na.py\n"),
        ("call-cat big", 1, "exit code 1\nend"),
    ]
    replies = [line for line in lines if line["type"] == "assistant_message"]
    assert [(one["turn"], one["stop"]) for one in replies] == [
        (1, "tool_use"),
        (2, "tool_use"),
        (3, "end_turn"),
    ]
    assert replies[0]["blocks"][0] == {"type": "text", "text": "I look."}
    assert [block["input"]["command"] for block in replies[1]["blocks"]] == ["cat big", "submit"]
    assert replies[2]["blocks"] == [{"type": "text", "text": "It is done."}]


def test_a_trace_of_another_shape_is_refused() -> None:
    """A guess at it would show the inspector a wrong task."""
    other_words = []
    for message in ("Please solve this issue: Count.", "Count.\n\nYou can execute bash commands"):
        other_words.append(copy.deepcopy(TRACE))
        other_words[-1]["steps"][1]["message"] = message
    no_reply = {"steps": TRACE["steps"][:2]}
    for trace in ({}, [], {"steps": []}, *other_words, no_reply):
        with pytest.raises(NotConverted):
            record_lines(trace)
