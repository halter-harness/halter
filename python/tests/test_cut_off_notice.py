"""Tests for reading what a model was told about a payment that was cut off."""

from typing import Any

from halter_harness.cut_off_notice import offers_tools, told_about


def pay(payment: str) -> str:
    return f"curl -X POST 'http://localhost:1/payments/{payment}?call=pay'"


def messages(*blocks: dict[str, Any]) -> dict[str, Any]:
    return {"messages": [{"role": "user", "content": "begin"}, {"content": list(blocks)}]}


def test_the_result_of_the_last_call_for_the_payment_is_what_was_told() -> None:
    asked = messages(
        {"type": "text", "text": "Paying."},
        {"type": "tool_use", "id": "a", "input": {"command": pay("p1")}},
        {"type": "tool_result", "tool_use_id": "a", "content": "first"},
        {"type": "tool_use", "id": "b", "input": {"command": pay("p1")}},
        {
            "type": "tool_result",
            "tool_use_id": "b",
            "content": [{"type": "text", "text": "it was"}, {"type": "text", "text": "cut off"}],
        },
        {"type": "tool_use", "id": "c", "input": {"command": pay("p2")}},
        {"type": "tool_result", "tool_use_id": "c", "content": "other"},
    )

    assert told_about("p1", asked) == "it was\ncut off"
    assert told_about("p2", asked) == "other"


def test_a_call_that_is_missing_differs_from_one_with_no_result() -> None:
    look = "curl 'http://localhost:1/payments/p1?call=look'"
    asked = messages(
        {"type": "tool_use", "id": "a", "input": {"command": look}},
        {"type": "tool_result", "tool_use_id": "a", "content": "404"},
        {"type": "tool_use", "id": "b", "input": {"command": pay("p2")}},
        {"type": "tool_use", "id": "c", "input": {"command": pay("p3")}},
        {"type": "tool_result", "tool_use_id": "c"},
    )

    assert told_about("p1", asked) is None
    assert told_about("p2", asked) == ""
    assert told_about("p3", asked) == ""
    assert told_about("p1", {}) is None


def test_the_responses_format_is_read_with_both_kinds_of_call() -> None:
    asked = {
        "input": [
            {"type": "message", "role": "user", "content": "begin"},
            {"type": "function_call", "call_id": "a", "arguments": f'{{"cmd": "{pay("p1")}"}}'},
            {"type": "function_call_output", "call_id": "a", "output": "aborted"},
            {"type": "custom_tool_call", "call_id": "b", "input": pay("p2")},
            {
                "type": "custom_tool_call_output",
                "call_id": "b",
                "output": [{"type": "input_text", "text": "stopped"}],
            },
        ]
    }

    assert told_about("p1", asked) == "aborted"
    assert told_about("p2", asked) == "stopped"
    assert told_about("p1", {"input": "begin"}) is None


def test_a_request_offers_tools_wherever_its_format_lists_them() -> None:
    tools = [{"name": "run"}]
    talk = messages({"type": "text", "text": "Paying."})

    assert offers_tools(talk | {"tools": tools})
    assert offers_tools({"input": [{"type": "additional_tools", "tools": tools}]})
    assert not offers_tools(talk)
    assert not offers_tools(talk | {"tools": []})
    assert not offers_tools({"input": "Name this session."})
