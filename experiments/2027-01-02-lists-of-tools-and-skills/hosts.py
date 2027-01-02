"""Calls to the three models: two request formats, what each call cost, and a cap that holds."""

import functools
import http.client
import json
import ssl
import threading
import time
import urllib.error
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import certifi
from json_lines import whole_lines

from halter_harness.plain_call import NoRedirect

TIMEOUT_SECONDS = 300
WAITS_SECONDS = (5, 20, 60)
# A token of these lists is longer than this many bytes, so a call is never priced too low.
FEWEST_BYTES_A_TOKEN = 2.5

# What reading a reply raises when it isn't in the host's own format.
UNREADABLE = (ValueError, LookupError, TypeError, AttributeError)

type Json = dict[str, Any]


class NotNow(Exception):
    """No call may be made now, so this one was not."""


class CapReached(NotNow):
    """The next call could bring the cost past the cap, so it was not made."""


class Refused(Exception):
    """The host refused the request itself, and would again. `status` is the HTTP status."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(message)
        self.status = status


class Lost(Exception):
    """No usable reply came, after every wait."""


@dataclass
class Purse:
    """What was spent, in a file that outlives the program, and the cap on it.

    Each call is written down at its highest price before it is made and at its real price after
    its reply. So a call whose reply never came counts in full, also when the program is killed.
    """

    path: Path
    cap_usd: float
    _calls: dict[str, float] = field(default_factory=dict)
    _lock: threading.Lock = field(default_factory=threading.Lock)

    def __post_init__(self) -> None:
        for line in whole_lines(self.path):
            self._calls[line["call"]] = line["usd"]

    @property
    def spent_usd(self) -> float:
        """The cost so far, with the calls under way at their highest price."""
        with self._lock:
            return sum(self._calls.values())

    def set_aside(self, most_usd: float) -> str:
        """Names a call that may cost `most_usd`. Raises CapReached when that is too much."""
        with self._lock:
            if sum(self._calls.values()) + most_usd > self.cap_usd:
                raise CapReached
            call = str(len(self._calls) + 1)
            self._write(call, most_usd)
            return call

    def settle(self, call: str, usd: float) -> None:
        """Writes down what the call really cost."""
        with self._lock:
            self._write(call, usd)

    def _write(self, call: str, usd: float) -> None:
        self._calls[call] = usd
        with self.path.open("a") as out:
            out.write(json.dumps({"call": call, "usd": round(usd, 8)}) + "\n")


@dataclass(frozen=True)
class Call:
    """A tool that the model called. `input` is None when it is not a JSON object."""

    id: str
    name: str
    input: Json | None


@dataclass(frozen=True)
class Reply:
    """One reply: its text, its calls, whether it was cut off, and its tokens and cost."""

    text: str
    calls: list[Call]
    cut_off: bool
    tokens: dict[str, int]
    cost_usd: float


class Chat:
    """A conversation in the chat completions format."""

    def __init__(self, model: Json, system: str, tools: list[Json], text: str) -> None:
        self.model = model
        self.messages: list[Json] = [
            {"role": "system", "content": system},
            {"role": "user", "content": text},
        ]
        self.tools = [
            {
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": tool["input_schema"],
                },
            }
            for tool in tools
        ]

    def headers(self, key: str) -> dict[str, str]:
        """The headers that carry the key."""
        return {"authorization": f"Bearer {key}"}

    def body(self) -> Json:
        """The next request."""
        return {
            "model": self.model["id"],
            "messages": self.messages,
            "tools": self.tools,
            "max_tokens": self.model["most_output_tokens"],
        }

    def take(self, answer: Json) -> Reply:
        """Adds the model's reply to the conversation."""
        choice, usage = answer["choices"][0], answer["usage"]
        message = choice["message"]
        calls = message.get("tool_calls") or []
        kept = {"role": "assistant", "content": message.get("content") or ""}
        read = [
            _call(it["id"], it["function"]["name"], it["function"]["arguments"]) for it in calls
        ]
        if calls:
            # A host may refuse a history with arguments that aren't a JSON object.
            kept["tool_calls"] = [
                {
                    "id": call.id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": json.dumps(call.input or {})},
                }
                for call in read
            ]
        # DeepSeek refuses a history whose thinking is gone.
        if message.get("reasoning_content"):
            kept["reasoning_content"] = message["reasoning_content"]
        details = usage.get("prompt_tokens_details") or {}
        cached = usage.get("prompt_cache_hit_tokens") or details.get("cached_tokens") or 0
        tokens = {
            "new": usage["prompt_tokens"] - cached,
            "written": 0,
            "cached": cached,
            "output": usage["completion_tokens"],
        }
        reply = Reply(
            kept["content"],
            read,
            choice.get("finish_reason") == "length",
            tokens,
            cost_usd(self.model, tokens),
        )
        # Last, so that a reply that can't be read leaves the conversation as it was.
        self.messages.append(kept)
        return reply

    def answer(self, results: dict[str, str]) -> None:
        """Adds what each call gave."""
        self.messages += [
            {"role": "tool", "tool_call_id": call, "content": text}
            for call, text in results.items()
        ]


class Messages:
    """A conversation in the format of Anthropic's Messages API."""

    def __init__(self, model: Json, system: str, tools: list[Json], text: str) -> None:
        self.model = model
        # The mark here lets every session with the same list read it from the cache.
        mark = {"type": "ephemeral"}
        self.system = [{"type": "text", "text": system, "cache_control": mark}]
        self.messages: list[Json] = [{"role": "user", "content": text}]
        self.tools = tools

    def headers(self, key: str) -> dict[str, str]:
        """The headers that carry the key and name the API's version."""
        return {"x-api-key": key, "anthropic-version": "2023-06-01"}

    def body(self) -> Json:
        """The next request."""
        return {
            "model": self.model["id"],
            "system": self.system,
            "messages": self.messages,
            "tools": self.tools,
            "max_tokens": self.model["most_output_tokens"],
            "thinking": {"type": "adaptive"},
            "output_config": {"effort": self.model["effort"]},
            "cache_control": {"type": "ephemeral"},
        }

    def take(self, answer: Json) -> Reply:
        """Adds the model's reply to the conversation."""
        content, usage = answer["content"], answer["usage"]
        tokens = {
            "new": usage["input_tokens"],
            "written": usage.get("cache_creation_input_tokens") or 0,
            "cached": usage.get("cache_read_input_tokens") or 0,
            "output": usage["output_tokens"],
        }
        reply = Reply(
            "".join(part["text"] for part in content if part["type"] == "text"),
            [
                _call(part["id"], part["name"], part["input"])
                for part in content
                if part["type"] == "tool_use"
            ],
            answer.get("stop_reason") == "max_tokens",
            tokens,
            cost_usd(self.model, tokens),
        )
        self.messages.append({"role": "assistant", "content": content})
        return reply

    def answer(self, results: dict[str, str]) -> None:
        """Adds what each call gave."""
        parts = [
            {"type": "tool_result", "tool_use_id": call, "content": text}
            for call, text in results.items()
        ]
        self.messages.append({"role": "user", "content": parts})


def conversation(model: Json, system: str, tools: list[Json], text: str) -> Chat | Messages:
    """A new conversation in the format that the model's host takes."""
    kind = {"chat": Chat, "messages": Messages}[model["format"]]
    return kind(model, system, tools, text)


def _call(identity: str, name: str, given: Any) -> Call:
    if isinstance(given, str):
        try:
            given = json.loads(given)
        except ValueError:
            given = None
    return Call(identity, name, given if isinstance(given, dict) else None)


def cost_usd(model: Json, tokens: dict[str, int]) -> float:
    """What a reply cost at the model's prices."""
    return (
        tokens["new"] * model["input_usd"]
        + tokens["written"] * model["cache_write_usd"]
        + tokens["cached"] * model["cached_usd"]
        + tokens["output"] * model["output_usd"]
    ) / 1e6


def ask(
    talk: Chat | Messages,
    key: str,
    purse: Purse,
    wait: Callable[[float], None] = time.sleep,
) -> Reply:
    """The model's next reply, added to the conversation.

    A busy host is asked again after each of WAITS_SECONDS. Raises Refused, Lost or CapReached. No
    message of theirs holds the key.
    """
    body = json.dumps(talk.body()).encode()
    model = talk.model
    most = (
        len(body) / FEWEST_BYTES_A_TOKEN * model["cache_write_usd"]
        + model["most_output_tokens"] * model["output_usd"]
    ) / 1e6
    opener = urllib.request.build_opener(
        NoRedirect, urllib.request.HTTPSHandler(context=trusting_certifi())
    )
    problem = ""
    for pause in (*WAITS_SECONDS, None):
        call = purse.set_aside(most)
        request = urllib.request.Request(
            model["url"], body, {"content-type": "application/json", **talk.headers(key)}
        )
        try:
            with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
                reply = talk.take(json.load(response))
        except urllib.error.HTTPError as error:
            # A host takes no money for a call that it answers with an error.
            purse.settle(call, 0.0)
            problem = f"status {error.code}: {_start_of(error, key)}"
            if error.code not in {408, 409, 429} and error.code < 500:
                raise Refused(error.code, problem) from None
        except (OSError, http.client.HTTPException, *UNREADABLE) as error:
            # The host may have charged for it, so it stays written down at its highest price.
            problem = type(error).__name__
        else:
            purse.settle(call, reply.cost_usd)
            return reply
        if pause is not None:
            wait(pause)
    raise Lost(problem)


@functools.cache
def trusting_certifi() -> ssl.SSLContext:
    """Trusts certifi's certificates too, since a Python of uv on a Mac may have none of its own."""
    trusted = ssl.create_default_context()
    trusted.load_verify_locations(certifi.where())
    return trusted


def _start_of(error: urllib.error.HTTPError, key: str) -> str:
    """The start of what the host said, with the key taken out before the rest is cut off."""
    try:
        return error.read(20_000).decode(errors="replace").replace(key, "[key]")[:300]
    except (OSError, http.client.HTTPException):
        return ""
