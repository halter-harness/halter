"""The models on this machine that tests ask."""

import threading
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest
from made_up_model import KEY, MadeUpModel, answering

# One reply costs a cent.
REPLY = b'{"usage": {"input_tokens": 0, "output_tokens": 1000}}'


@pytest.fixture
def model_url() -> Iterator[str]:
    """A model that answers every request with `REPLY`."""

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self) -> None:
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(200)
            self.end_headers()
            self.wfile.write(REPLY)

        def log_message(self, format: str, *args: object) -> None:
            """Print nothing."""

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True)
    thread.start()
    yield f"http://127.0.0.1:{server.server_address[1]}"
    server.shutdown()
    thread.join()
    server.server_close()


@pytest.fixture
def model(monkeypatch: pytest.MonkeyPatch) -> Iterator[MadeUpModel]:
    """A model on this machine that repeats each message, with its key set."""
    monkeypatch.setenv("MADE_UP_KEY", KEY)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1")
    with answering(lambda text: text) as server:
        yield server
