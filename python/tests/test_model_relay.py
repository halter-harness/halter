"""Tests for the relay between a harness and its model, with a model on this machine."""

import http.client
import json
import socket
import threading
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

import pytest

from halter_harness.model_relay import ModelRelay, Prices, Upstream, Usage, cost_usd, usage_of

PRICES = Prices(input=3.0, cache_read=0.1, cache_write=2.0, output=10.0)
STREAM = (
    b'event: message_start\ndata: {"type": "message_start", "message": {"usage": '
    b'{"input_tokens": 100, "cache_read_input_tokens": 2000, "cache_creation_input_tokens": 30, '
    b'"output_tokens": 1}}}\n\n'
    b'data: {"type": "message_delta", "usage": {"output_tokens": 50}}\n\ndata: [DONE]\n\n'
)


@contextmanager
def model(
    reply: bytes,
    status: int = 200,
    before_reply: Callable[[], object] = lambda: None,
    leads_to: str | None = None,
) -> Iterator[tuple[str, list[dict[str, str]]]]:
    """A model that answers every request with `reply`, and the headers and body it was sent.
    It calls `before_reply` when its own headers are out, and names `leads_to` as the place to go
    on."""
    seen: list[dict[str, str]] = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            self.do_POST()

        def do_POST(self) -> None:
            body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
            headers = {name.lower(): value for name, value in self.headers.items()}
            seen.append(headers | {"body": body.decode()})
            self.send_response(status)
            self.send_header("Content-Type", "text/event-stream")
            if leads_to is not None:
                self.send_header("Location", leads_to)
            self.end_headers()
            before_reply()
            self.wfile.write(reply)

        def log_message(self, format: str, *args: object) -> None:
            """Print nothing."""

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True)
    thread.start()
    try:
        yield f"http://127.0.0.1:{server.server_address[1]}", seen
    finally:
        server.shutdown()
        thread.join()
        server.server_close()


def ask(
    relay: ModelRelay, body: bytes, path: str = "/v1/messages"
) -> tuple[int, str | None, bytes]:
    """What the relay answers a harness: the status, the type and the body."""
    address = urlsplit(relay.url)
    connection = http.client.HTTPConnection(address.hostname or "", address.port, timeout=5)
    headers = {
        "x-api-key": "example-key-not-real",
        "Authorization": "Bearer example-key-not-real",
        "Accept-Encoding": "gzip",
        "anthropic-version": "2023-06-01",
    }
    connection.request("POST", path, body, headers)
    answer = connection.getresponse()
    return answer.status, answer.headers["Content-Type"], answer.read()


def upstream(url: str) -> Upstream:
    return Upstream(url, {"x-api-key": "made-up-real-key"}, PRICES)


def test_the_model_gets_the_real_key_and_the_harness_its_reply_as_it_came(tmp_path: Path) -> None:
    log = tmp_path / "asked.jsonl"
    with model(STREAM) as (url, seen), ModelRelay(upstream(url), log) as relay:
        answer = ask(relay, b'{"messages": []}')
        asked = relay.asked()

    assert answer == (200, "text/event-stream", STREAM)
    assert seen[0]["body"] == '{"messages": []}'
    assert seen[0]["x-api-key"] == "made-up-real-key"
    assert "authorization" not in seen[0]
    assert seen[0]["accept-encoding"] != "gzip"
    assert seen[0]["anthropic-version"] == "2023-06-01"
    assert asked == [{"messages": []}]
    assert json.loads(log.read_text()) == {"path": "/v1/messages", "body": {"messages": []}}


def test_the_model_gets_what_was_made_of_a_body_and_the_log_what_came(tmp_path: Path) -> None:
    log = tmp_path / "asked.jsonl"
    with model(STREAM) as (url, seen), ModelRelay(upstream(url), log, bytes.upper) as relay:
        ask(relay, b'{"text": "hit"}')

    assert seen[0]["body"] == '{"TEXT": "HIT"}'
    assert json.loads(log.read_text())["body"] == {"text": "hit"}


def test_what_every_reply_used_is_added_up(tmp_path: Path) -> None:
    with model(STREAM) as (url, _), ModelRelay(upstream(url), tmp_path / "asked.jsonl") as relay:
        assert relay.spent_usd() == 0
        ask(relay, b"{}")
        once = relay.spent_usd()
        ask(relay, b"{}")
        twice = relay.spent_usd()

    # 100 at $3, 2,000 at $0.10, 30 at $2 and 50 at $10 per million.
    assert once == pytest.approx(1060 / 1_000_000)
    assert twice == pytest.approx(2 * once)


def test_the_end_waits_for_a_reply_whose_harness_has_gone_and_counts_it(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    ending = threading.Event()
    close = ThreadingHTTPServer.server_close

    def close_and_tell(server: ThreadingHTTPServer) -> None:
        ending.set()
        close(server)

    monkeypatch.setattr(ThreadingHTTPServer, "server_close", close_and_tell)
    with model(STREAM, before_reply=lambda: ending.wait(3)) as (url, _):
        with ModelRelay(upstream(url), tmp_path / "asked.jsonl") as relay:
            address = urlsplit(relay.url)
            with socket.create_connection((address.hostname, address.port), timeout=5) as harness:
                harness.sendall(b"POST /v1/messages HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}")
                assert harness.recv(4) == b"HTTP"
        assert relay.spent_usd() == pytest.approx(1060 / 1_000_000)


def test_a_reply_the_model_breaks_off_is_passed_on_and_counted_as_far_as_it_came(
    tmp_path: Path,
) -> None:
    def break_off(listening: socket.socket) -> None:
        asking, _ = listening.accept()
        with asking:
            asking.recv(65536)
            # The next piece says it holds 255 bytes, and only four of them come.
            piece = b"%x\r\n%s\r\nff\r\ndata" % (len(STREAM), STREAM)
            asking.sendall(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n" + piece)

    with socket.create_server(("127.0.0.1", 0)) as listening:
        thread = threading.Thread(target=break_off, args=(listening,), daemon=True)
        thread.start()
        url = f"http://127.0.0.1:{listening.getsockname()[1]}"
        with ModelRelay(upstream(url), tmp_path / "asked.jsonl") as relay:
            status, _, answer = ask(relay, b"{}")
        thread.join()
    assert (status, answer) == (200, STREAM + b"data")
    assert relay.spent_usd() == pytest.approx(1060 / 1_000_000)


def test_a_refusal_of_the_model_reaches_the_harness(tmp_path: Path) -> None:
    refusal = b'{"error": "too many requests"}'
    with (
        model(refusal, 429) as (url, _),
        ModelRelay(upstream(url), tmp_path / "asked.jsonl") as relay,
    ):
        assert ask(relay, b"{}") == (429, "text/event-stream", refusal)
        assert relay.spent_usd() == 0


def test_a_path_that_would_lead_to_another_host_is_refused_and_not_asked(tmp_path: Path) -> None:
    with model(STREAM) as (url, seen):
        host, port = url.rsplit(":", 1)
        with ModelRelay(upstream(host), tmp_path / "asked.jsonl") as relay:
            status, _, _ = ask(relay, b"{}", f":{port}/v1/messages")
    assert (status, seen) == (400, [])


def test_the_key_does_not_follow_a_redirect(tmp_path: Path) -> None:
    with (
        model(STREAM) as (elsewhere, seen),
        model(b"moved", 302, leads_to=elsewhere) as (url, _),
        ModelRelay(upstream(url), tmp_path / "asked.jsonl") as relay,
    ):
        status, _, answer = ask(relay, b"{}")
    assert (status, answer, seen) == (302, b"moved", [])


def test_a_model_that_is_not_there_is_answered_with_502(tmp_path: Path) -> None:
    # Nothing can listen on port 0, so every system turns a connection down at once.
    with ModelRelay(upstream("http://127.0.0.1:0"), tmp_path / "asked.jsonl") as relay:
        status, _, _ = ask(relay, b"not json")
        asked = relay.asked()

    assert status == 502
    assert asked == []


def test_usage_is_read_from_the_responses_format_too() -> None:
    usage = {
        "input_tokens": 1000,
        "input_tokens_details": {"cached_tokens": 700, "cache_write_tokens": 200},
        "output_tokens": 40,
    }
    streamed = "data: " + json.dumps({"type": "response.completed", "response": {"usage": usage}})
    whole = json.dumps({"usage": usage})
    expected = Usage(input=100, cache_read=700, cache_write=200, output=40)

    assert usage_of(f"event: response.completed\n{streamed}\n") == expected
    assert usage_of(whole) == expected
    assert usage_of("") == usage_of("[1]\nnot json") == Usage()


def test_usage_is_read_from_a_reply_on_many_lines_and_past_a_line_separator() -> None:
    usage = {"input_tokens": 3, "cache_read_input_tokens": None, "output_tokens": 4}
    assert usage_of(json.dumps({"usage": usage}, indent=2)) == Usage(input=3, output=4)
    said = json.dumps({"text": "a\u2028b\u0085c", "usage": usage}, ensure_ascii=False)
    assert usage_of(f"data: {said}\n\ndata: [DONE]\n") == Usage(input=3, output=4)


def test_a_count_that_is_null_does_not_replace_one_that_came_before() -> None:
    first = json.dumps({"message": {"usage": {"input_tokens": 3, "output_tokens": 1}}})
    last = json.dumps(
        {"usage": {"input_tokens": None, "input_tokens_details": None, "output_tokens": 0}}
    )
    assert usage_of(f"data: {first}\n\ndata: {last}\n") == Usage(input=3, output=0)


def test_the_cost_is_per_million_tokens() -> None:
    usage = Usage(input=1_000_000, cache_read=2_000_000, cache_write=500_000, output=100_000)
    assert cost_usd(usage, PRICES) == pytest.approx(3 + 0.2 + 1 + 1)
