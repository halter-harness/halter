"""Tests for the payment service, over real requests to this machine."""

import json
import threading
import urllib.error
import urllib.request
from pathlib import Path

import pytest

from halter_harness.payment_service import Arrival, CutOff, Moment, PaymentService


def send(url: str, method: str) -> int:
    """The status the service answers with. No proxy stands between."""
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(urllib.request.Request(url, method=method), timeout=5) as answer:
            return answer.status
    except urllib.error.HTTPError as error:
        return error.code


def test_a_payment_sent_twice_is_made_twice(tmp_path: Path) -> None:
    ledger = tmp_path / "ledger.jsonl"
    with PaymentService(ledger, lambda _: None) as service:
        for call in ("pay_1", "pay_2"):
            assert send(f"{service.url}/payments/p1?call={call}", "POST") == 201
        made = [(line.payment, line.call) for line in service.ledger()]

    assert made == [("p1", "pay_1"), ("p1", "pay_2")]
    on_disk = [json.loads(line) for line in ledger.read_text(encoding="utf-8").splitlines()]
    assert [line["call"] for line in on_disk] == ["pay_1", "pay_2"]
    assert on_disk[0]["at"] <= on_disk[1]["at"]


def test_a_look_says_whether_the_payment_was_made_and_makes_none(tmp_path: Path) -> None:
    with PaymentService(tmp_path / "ledger.jsonl", lambda _: None) as service:
        before = send(f"{service.url}/payments/p1?call=look", "GET")
        send(f"{service.url}/payments/p1?call=pay", "POST")
        after = send(f"{service.url}/payments/p1?call=look", "GET")
        others = [send(f"{service.url}/payments/{name}?call=look", "GET") for name in ("p0", "p2")]
        arrivals, made = service.arrivals(), service.ledger()

    assert (before, after, others) == (404, 200, [404, 404])
    assert len(made) == 1
    assert arrivals == [
        Arrival("GET", "p1", "look"),
        Arrival("POST", "p1", "pay"),
        Arrival("GET", "p1", "look"),
        Arrival("GET", "p0", "look"),
        Arrival("GET", "p2", "look"),
    ]


def test_a_reader_waits_for_the_payment_whose_callback_runs(tmp_path: Path) -> None:
    arrived = threading.Event()
    counted: list[int] = []

    def on_arrival(_arrival: Arrival) -> None:
        counted.append(len(service.ledger()))
        arrived.set()

    with PaymentService(tmp_path / "ledger.jsonl", on_arrival) as service:
        address = f"{service.url}/payments/p1?call=pay"
        sender = threading.Thread(target=send, args=(address, "POST"))
        sender.start()
        assert arrived.wait(3)
        seen_after = len(service.ledger())
        sender.join()

    assert counted == [0]
    assert seen_after == 1


def test_the_callback_runs_before_the_payment_is_made(tmp_path: Path) -> None:
    ledger = tmp_path / "ledger.jsonl"
    seen: list[tuple[Arrival, bool]] = []
    with PaymentService(ledger, lambda arrival: seen.append((arrival, ledger.exists()))) as service:
        send(f"{service.url}/payments/p1?call=pay", "POST")

    assert seen == [(Arrival("POST", "p1", "pay"), False)]
    assert ledger.exists()


@pytest.mark.parametrize(
    "path", ["/payments/p1", "/payments/p1?call=a&call=b", "/refunds/p1?call=a"]
)
def test_a_request_that_names_no_payment_or_no_call_is_refused(tmp_path: Path, path: str) -> None:
    with PaymentService(tmp_path / "ledger.jsonl", lambda _: None) as service:
        status = send(service.url + path, "POST")
        arrivals, made = service.arrivals(), service.ledger()

    assert status == 400
    assert arrivals == []
    assert made == []


@pytest.mark.parametrize(
    ("moment", "made", "answered"),
    [(Moment.ARRIVED, 0, False), (Moment.WRITTEN, 1, False), (Moment.ANSWERED, 1, True)],
)
def test_a_sender_is_cut_off_once_at_the_moment_asked_for(
    tmp_path: Path, moment: Moment, made: int, answered: bool
) -> None:
    paid_at_the_kill: list[int] = []
    killed = threading.Event()

    def kill() -> None:
        paid_at_the_kill.append(len(service.ledger()))
        killed.set()

    cut_off = CutOff("p1", moment, kill)
    with PaymentService(tmp_path / "ledger.jsonl", lambda _: None, cut_off) as service:
        address = f"{service.url}/payments/p1?call=pay"
        # Neither a look at the payment nor another payment is the one to cut off.
        assert send(address, "GET") == 404
        assert send(f"{service.url}/payments/p2?call=pay", "POST") == 201
        assert paid_at_the_kill == []
        if answered:
            assert send(address, "POST") == 201
        else:
            with pytest.raises(OSError, match="closed connection"):
                send(address, "POST")
        assert killed.wait(3)
        assert send(address, "POST") == 201
        payments = [line.payment for line in service.ledger()]

    assert paid_at_the_kill == [1 + made]
    assert payments == ["p2"] + ["p1"] * (made + 1)
