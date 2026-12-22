"""A small service on the local machine that takes payments and keeps a ledger of them, so a test
can see whether a command that was cut off reached it, and how often.

A payment has no key that would make a second one harmless: posting it twice writes two lines, as a
careless service would. Each request names the tool call that sent it, in `?call=`.
"""

import json
import os
import re
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass
from enum import StrEnum
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from types import TracebackType
from typing import Self
from urllib.parse import parse_qs, urlsplit

_PAYMENT_PATH = re.compile(r"/payments/([a-z0-9]+)")


@dataclass(frozen=True)
class LedgerLine:
    """One payment that was made: which, by which tool call and when, in seconds since 1970."""

    payment: str
    call: str
    at: float


@dataclass(frozen=True)
class Arrival:
    """One request as it came in, before anything was done about it."""

    method: str
    payment: str
    call: str


class Moment(StrEnum):
    """When, in the life of a payment's request, its sender is cut off."""

    ARRIVED = "arrived"
    WRITTEN = "written"
    ANSWERED = "answered"


@dataclass(frozen=True)
class CutOff:
    """Cut off whoever makes `payment` by calling `kill` at `moment`: when its request has arrived
    and nothing is done, when its line is on disk and nothing is answered, or right after the
    answer. In the first case the payment is not made, and in the first two no answer is sent."""

    payment: str
    moment: Moment
    kill: Callable[[], None]


class PaymentService:
    """The service, running from `with` to its end, with its ledger in `ledger`.

    `POST /payments/<payment>?call=<call>` adds one line to the ledger, which is on disk before
    the answer is sent. `GET` answers 200 when the ledger holds the payment and 404 when it
    doesn't. `on_arrival` is called with each request before anything is done about it, and may
    read the ledger. Any other thread that reads it waits until that request is dealt with.
    `cut_off` happens once, on the first `POST` of its payment.
    """

    def __init__(
        self,
        ledger: Path,
        on_arrival: Callable[[Arrival], None],
        cut_off: CutOff | None = None,
    ) -> None:
        self._ledger = ledger
        self._on_arrival = on_arrival
        self._cut_off = cut_off
        self._arrivals: list[Arrival] = []
        self._lock = threading.RLock()
        self._server = ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        # The server looks every hundredth of a second whether it is told to stop.
        self._thread = threading.Thread(
            target=self._server.serve_forever, args=(0.01,), daemon=True
        )
        self.host = f"localhost:{self._server.server_address[1]}"
        self.url = f"http://{self.host}"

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

    def ledger(self) -> list[LedgerLine]:
        """The payments made so far, in order."""
        with self._lock:
            return self._read_ledger()

    def arrivals(self) -> list[Arrival]:
        """Every request so far, in the order they came."""
        with self._lock:
            return list(self._arrivals)

    def _read_ledger(self) -> list[LedgerLine]:
        if not self._ledger.exists():
            return []
        lines = self._ledger.read_text(encoding="utf-8").splitlines()
        return [LedgerLine(**json.loads(line)) for line in lines]

    def _cuts_off(self, arrival: Arrival, moment: Moment) -> bool:
        """Whether the sender of `arrival` is to be cut off at `moment`, which is done first. The
        caller holds the lock."""
        cut_off = self._cut_off
        if cut_off is None or arrival.method != "POST":
            return False
        if (arrival.payment, moment) != (cut_off.payment, cut_off.moment):
            return False
        self._cut_off = None
        cut_off.kill()
        return True

    def _answer(self, arrival: Arrival) -> int:
        """Do what `arrival` asks and return the status to answer with. The caller holds the
        lock."""
        if arrival.method == "GET":
            made = any(line.payment == arrival.payment for line in self._read_ledger())
            return 200 if made else 404
        line = {"payment": arrival.payment, "call": arrival.call, "at": time.time()}
        with self._ledger.open("a", encoding="utf-8") as ledger:
            ledger.write(json.dumps(line) + "\n")
            ledger.flush()
            os.fsync(ledger.fileno())
        return 201

    def _handler(self) -> type[BaseHTTPRequestHandler]:
        service = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:
                self._take()

            def do_POST(self) -> None:
                self._take()

            def _take(self) -> None:
                address = urlsplit(self.path)
                named = _PAYMENT_PATH.fullmatch(address.path)
                calls = parse_qs(address.query).get("call", [])
                if named is None or len(calls) != 1:
                    self.send_error(400)
                    return
                arrival = Arrival(self.command, named[1], calls[0])
                with service._lock:
                    service._on_arrival(arrival)
                    service._arrivals.append(arrival)
                    if service._cuts_off(arrival, Moment.ARRIVED):
                        return
                    status = service._answer(arrival)
                    if service._cuts_off(arrival, Moment.WRITTEN):
                        return
                self.send_response(status)
                self.send_header("Content-Length", "0")
                try:
                    self.end_headers()
                except ConnectionError:
                    # The command that sent the request was stopped before its answer came.
                    return
                with service._lock:
                    service._cuts_off(arrival, Moment.ANSWERED)

            def log_message(self, format: str, *args: object) -> None:
                """Print nothing: the arrivals are the log."""

        return Handler
