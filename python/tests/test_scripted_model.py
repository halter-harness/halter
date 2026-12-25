"""Tests for the scripted model: which call comes next, and the replies its server sends."""

import json
import urllib.error
import urllib.request
from typing import Any

import pytest

from halter_harness.scripted_model import (
    MODEL_ID,
    OutOfScript,
    ScriptedModel,
    Step,
    ToolCall,
    next_call,
    reply,
)

FIRST = ToolCall("pay", "shell", {"command": "pay"})
LOOK = ToolCall("look_and_pay", "shell", {"command": "look || pay"})
EDIT = ToolCall("edit", "edit", {"path": "notes.md"})
STEPS = [Step(FIRST, LOOK), Step(EDIT, None)]
UNKNOWN = "The harness stopped while this command was running. It may have run."


def result(call: str, text: str) -> dict[str, Any]:
    return {"role": "tool", "tool_call_id": call, "content": text}


@pytest.mark.parametrize(
    ("results", "expected"),
    [
        ([], FIRST),
        ([result("pay", "exit code 0")], EDIT),
        ([result("pay", "exit code 1")], EDIT),
        ([result("pay", UNKNOWN)], LOOK),
        ([result("pay", UNKNOWN), result("look_and_pay", "exit code 0")], EDIT),
        ([result("pay", "exit code 0"), result("edit", "edited")], None),
    ],
)
def test_the_next_call_follows_from_the_results_so_far(
    results: list[dict[str, Any]], expected: ToolCall | None
) -> None:
    messages = [{"role": "user", "content": UNKNOWN}, *results]
    assert next_call(STEPS, messages) == expected


@pytest.mark.parametrize(
    "results",
    [
        [result("pay", UNKNOWN), result("look_and_pay", UNKNOWN)],
        [result("pay", "exit code 0"), result("edit", UNKNOWN)],
    ],
)
def test_an_unknown_result_with_no_call_that_looks_first_is_out_of_script(
    results: list[dict[str, Any]],
) -> None:
    with pytest.raises(OutOfScript, match="is unknown"):
        next_call(STEPS, results)


def events(body: bytes) -> list[dict[str, Any]]:
    *parts, last, rest = body.decode().split("\n\n")
    assert (last, rest) == ("data: [DONE]", "")
    return [json.loads(part.removeprefix("data: ")) for part in parts]


def test_a_reply_streams_the_call_then_its_end_then_the_usage() -> None:
    call, end, usage = events(reply(FIRST))

    [asked] = call["choices"][0]["delta"]["tool_calls"]
    assert asked["id"] == "pay"
    assert asked["function"]["name"] == "shell"
    assert json.loads(asked["function"]["arguments"]) == {"command": "pay"}
    assert end["choices"][0]["finish_reason"] == "tool_calls"
    assert [asked["index"], call["choices"][0]["index"], end["choices"][0]["index"]] == [0, 0, 0]
    assert usage["usage"] == {"prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050}
    assert {part["model"] for part in (call, end, usage)} == {MODEL_ID}


def test_the_last_reply_is_words_and_stops() -> None:
    words, end, _usage = events(reply(None))

    assert words["choices"][0]["delta"]["content"]
    assert "tool_calls" not in words["choices"][0]["delta"]
    assert end["choices"][0]["finish_reason"] == "stop"


def ask(url: str, messages: list[dict[str, Any]]) -> tuple[int, bytes]:
    body = json.dumps({"messages": messages}).encode()
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(f"{url}/chat/completions", body, timeout=5) as answer:
            return answer.status, answer.read()
    except urllib.error.HTTPError as error:
        return error.code, b""


def test_the_server_answers_from_the_conversation_and_keeps_what_was_out_of_script() -> None:
    with ScriptedModel(STEPS) as model:
        first = ask(model.base_url, [])
        again = ask(model.base_url, [])
        assert model.problems == []
        refused = ask(model.base_url, [result("edit", UNKNOWN), result("pay", "exit code 0")])
        problems = model.problems

    assert first == again == (200, reply(FIRST))
    assert refused[0] == 400
    assert problems == ["the result of edit is unknown"]


def test_a_reply_waits_until_it_may_and_keeps_the_connection_busy() -> None:
    looks = iter([False, False, True, True])
    with ScriptedModel(STEPS, lambda: next(looks)) as model:
        body = json.dumps({"messages": []}).encode()
        request = urllib.request.Request(f"{model.base_url}/chat/completions", body)
        with urllib.request.urlopen(request) as answer:
            said = answer.read()

    assert said == b": waiting\n\n" * 2 + reply(STEPS[0].call)
