"""A model server on the local machine that plays a fixed script, so a table can drive the real
Halter binary with no model and at no cost.

It speaks the OpenAI-compatible format and picks each reply from the conversation it is sent, not
from how often it was asked, so a session that was cut off and resumed goes on where it was.
"""

import json
import threading
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from types import TracebackType
from typing import Any, Self

# How a tool result starts when Halter stopped while the call ran.
UNKNOWN_RESULT = "the harness stopped while this command was running"
# What the server says each reply used.
USAGE = {"prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050}
MODEL_ID = "example-model-1"
_LAST_WORDS = "All steps are done."
# A comment of the event stream format, which its readers pass over.
_STILL_WAITING = b": waiting\n\n"
_BETWEEN_LOOKS = 0.05


@dataclass(frozen=True)
class ToolCall:
    """One call the script makes: its id, the tool and the tool's input."""

    id: str
    name: str
    input: dict[str, Any]


@dataclass(frozen=True)
class Step:
    """One step of the script: a call, and the call to make when the first one's result is
    unknown, which looks first and does the work only when it is missing. None when Halter
    settles such a call by itself."""

    call: ToolCall
    when_unknown: ToolCall | None


class OutOfScript(Exception):
    """The conversation holds a result the script has no answer to."""


def next_call(steps: Sequence[Step], messages: Sequence[dict[str, Any]]) -> ToolCall | None:
    """The call the script makes next after `messages`, or None when every step is done.

    Raises OutOfScript when a call that looked first is itself unknown, or when a call with no
    second one is.
    """
    results = {
        message["tool_call_id"]: str(message["content"])
        for message in messages
        if message.get("role") == "tool"
    }
    for step in steps:
        call: ToolCall | None = step.call
        while call is not None and call.id in results:
            if not results[call.id].lower().startswith(UNKNOWN_RESULT):
                break
            if call is not step.call or step.when_unknown is None:
                raise OutOfScript(f"the result of {call.id} is unknown")
            call = step.when_unknown
        if call is not None and call.id not in results:
            return call
    return None


def reply(call: ToolCall | None) -> bytes:
    """The streamed reply that makes `call`, or that ends the script when there is none."""
    delta: dict[str, Any] = {"role": "assistant", "content": _LAST_WORDS}
    if call is not None:
        function = {"name": call.name, "arguments": json.dumps(call.input)}
        asked = {"index": 0, "id": call.id, "type": "function", "function": function}
        delta = {"role": "assistant", "content": None, "tool_calls": [asked]}
    finish = "stop" if call is None else "tool_calls"
    parts: list[dict[str, Any]] = [
        {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
        {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
        {"choices": [], "usage": USAGE},
    ]
    shared = {"id": "example-1", "object": "chat.completion.chunk", "model": MODEL_ID}
    events = [f"data: {json.dumps(shared | part)}\n\n" for part in parts]
    return "".join([*events, "data: [DONE]\n\n"]).encode()


class ScriptedModel:
    """The server, running from `with` to its end, playing `steps`.

    A request it has no answer to gets the status 400, which Halter reports as the prompt's end,
    and its reason is kept in `problems`. `steps` may grow between two prompts of a session, whose
    conversation goes on. A reply waits until `may_reply` says yes, however long that takes, and
    keeps the connection busy meanwhile, so that Halter doesn't give up on it.
    """

    def __init__(self, steps: Sequence[Step], may_reply: Callable[[], bool] = lambda: True) -> None:
        self.steps = steps
        self._may_reply = may_reply
        self.problems: list[str] = []
        self._server = ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        # The server looks every hundredth of a second whether it is told to stop.
        self._thread = threading.Thread(
            target=self._server.serve_forever, args=(0.01,), daemon=True
        )
        self.base_url = f"http://127.0.0.1:{self._server.server_address[1]}/v1"

    def __enter__(self) -> Self:
        self._thread.start()
        return self

    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        trace: TracebackType | None,
    ) -> None:
        self._server.shutdown()
        self._thread.join()
        self._server.server_close()

    def _handler(self) -> type[BaseHTTPRequestHandler]:
        model = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length", "0"))
                asked = json.loads(self.rfile.read(length))
                try:
                    body = reply(next_call(model.steps, asked["messages"]))
                except OutOfScript as problem:
                    model.problems.append(str(problem))
                    self.send_error(400)
                    return
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.end_headers()
                try:
                    while not model._may_reply():
                        self.wfile.write(_STILL_WAITING)
                        time.sleep(_BETWEEN_LOOKS)
                    self.wfile.write(body)
                except ConnectionError:
                    # Halter was stopped before it read the reply, which is what a table does.
                    return

            def log_message(self, format: str, *args: object) -> None:
                """Print nothing: the session's record holds the conversation."""

        return Handler
