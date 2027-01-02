"""Tests for the ATIF trace made from a session record, on the core fixture and made-up lines."""

import json
from pathlib import Path
from typing import Any

import pytest
from harbor.models.trajectories import Trajectory

from halter_harness.atif_trace import (
    RecordNotTraceable,
    active_path,
    read_record,
    reasoning_characters,
    trace_from_record,
)

RECORD = Path(__file__).resolve().parents[2] / "crates/halter-core/tests/fixtures/record.jsonl"


def fixture_lines() -> list[dict[str, Any]]:
    return read_record(RECORD)


def trace() -> dict[str, Any]:
    return trace_from_record(fixture_lines())


def trace_of(lines: list[dict[str, Any]]) -> dict[str, Any]:
    """The trace of these lines, numbered as the lines of one straight conversation."""
    return trace_from_record(
        [{**line, "seq": at, "parent": at - 1 if at else None} for at, line in enumerate(lines)]
    )


def steps_by_source(source: str) -> list[dict[str, Any]]:
    return [step for step in trace()["steps"] if step["source"] == source]


def reply(turn: int, blocks: list[dict[str, Any]], **fields: Any) -> dict[str, Any]:
    """A made-up assistant_message line."""
    line: dict[str, Any] = {
        "seq": 50 + turn,
        "ts": "2027-01-10T10:00:00.000Z",
        "type": "assistant_message",
        "turn": turn,
        "stop": "end_turn",
        "blocks": blocks,
        "usage": None,
        "cost_usd": None,
        "model": "example-model-1",
        "provider_content": {"provider": "openai-compatible", "message": {"role": "assistant"}},
    }
    line.update(fields)
    return line


def test_the_trace_is_atif_1_7_that_harbors_model_accepts():
    document = trace()
    assert document["schema_version"] == "ATIF-v1.7"
    Trajectory.model_validate(document)


def test_the_agent_names_halter_its_commit_the_model_and_the_tools():
    agent = trace()["agent"]
    assert agent["name"] == "halter"
    assert agent["version"] == "0.1.0+" + "2" * 40
    assert agent["model_name"] == "example-model-1"
    assert [tool["function"]["name"] for tool in agent["tool_definitions"]] == ["shell", "edit"]
    assert agent["tool_definitions"][1]["function"]["parameters"]["required"] == [
        "path",
        "old_text",
        "new_text",
    ]


def test_a_dirty_build_says_so_in_its_version():
    lines = fixture_lines()
    lines[0]["halter"]["dirty"] = True
    assert trace_of(lines)["agent"]["version"].endswith("-dirty")


def test_the_first_step_is_the_system_prompt():
    first = trace()["steps"][0]
    assert (first["source"], first["message"]) == (
        "system",
        "You are Halter, a coding agent working in a terminal.",
    )
    assert first["extra"] == {"prompt_version": 1, "prompt_sha256": "4" * 64}


def test_steps_follow_the_record_numbered_from_one():
    document = trace()
    assert [step["step_id"] for step in document["steps"]] == list(range(1, 8))
    assert [step["source"] for step in document["steps"]] == [
        "system",
        "user",
        "agent",
        "agent",
        "agent",
        "user",
        "user",
    ]


def test_a_guard_message_is_a_user_step_marked_with_its_guard():
    guarded = trace_from_record(read_record(RECORD.with_name("guard_record.jsonl")))
    users = [step for step in guarded["steps"] if step["source"] == "user"]
    assert [step["extra"].get("guard") for step in users] == [None, "finish_check"]
    assert users[1]["message"].startswith("Before this counts as finished")
    # The guard's step sits between the reply it follows and the reply it asked for.
    sources = [step["source"] for step in guarded["steps"]]
    at = guarded["steps"].index(users[1])
    assert sources[at - 1 : at + 2] == ["agent", "user", "agent"]


def test_a_compaction_is_a_user_step_with_what_the_model_reads_from_then_on():
    lines = read_record(RECORD.with_name("long_run_record.jsonl"))
    compacted = [line for line in lines if line["type"] == "compacted"]
    steps = trace_from_record(lines)["steps"]
    at = [index for index, step in enumerate(steps) if "compaction" in step["extra"]]
    assert [(steps[index]["source"], steps[index]["message"]) for index in at] == [
        ("user", line["digest"] + "\n" + line["user_words"]) for line in compacted
    ]
    assert steps[at[1]]["extra"]["compaction"] == {
        "because": "too_long",
        "through_seq": 14,
        "shortened": compacted[1]["shortened"],
        "calls": 1,
        "user_messages": 1,
        "tokens_before": 101000,
        "bytes_removed": 120,
    }
    # The notes it was made with come right before it.
    waiting = steps[at[0]]["extra"]["before_this_step"]
    assert [(line["type"], line["text"][:19]) for line in waiting] == [
        ("notes_written", "The test wants whol")
    ]


def test_each_run_of_the_check_goes_on_the_step_after_it():
    lines = read_record(RECORD.with_name("long_run_record.jsonl"))
    steps = trace_from_record(lines)["steps"]
    guard = next(step for step in steps if step["extra"].get("guard") == "check")
    ran = guard["extra"]["before_this_step"]
    assert [line["type"] for line in ran] == ["check_started", "check_finished"]
    assert (ran[1]["exit_code"], ran[1]["output"]) == (2, "1 test failed\n")


def test_the_start_and_the_end_of_a_job_go_on_the_step_after_them():
    lines = read_record(RECORD.with_name("job_record.jsonl"))
    steps = trace_from_record(lines)["steps"]
    told = [
        [(line["type"], line["job"]) for line in step["extra"].get("before_this_step", [])]
        for step in steps
        if step["source"] == "agent"
    ]
    assert told[:4] == [
        [],
        [("job_started", 1), ("job_started", 2)],
        [("job_ended", 2)],
        [("job_ended", 1)],
    ]


def helper_trace() -> dict[str, Any]:
    """The trace of the record with helpers, where three of the four have a document."""
    lines = read_record(RECORD.with_name("helper_record.jsonl"))
    return trace_from_record(lines, {number: trace() for number in (1, 2, 4)})


def test_a_helpers_trace_is_nested_and_the_reply_it_ran_after_points_at_it():
    document = helper_trace()
    Trajectory.model_validate(document)
    nested = document["subagent_trajectories"]
    assert [each["trajectory_id"] for each in nested] == ["helper-1", "helper-2", "helper-4"]
    assert nested[0]["steps"] == trace()["steps"]
    points = [
        (step["extra"]["turn"], result.get("source_call_id"), result["extra"]["role"], reference)
        for step in document["steps"]
        for result in step.get("observation", {}).get("results", [])
        for reference in result.get("subagent_trajectory_ref", [])
    ]
    assert points == [
        (1, "call_1", "explorer", {"trajectory_id": "helper-1"}),
        (3, None, "inspector", {"trajectory_id": "helper-2"}),
        (1, "call_4", "advisor", {"trajectory_id": "helper-4"}),
    ]


def test_an_inspections_faults_go_on_the_step_that_sends_them_back():
    steps = helper_trace()["steps"]
    sent = next(step for step in steps if step["extra"].get("guard") == "inspection")
    kinds = [line["type"] for line in sent["extra"]["before_this_step"]]
    assert kinds == ["helper_started", "helper_ended", "inspected"]
    assert sent["extra"]["before_this_step"][2]["findings"][0]["printed"] == "-1"


def test_a_helper_with_no_reply_before_it_is_refused():
    lines = read_record(RECORD.with_name("helper_record.jsonl"))
    inspector = next(line for line in lines if line.get("helper") == 2)
    numbered = [{**lines[0]}, {**inspector, "seq": 1, "parent": 0}]
    with pytest.raises(RecordNotTraceable, match="line 1: a helper with no reply before it"):
        trace_from_record(numbered, {2: trace()})


def test_a_prompt_and_a_message_mid_run_are_user_steps():
    users = steps_by_source("user")
    assert [step["message"] for step in users] == [
        "make the failing test in tests/test_dates.py pass",
        "now add a test for a leap year",
        "and one for the last day of February",
    ]
    assert [step["extra"].get("sent_mid_run") for step in users] == [None, None, True]


def test_a_reply_carries_its_text_reasoning_calls_tokens_and_cost():
    second = steps_by_source("agent")[1]
    assert second["message"] == "The test compares a timedelta with a number."
    assert second["reasoning_content"] == "days_between should return whole days."
    assert second["tool_calls"][0]["function_name"] == "edit"
    assert second["metrics"]["prompt_tokens"] == 600 + 2400
    assert second["metrics"]["cached_tokens"] == 2400
    assert second["extra"]["stop"] == "tool_use"
    assert second["extra"]["turn"] == 2


def test_a_result_sits_on_the_step_that_made_the_call():
    first = steps_by_source("agent")[0]
    (result,) = first["observation"]["results"]
    assert result["source_call_id"] == "call_1"
    assert result["content"].startswith("exit code 1\nFAIL: test_days_between")
    assert result["extra"] == {
        "status": "completed",
        "exit_code": 1,
        "duration_ms": 840,
        "bytes_left_out": 0,
    }


def test_a_result_after_a_resume_still_finds_its_call_and_keeps_the_file_hashes():
    edit = steps_by_source("agent")[1]
    (result,) = edit["observation"]["results"]
    assert result["source_call_id"] == "call_2"
    assert result["extra"]["before_sha256"] == "a" * 64
    assert result["extra"]["after_sha256"] == "b" * 64


def test_a_failed_model_call_goes_on_the_next_reply():
    first = steps_by_source("agent")[0]
    (failed,) = first["extra"]["calls_before_this_reply"]
    assert (failed["type"], failed["failure"]) == ("model_call_failed", {"kind": "overloaded"})
    assert "seq" not in failed and "parent" not in failed


def test_a_resume_goes_on_the_next_step():
    third = steps_by_source("agent")[2]
    (resumed,) = third["extra"]["before_this_step"]
    assert resumed["type"] == "session_resumed"
    assert resumed["calls_in_doubt"] == ["call_2"]


def test_calls_after_a_prompts_last_reply_go_on_its_ending():
    ending = trace()["extra"]["prompt_endings"][1]
    assert [line["type"] for line in ending["calls_after_last_reply"]] == [
        "model_call_failed",
        "model_call_stopped",
    ]


def test_notes_no_step_took_stay_in_the_trace_in_record_order():
    lines = fixture_lines()
    # Cut the record before prompt 2 ends, as a kill would.
    cut = [line for line in lines if line["seq"] <= 19] + [lines[-1]]
    left = trace_of(cut)["extra"]["after_last_step"]
    assert [line["type"] for line in left] == [
        "model_call_failed",
        "model_call_stopped",
        "context_cleared",
    ]


def test_the_totals_equal_the_records_failed_calls_included():
    final = trace()["final_metrics"]
    # The fixture's last prompt_ended: 3,800 fresh, 5,400 cached, 260 out, $0.00269.
    assert final == {
        "total_prompt_tokens": 9200,
        "total_completion_tokens": 260,
        "total_cached_tokens": 5400,
        "total_cost_usd": 0.00269,
        "total_steps": 7,
        "extra": {"turns": 3, "cache_write_tokens": 0},
    }


def test_the_trace_keeps_the_endings_profile_hash_and_limits():
    extra = trace()["extra"]
    assert extra["prompt_endings"][0] == {"prompt": 1, "reason": "completed"}
    assert extra["prompt_endings"][1]["reason"] == "cancelled"
    assert extra["halter"] == {"version": "0.1.0", "commit": "2" * 40, "dirty": False}
    assert extra["mode"] == "headless"
    assert extra["profile_sha256"] == "3" * 64
    assert extra["limits"]["max_turns"] == 150
    assert trace()["session_id"] == "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"


def test_a_record_that_stops_before_any_prompt_ends_has_only_a_step_count():
    document = trace_from_record(fixture_lines()[:4])
    assert document["final_metrics"] == {"total_steps": 2}
    assert document["extra"]["prompt_endings"] == []


def test_the_trace_holds_no_key_or_key_variable_value():
    text = json.dumps(trace())
    assert "EXAMPLE_API_KEY" not in text


def test_a_call_whose_input_was_not_json_keeps_its_text():
    block = {
        "type": "malformed_tool_call",
        "id": "call_9",
        "name": "shell",
        "arguments": '{"command": "ls',
        "error": "EOF while parsing a string",
    }
    lines = [fixture_lines()[0], reply(1, [block])]
    (call,) = trace_of(lines)["steps"][1]["tool_calls"]
    assert call["arguments"] == {}
    assert call["extra"] == {
        "arguments_text": '{"command": "ls',
        "not_json_because": "EOF while parsing a string",
    }


def test_a_tool_input_that_is_not_an_object_is_kept_under_input():
    block = {"type": "tool_call", "id": "call_9", "name": "shell", "input": "ls"}
    lines = [fixture_lines()[0], reply(1, [block])]
    assert trace_of(lines)["steps"][1]["tool_calls"][0]["arguments"] == {"input": "ls"}


def test_an_anthropic_reply_gives_its_thinking_as_reasoning():
    message = {
        "role": "assistant",
        "content": [
            {"type": "thinking", "thinking": "First look.", "signature": "made-up"},
            {"type": "text", "text": "Done."},
            {"type": "thinking", "thinking": "Then check."},
        ],
    }
    content = {"provider": "anthropic", "message": message}
    lines = [
        fixture_lines()[0],
        reply(1, [{"type": "text", "text": "Done."}], provider_content=content),
    ]
    assert trace_of(lines)["steps"][1]["reasoning_content"] == "First look.\n\nThen check."


@pytest.mark.parametrize(
    "content",
    [
        {"provider": "openai-compatible", "message": {"reasoning_content": ""}},
        {"provider": "openai-compatible", "message": {"reasoning_details": [{"data": "x"}]}},
        {"provider": "anthropic", "message": {"content": "plain text"}},
        {"provider": "anthropic", "message": None},
        {"provider": "openai-responses", "message": [{"type": "reasoning", "summary": []}]},
        {"provider": "openai-responses", "message": {"content": "plain text"}},
    ],
)
def test_a_reply_without_reasoning_has_none(content: dict[str, Any]):
    lines = [
        fixture_lines()[0],
        reply(1, [{"type": "text", "text": "Done."}], provider_content=content),
    ]
    assert "reasoning_content" not in trace_of(lines)["steps"][1]


def test_a_stopped_call_with_a_cost_but_no_usage_keeps_the_cost():
    lines = [fixture_lines()[0], reply(1, [{"type": "text", "text": "Hi."}], cost_usd=0.5)]
    assert trace_of(lines)["steps"][1]["metrics"] == {"cost_usd": 0.5}


def test_a_result_for_a_call_no_reply_made_is_refused():
    finished = {
        "seq": 3,
        "ts": "2027-01-10T10:00:00.000Z",
        "type": "tool_call_finished",
        "call_id": "call_404",
        "status": "completed",
        "output": "",
        "bytes_left_out": 0,
    }
    with pytest.raises(RecordNotTraceable, match="unknown call call_404"):
        trace_of([fixture_lines()[0], finished])


@pytest.mark.parametrize("lines", [[], [{"type": "prompt_started"}]])
def test_a_record_that_does_not_start_with_the_session_is_refused(lines: list[dict[str, Any]]):
    with pytest.raises(RecordNotTraceable, match="first line is not session_started"):
        trace_from_record(lines)


def test_reading_drops_a_torn_last_line(tmp_path: Path):
    record = tmp_path / "record.jsonl"
    record.write_text(RECORD.read_text() + '{"seq":22,"type":"prompt_')
    assert read_record(record) == fixture_lines()


def test_reading_refuses_a_broken_line_before_the_last(tmp_path: Path):
    record = tmp_path / "record.jsonl"
    lines = RECORD.read_text().splitlines()
    record.write_text("\n".join([lines[0], "{not json", *lines[1:]]) + "\n")
    with pytest.raises(RecordNotTraceable, match="line 2 is not JSON"):
        read_record(record)


def test_cache_writes_count_in_the_prompt_tokens_of_a_step_and_of_the_totals():
    usage = {
        "input_tokens": 100,
        "cache_read_tokens": 20,
        "cache_write_tokens": 7,
        "output_tokens": 9,
    }
    ended = {
        "seq": 60,
        "ts": "2027-01-10T10:00:01.000Z",
        "type": "prompt_ended",
        "prompt": 1,
        "reason": "completed",
        "prompt_totals": {"turns": 1, "usage": usage, "cost_usd": 0.1},
        "session_totals": {"turns": 1, "usage": usage, "cost_usd": 0.1},
    }
    lines = [fixture_lines()[0], reply(1, [{"type": "text", "text": "Hi."}], usage=usage), ended]
    document = trace_of(lines)
    assert document["steps"][1]["metrics"]["prompt_tokens"] == 127
    assert document["steps"][1]["extra"]["cache_write_tokens"] == 7
    assert document["final_metrics"]["total_prompt_tokens"] == 127


def ended(reason: str, **fields: Any) -> dict[str, Any]:
    """A made-up prompt_ended line with no tokens."""
    usage = {"input_tokens": 0, "cache_read_tokens": 0, "cache_write_tokens": 0, "output_tokens": 0}
    totals = {"turns": 0, "usage": usage, "cost_usd": 0}
    return {
        "seq": 70,
        "ts": "2027-01-10T10:00:02.000Z",
        "type": "prompt_ended",
        "prompt": 1,
        "reason": reason,
        "prompt_totals": totals,
        "session_totals": totals,
        **fields,
    }


def test_a_model_error_ending_keeps_its_failure():
    failure = {"kind": "server_error"}
    document = trace_of([fixture_lines()[0], ended("model_error", failure=failure)])
    assert document["extra"]["prompt_endings"] == [
        {"prompt": 1, "reason": "model_error", "failure": failure}
    ]


@pytest.mark.parametrize(
    ("message", "reasoning"),
    [
        ({"reasoning": "Check the tests."}, "Check the tests."),
        (
            {
                "reasoning_details": [
                    {"type": "reasoning.summary", "summary": "Plan."},
                    {"type": "reasoning.encrypted", "data": "made-up"},
                    {"type": "reasoning.text", "text": "Look first."},
                ]
            },
            "Plan.\n\nLook first.",
        ),
        ({"reasoning_content": "One.", "reasoning": "Two."}, "One.\n\nTwo."),
        (
            {
                "content": [
                    {
                        "type": "thinking",
                        "thinking": [
                            {"type": "text", "text": "Look first."},
                            {"type": "reference", "reference_ids": [1]},
                            {"type": "text", "text": "Then check."},
                        ],
                    },
                    {"type": "text", "text": "Done."},
                ]
            },
            "Look first.\n\nThen check.",
        ),
        (
            {
                "content": [
                    "Not a part.",
                    {"type": "thinking", "signature": "c2ln"},
                    {"type": "thinking", "thinking": ["Not a part.", {"type": "text", "text": ""}]},
                    {"type": "thinking", "thinking": "Look first."},
                ]
            },
            "Look first.",
        ),
    ],
)
def test_openai_compatible_reasoning_is_read_under_each_name(
    message: dict[str, Any], reasoning: str
):
    content = {"provider": "openai-compatible", "message": message}
    lines = [
        fixture_lines()[0],
        reply(1, [{"type": "text", "text": "Done."}], provider_content=content),
    ]
    assert trace_of(lines)["steps"][1]["reasoning_content"] == reasoning


def test_responses_reasoning_is_read_from_its_reasoning_items():
    # Read from JSON, as a record is, so the type names are not the test's own string objects.
    items = json.loads("""[
        {"type": "reasoning", "content": [{"type": "reasoning_text", "text": "Look first."}]},
        {"type": "message", "content": [{"type": "output_text", "text": "Not reasoning."}]},
        {"type": "web_search_call", "summary": [{"type": "summary_text", "text": "Not it."}]},
        {
            "type": "reasoning",
            "summary": [{"type": "summary_text", "text": "Checked the tests."}, {"text": 7}],
            "encrypted_content": "bWFkZS11cA=="
        }
    ]""")
    content = {"provider": "openai-responses", "message": items}
    lines = [
        fixture_lines()[0],
        reply(1, [{"type": "text", "text": "Done."}], provider_content=content),
    ]
    assert trace_of(lines)["steps"][1]["reasoning_content"] == "Look first.\n\nChecked the tests."


def test_responses_reasoning_characters_count_each_item_once_and_add_up_the_items():
    summed_up = {
        "type": "reasoning",
        "content": [{"type": "reasoning_text", "text": "Look at it."}],
        "summary": [{"type": "summary_text", "text": "Looked."}],
    }
    summary_only = {
        "type": "reasoning",
        "summary": [{"type": "summary_text", "text": "Then ran it."}],
    }
    content = {"provider": "openai-responses", "message": [summed_up, summary_only]}
    assert reasoning_characters(content) == len("Look at it.\n\nThen ran it.")


def test_a_reply_keeps_its_backend_and_request_hash():
    turn = {"seq": 2, "ts": "2027-01-10T10:00:00.000Z", "type": "turn_started", "turn": 1}
    turn["request_sha256"] = "c" * 64
    lines = [fixture_lines()[0], turn, reply(1, [], backend="example-backend-7")]
    extra = trace_of(lines)["steps"][1]["extra"]
    assert (extra["backend"], extra["request_sha256"]) == ("example-backend-7", "c" * 64)


def test_a_result_keeps_the_name_of_its_saved_output_file():
    block = {"type": "tool_call", "id": "call_1", "name": "shell", "input": {"command": "make"}}
    finished = {
        "seq": 60,
        "ts": "2027-01-10T10:00:01.000Z",
        "type": "tool_call_finished",
        "call_id": "call_1",
        "status": "completed",
        "output": "made",
        "exit_code": 0,
        "duration_ms": 5,
        "output_file": "outputs/call_1.txt",
        "bytes_left_out": 2048,
    }
    lines = [fixture_lines()[0], reply(1, [block]), finished]
    (result,) = trace_of(lines)["steps"][1]["observation"]["results"]
    assert result["extra"]["output_file"] == "outputs/call_1.txt"
    assert result["extra"]["bytes_left_out"] == 2048


def test_the_project_instructions_note_reaches_the_trace():
    lines = fixture_lines()
    lines[0]["project_instructions"] = {"not_used": "no AGENTS.md in the workspace"}
    assert trace_of(lines)["extra"]["project_instructions"] == {
        "not_used": "no AGENTS.md in the workspace"
    }


def test_reading_drops_a_last_line_cut_inside_a_character(tmp_path: Path):
    record = tmp_path / "record.jsonl"
    record.write_bytes(RECORD.read_bytes() + '{"output":"caf\u00e9'.encode()[:-1])
    assert read_record(record) == fixture_lines()


def test_reading_refuses_a_line_that_is_not_an_object(tmp_path: Path):
    record = tmp_path / "record.jsonl"
    record.write_text(RECORD.read_text().splitlines()[0] + "\n[1, 2]\n{}\n")
    with pytest.raises(RecordNotTraceable, match="line 2 is not a JSON object"):
        read_record(record)


@pytest.mark.parametrize("version", [1, 4, "3", None])
def test_reading_refuses_a_format_it_does_not_know(tmp_path: Path, version: object):
    lines = fixture_lines()
    lines[0]["schema_version"] = version
    record = tmp_path / "record.jsonl"
    record.write_text("".join(json.dumps(line) + "\n" for line in lines))
    with pytest.raises(
        RecordNotTraceable, match=f"its format is version {version}, and this package reads 2 and 3"
    ):
        read_record(record)


def test_a_record_an_older_halter_wrote_still_gives_a_trace():
    lines = read_record(RECORD.with_name("version_2_record.jsonl"))
    assert lines[0]["schema_version"] == 2
    assert active_path(lines) == lines
    Trajectory.model_validate(trace_from_record(lines))


REWOUND = RECORD.with_name("rewound_record.jsonl")
# The paths the Rust core's own test expects of the same record.
ACTIVE_PATHS = json.loads(RECORD.with_name("active_paths.json").read_text())


@pytest.mark.parametrize("name", ACTIVE_PATHS)
def test_the_active_path_is_the_one_the_core_finds(name: str):
    expected = ACTIVE_PATHS[name]
    path = active_path(read_record(REWOUND)[: expected["lines"]])
    assert [line["seq"] for line in path] == expected["path"]


@pytest.mark.parametrize("parent", [None, 5, 6, -1, "4"])
def test_a_line_with_no_parent_before_it_has_no_path(parent: object):
    lines = fixture_lines()[:6]
    lines[5]["parent"] = parent
    with pytest.raises(RecordNotTraceable, match=f"line 5: its parent is {parent}"):
        active_path(lines)


def test_a_record_with_a_line_missing_has_no_path():
    lines = fixture_lines()
    del lines[3]
    with pytest.raises(RecordNotTraceable, match="line 3: its seq is 4"):
        active_path(lines)


def test_a_record_with_a_line_twice_has_no_path():
    lines = fixture_lines()
    lines.insert(3, lines[3])
    with pytest.raises(RecordNotTraceable, match="line 4: its seq is 3"):
        active_path(lines)


def tokens_and_cost(lines: list[dict[str, Any]]) -> tuple[int, int, int, float]:
    """The input read, the part of it from the cache, the output and the cost of these lines."""
    usages = [line["usage"] for line in lines if line.get("usage")]
    return (
        sum(
            usage["input_tokens"] + usage["cache_read_tokens"] + usage["cache_write_tokens"]
            for usage in usages
        ),
        sum(usage["cache_read_tokens"] for usage in usages),
        sum(usage["output_tokens"] for usage in usages),
        sum(line.get("cost_usd") or 0 for line in lines),
    )


def test_a_rewound_session_gives_the_conversation_it_ended_on():
    # Rewound to before prompt 2, then prompt 3 ran.
    lines = read_record(REWOUND)[:24]
    document = trace_from_record(lines)
    Trajectory.model_validate(document)
    assert [(step["source"], step["message"]) for step in document["steps"][1:]] == [
        ("user", "make the failing test in tests/test_dates.py pass"),
        ("agent", document["steps"][2]["message"]),
        ("agent", "days_between now returns whole days."),
        ("user", lines[19]["message"]),
        ("user", "add a test for the first of March"),
        ("agent", "I added the test."),
    ]
    rewind = document["steps"][4]["extra"]["rewind"]
    assert (rewind["target"], rewind["receipt"]) == (8, lines[19]["receipt"])
    assert [ending["prompt"] for ending in document["extra"]["prompt_endings"]] == [1, 3]


def test_a_message_about_a_rewind_takes_the_next_step_id_after_any_number_of_steps():
    lines = read_record(REWOUND)[:20]
    lines[19] |= {"target": 0, "parent": 0}
    document = trace_from_record(lines)
    assert document["steps"][-1]["message"] == lines[19]["message"]
    assert [step["step_id"] for step in document["steps"]] == [1, 2]


def test_the_branch_a_rewind_left_travels_whole_and_its_tokens_make_up_the_totals():
    lines = read_record(REWOUND)[:24]
    document = trace_from_record(lines)
    left = document["extra"]["left_by_rewinds"]
    assert left == lines[9:19]
    metrics = [step["metrics"] for step in document["steps"] if step.get("metrics")]
    read, cached, written, cost = tokens_and_cost(left)
    final = document["final_metrics"]
    assert final["total_prompt_tokens"] == read + sum(step["prompt_tokens"] for step in metrics)
    assert final["total_cached_tokens"] == cached + sum(step["cached_tokens"] for step in metrics)
    assert final["total_completion_tokens"] == written + sum(
        step["completion_tokens"] for step in metrics
    )
    assert final["total_cost_usd"] == pytest.approx(
        cost + sum(step["cost_usd"] for step in metrics)
    )


def test_the_totals_count_a_branch_no_prompt_has_followed_yet():
    lines = read_record(REWOUND)[:20]
    document = trace_from_record(lines)
    assert document["steps"][-1]["message"] == lines[19]["message"]
    assert document["final_metrics"]["total_cost_usd"] == lines[17]["session_totals"]["cost_usd"]


def test_a_rewind_the_model_is_not_told_about_is_a_note_on_the_next_step():
    lines = read_record(REWOUND)
    document = trace_from_record(lines)
    (step,) = [step for step in document["steps"] if step["message"] == "run the tests once more"]
    (note,) = step["extra"]["before_this_step"]
    assert (note["type"], note["target"]) == ("rewound", 17)
    # The undone rewind and prompt 3, which ran after it, are on the branch that was left.
    assert document["extra"]["left_by_rewinds"] == lines[18:25]


def test_a_session_with_no_rewind_has_no_left_branch():
    assert "left_by_rewinds" not in trace()["extra"]


GATED = RECORD.with_name("boundary_record.jsonl")


def gated_trace() -> dict[str, Any]:
    return trace_from_record(read_record(GATED))


def call_of(document: dict[str, Any], call_id: str) -> dict[str, Any]:
    return next(
        call
        for step in document["steps"]
        for call in step.get("tool_calls") or []
        if call["tool_call_id"] == call_id
    )


def test_a_gated_record_makes_a_trace_that_harbors_model_accepts():
    Trajectory.model_validate(gated_trace())


def test_the_trace_carries_the_sessions_boundary():
    first = read_record(GATED)[0]
    assert gated_trace()["extra"]["boundary"] == first["boundary"]
    assert "boundary" not in trace()["extra"]


def test_each_question_review_and_decision_goes_on_its_call_in_order():
    document = gated_trace()
    asked_about_hosts = call_of(document, "call_2")["extra"]["approval"]
    assert [line["type"] for line in asked_about_hosts] == [
        "approval_requested",
        "approval_decided",
    ]
    assert asked_about_hosts[0]["question"] == {"kind": "hosts", "hosts": ["metrics.example.org"]}
    assert asked_about_hosts[1]["decided_by"] == "person"
    reviewed = call_of(document, "call_3")["extra"]["approval"]
    assert [line["type"] for line in reviewed] == [
        "approval_requested",
        "approval_reviewed",
        "approval_decided",
    ]
    assert reviewed[1]["answer"] == "deny"
    assert reviewed[2]["decision"] == "refused"
    assert all("call_id" not in line and "seq" not in line for line in reviewed)
    # A call refused by a rule raised no question.
    assert not call_of(document, "call_1").get("extra")


def test_refused_calls_show_their_status_on_the_result():
    results = [
        result
        for step in gated_trace()["steps"]
        for result in (step.get("observation") or {}).get("results", [])
    ]
    statuses = {result["source_call_id"]: result["extra"]["status"] for result in results}
    assert statuses == {"call_1": "refused", "call_2": "completed", "call_3": "refused"}


def test_an_approval_line_for_an_unknown_call_is_refused():
    lines = read_record(GATED)
    asked = next(line for line in lines if line["type"] == "approval_requested")
    asked["call_id"] = "call_99"
    with pytest.raises(RecordNotTraceable, match="unknown call call_99"):
        trace_of(lines)


def test_an_approval_line_goes_on_the_call_it_names_among_several():
    lines = read_record(GATED)
    reply_line = next(
        line
        for line in lines
        if line["type"] == "assistant_message"
        and any(block.get("id") == "call_3" for block in line["blocks"])
    )
    # A call whose id sorts after the questioned one comes first in the reply.
    reply_line["blocks"].insert(
        0, {"type": "tool_call", "id": "call_9", "name": "shell", "input": {"command": "true"}}
    )

    document = trace_of(lines)

    assert not call_of(document, "call_9").get("extra")
    assert len(call_of(document, "call_3")["extra"]["approval"]) == 3


EXTENDED = RECORD.with_name("extension_record.jsonl")


def results_by_call(document: dict[str, Any]) -> dict[str, dict[str, Any]]:
    return {
        result["source_call_id"]: result["extra"]
        for step in document["steps"]
        for result in (step.get("observation") or {}).get("results", [])
    }


def test_a_record_with_extensions_makes_a_trace_that_harbors_model_accepts():
    lines = read_record(EXTENDED)
    document = trace_from_record(lines)
    Trajectory.model_validate(document)
    assert document["extra"]["extensions"] == lines[0]["extensions"]
    assert "extensions" not in trace()["extra"]


def test_a_tool_that_the_session_was_given_later_is_one_of_the_agents():
    document = trace_from_record(read_record(EXTENDED))
    tools = [tool["function"]["name"] for tool in document["agent"]["tool_definitions"]]
    assert tools[:2] == ["shell", "edit"]
    assert tools[-1] == "tracker__find"
    assert tools.count("tracker__find") == 1


def test_a_change_of_the_model_goes_into_the_trace_where_it_happened():
    lines = read_record(EXTENDED)
    document = trace_from_record(lines)
    change = document["extra"]["after_last_step"][-1]
    assert change["type"] == "session_changed"
    assert change["profile"] == lines[-1]["profile"]
    assert change["profile"]["settings"]["model"]["id"] == "example-model-2"
    # The agent keeps the model the session began with, and each reply names its own.
    assert document["agent"]["model_name"] == "example-model-1"


def test_a_call_to_a_server_names_it_and_results_say_they_are_outside_text():
    document = trace_from_record(read_record(EXTENDED))
    assert call_of(document, "call_1")["extra"] == {
        "server": {"name": "github", "tool": "get_issue"}
    }
    assert not call_of(document, "call_2").get("extra")
    results = results_by_call(document)
    assert [results[call].get("outside_text") for call in ("call_1", "call_2", "call_3")] == [
        True,
        True,
        None,
    ]
    assert results["call_2"]["addresses"] == [
        "https://docs.example.org/http/413",
        "https://blog.example.net/uploads?page=2",
    ]


def test_a_result_names_the_pictures_the_model_was_shown():
    lines = read_record(RECORD.with_name("picture_record.jsonl"))
    document = trace_from_record(lines)
    Trajectory.model_validate(document)
    [shown] = results_by_call(document)["call_1"]["pictures"]
    assert (shown["file"], shown["sha256"]) == ("outputs/4-1.jpg", "b" * 64)
    assert "pictures" not in results_by_call(trace())["call_1"]


def test_a_message_names_the_files_that_came_with_it():
    document = trace_from_record(read_record(RECORD.with_name("picture_record.jsonl")))
    Trajectory.model_validate(document)
    [asked] = [step for step in document["steps"] if step["source"] == "user"]
    picture, pdf = asked["extra"]["attached"]
    assert (picture["path"], picture["picture"]["sha256"]) == ("shots/wanted.png", "e" * 64)
    assert (pdf["path"], pdf["text_file"]) == (
        "spec/prices.pdf",
        "outputs/attached-1111111111111111.txt",
    )
    assert "attached" not in trace()["steps"][0]["extra"]


def test_a_hook_goes_on_the_call_it_ran_for():
    document = trace_from_record(read_record(EXTENDED))
    [before] = call_of(document, "call_4")["extra"]["hooks"]
    assert (before["when"], before["ending"]) == ("before_call", {"kind": "exited", "code": 2})
    assert "call_id" not in before
    [after] = call_of(document, "call_3")["extra"]["hooks"]
    assert after["command"] == ["/home/dev/hooks/format.sh", "--quiet"]


def test_a_hooks_line_for_an_unknown_call_is_refused():
    lines = read_record(EXTENDED)
    hook = next(line for line in lines if line["type"] == "hook_finished")
    hook["call_id"] = "call_99"
    with pytest.raises(RecordNotTraceable, match="hook_finished line for unknown call call_99"):
        trace_of(lines)
