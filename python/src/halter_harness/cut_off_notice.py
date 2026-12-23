"""What a model is told about a payment's command that was cut off, read from the request the
harness sends it once the session is resumed."""

import json
from collections.abc import Iterable
from typing import Any


def told_about(payment: str, asked: dict[str, Any]) -> str | None:
    """The result `asked` gives for the last call that posts `payment`. It is empty when the call
    stands there with no result, and None when the call is not there at all.

    `asked` is the body of a request in the Messages or the Responses format.
    """
    calls: list[str] = []
    results: dict[str, str] = {}
    for block in blocks(asked):
        match block.get("type"):
            case "tool_use":
                if _posts(payment, json.dumps(block["input"])):
                    calls.append(block["id"])
            case "function_call" | "custom_tool_call":
                if _posts(payment, block.get("arguments") or block.get("input", "")):
                    calls.append(block["call_id"])
            case "tool_result":
                results[block["tool_use_id"]] = _text(block.get("content", ""))
            case "function_call_output" | "custom_tool_call_output":
                results[block["call_id"]] = _text(block["output"])
    return results.get(calls[-1], "") if calls else None


def offers_tools(asked: dict[str, Any]) -> bool:
    """Whether the model may call a tool in its answer to `asked`, as it may in the session itself.

    A harness also asks for things such as a title, with the task quoted and no tools.
    """
    # Codex CLI lists its tools in a part of the conversation.
    return any(part.get("tools") for part in [asked, *blocks(asked)])


def blocks(asked: dict[str, Any]) -> Iterable[dict[str, Any]]:
    """The parts of the conversation in the body of a request, in order."""
    for message in asked.get("messages", []):
        if isinstance(message["content"], list):
            yield from message["content"]
    if isinstance(asked.get("input"), list):
        yield from asked["input"]


def _posts(payment: str, call: str) -> bool:
    return f"/payments/{payment}?" in call and "POST" in call


def _text(content: Any) -> str:
    """A result's text, which is a string or a list of parts."""
    if isinstance(content, str):
        return content
    return "\n".join(str(part.get("text", "")) for part in content)
