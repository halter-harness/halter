"""A relay on the local machine between a harness and its model, which keeps what the harness
asked and adds up what the model says it used.

The harness is given a made-up key and the relay sends the real one, so no key ends up in what a
harness prints, keeps or asks. That is no wall: a command it runs as the same user can still look
at this program.
"""

import http.client
import json
import ssl
import threading
import urllib.error
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from email.message import Message
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from types import TracebackType
from typing import Any, Self

import certifi

# How long the model may stay silent before the relay gives up on a reply.
_SILENCE_SECONDS = 300
# Headers that belong to one connection, which each side of the relay sets for itself, those that
# hold a key, and the one that would have the model compress a reply the relay reads.
_NOT_PASSED_ON = {
    "host",
    "connection",
    "content-length",
    "transfer-encoding",
    "accept-encoding",
    "authorization",
    "x-api-key",
}


@dataclass(frozen=True)
class Prices:
    """What a model costs, in US dollars per million tokens."""

    input: float
    cache_read: float
    cache_write: float
    output: float


@dataclass(frozen=True)
class Upstream:
    """Where the model is: its address, the headers that hold its key, and its prices."""

    base_url: str
    key_headers: dict[str, str]
    prices: Prices


@dataclass(frozen=True)
class Usage:
    """The tokens of one reply. `input` leaves out those read from or written to the cache."""

    input: int = 0
    cache_read: int = 0
    cache_write: int = 0
    output: int = 0


def _events(reply: str) -> list[dict[str, Any]]:
    """The JSON objects in `reply`: itself, or those its lines hold when it was streamed."""
    events: list[dict[str, Any]] = []
    # A whole reply may be spread over many lines, and a line separator inside a JSON string is
    # not the end of a line.
    for text in (reply, *reply.split("\n")):
        try:
            event = json.loads(text.removeprefix("data:"))
        except ValueError:
            continue
        if isinstance(event, dict):
            events.append(event)
    return events


def usage_of(reply: str) -> Usage:
    """What `reply` says it used, from the Messages or the Responses format, streamed or whole.
    Later counts replace earlier ones, as they do in a stream."""
    counts: dict[str, Any] = {}
    for event in _events(reply):
        for part in (event.get("message"), event.get("response"), event):
            if isinstance(part, dict) and isinstance(part.get("usage"), dict):
                counts |= {
                    name: count for name, count in part["usage"].items() if count is not None
                }
    details = counts.get("input_tokens_details") or {}
    cached = details.get("cached_tokens") or 0
    written = details.get("cache_write_tokens") or 0
    return Usage(
        # The Responses format counts the cached tokens in the input and the Messages format
        # doesn't.
        input=counts.get("input_tokens", 0) - cached - written,
        cache_read=counts.get("cache_read_input_tokens", cached),
        cache_write=counts.get("cache_creation_input_tokens", written),
        output=counts.get("output_tokens", 0),
    )


def cost_usd(usage: Usage, prices: Prices) -> float:
    """What `usage` costs at `prices`."""
    return (
        usage.input * prices.input
        + usage.cache_read * prices.cache_read
        + usage.cache_write * prices.cache_write
        + usage.output * prices.output
    ) / 1_000_000


class _NoRedirects(urllib.request.HTTPRedirectHandler):
    """Hands a redirect back as the answer. Following it would send the key to where it leads."""

    def redirect_request(self, *_: Any, **__: Any) -> None:
        return None


class ModelRelay:
    """The relay, running from `with` to its end, with one line for each request in `log`.

    The model gets what `change` makes of the body of a request, which may run in several threads
    at once. A line holds the path and the body as the harness sent it. No header is kept, so no key
    is. A reply is passed on as it comes, and read to its end when the harness has gone, so its cost
    is counted. The end of the relay waits for such a reply. A model that can't be reached is
    answered with the status 502. The key goes to the model's own address and nowhere else: a
    path that doesn't start with a slash is refused with the status 400, and a redirect is passed
    on as it came.
    """

    def __init__(
        self, upstream: Upstream, log: Path, change: Callable[[bytes], bytes] = bytes
    ) -> None:
        self._upstream = upstream
        # A Python that uv installed on a Mac may find no root certificates of its own.
        trusted = ssl.create_default_context()
        trusted.load_verify_locations(certifi.where())
        https = urllib.request.HTTPSHandler(context=trusted)
        self._opener = urllib.request.build_opener(_NoRedirects, https)
        self._change = change
        self._log = log
        self._spent = 0.0
        self._asked: list[dict[str, Any]] = []
        self._lock = threading.Lock()
        self._server = ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        # The end of the relay waits for the replies underway.
        self._server.daemon_threads = False
        # The server looks every hundredth of a second whether it is told to stop.
        self._thread = threading.Thread(
            target=self._server.serve_forever, args=(0.01,), daemon=True
        )
        self.url = f"http://127.0.0.1:{self._server.server_address[1]}"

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

    def asked(self) -> list[dict[str, Any]]:
        """The body of every request so far that was a JSON object, in the order they came."""
        with self._lock:
            return list(self._asked)

    def spent_usd(self) -> float:
        """What every reply so far has cost."""
        with self._lock:
            return self._spent

    def _keep(self, path: str, body: bytes) -> None:
        try:
            asked = json.loads(body)
        except ValueError:
            asked = None
        with self._lock:
            if isinstance(asked, dict):
                self._asked.append(asked)
            with self._log.open("a", encoding="utf-8") as log:
                log.write(json.dumps({"path": path, "body": asked}) + "\n")

    def _count(self, reply: bytes) -> None:
        usage = usage_of(reply.decode("utf-8", "replace"))
        with self._lock:
            self._spent += cost_usd(usage, self._upstream.prices)

    def _ask(self, method: str, path: str, body: bytes, headers: Message) -> Any:
        """The model's answer, whatever its status is."""
        passed_on = {
            name: value for name, value in headers.items() if name.lower() not in _NOT_PASSED_ON
        }
        request = urllib.request.Request(
            self._upstream.base_url + path,
            data=body or None,
            headers=passed_on | self._upstream.key_headers,
            method=method,
        )
        try:
            return self._opener.open(request, timeout=_SILENCE_SECONDS)
        except urllib.error.HTTPError as answer:
            return answer

    def _handler(self) -> type[BaseHTTPRequestHandler]:
        relay = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:
                self._pass_on()

            def do_POST(self) -> None:
                self._pass_on()

            def _pass_on(self) -> None:
                body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                # Without the slash the path would carry on the name of the host or its port.
                if not self.path.startswith("/"):
                    self.send_error(400)
                    return
                relay._keep(self.path, body)
                try:
                    answer = relay._ask(self.command, self.path, relay._change(body), self.headers)
                except OSError:
                    self.send_error(502)
                    return
                with answer:
                    self._pass_back(answer)

            def _pass_back(self, answer: Any) -> None:
                self.send_response(answer.status)
                for name, value in answer.headers.items():
                    if name.lower() not in _NOT_PASSED_ON:
                        self.send_header(name, value)
                reply, harness_is_there = b"", self._sent(b"")
                try:
                    while piece := answer.read1(65536):
                        reply += piece
                        harness_is_there = harness_is_there and self._sent(piece)
                except (OSError, http.client.HTTPException):
                    # The model broke off. The harness sees the reply end where it did.
                    pass
                relay._count(reply)

            def _sent(self, piece: bytes) -> bool:
                """Send `piece`, or the headers when it is empty, and say whether the harness was
                there to take it."""
                try:
                    if piece:
                        self.wfile.write(piece)
                    else:
                        self.end_headers()
                except ConnectionError:
                    return False
                return True

            def log_message(self, format: str, *args: object) -> None:
                """Print nothing: the log holds the requests."""

        return Handler
