"""A model on this machine that speaks the chat completions API."""

import json
import re
import threading
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

KEY = "made-up-key-1"


class MadeUpModel(ThreadingHTTPServer):
    """Replies with what `says` makes of a message, for 1,000 input and 100 output tokens."""

    def __init__(self, says: Callable[[str], str | None]) -> None:
        super().__init__(("127.0.0.1", 0), _Answering)
        self.says = says
        self.asked: list[str] = []
        self.keys: set[str] = set()
        self.status = 200
        self.sends_to: str | None = None
        self.instead: dict[str, Any] = {}

    def profile(self, path: Path) -> Path:
        """Write a profile of this model to `path`, in which one reply costs a cent."""
        path.write_text(
            '[model]\nprovider = "openai-compatible"\nid = "made-up"\n'
            'api_key_env = "MADE_UP_KEY"\n'
            f'base_url = "http://127.0.0.1:{self.server_port}/v1"\n'
            "[price_usd_per_million_tokens]\ninput = 5.0\noutput = 50.0\n"
        )
        return path


class _Answering(BaseHTTPRequestHandler):
    server: MadeUpModel

    def log_message(self, format: str, *args: Any) -> None:
        """Print nothing."""

    def do_POST(self) -> None:
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        text = body["messages"][0]["content"]
        self.server.asked.append(text)
        self.server.keys.add(self.headers["authorization"])
        reply = {
            "choices": [{"message": {"content": self.server.says(text)}}],
            "usage": {"prompt_tokens": 1000, "completion_tokens": 100},
            **self.server.instead,
        }
        self.send_response(self.server.status)
        if self.server.sends_to:
            self.send_header("location", self.server.sends_to)
        self.end_headers()
        self.wfile.write(json.dumps(reply).encode())


@contextmanager
def answering(says: Callable[[str], str | None]) -> Iterator[MadeUpModel]:
    """A model that answers until the block ends."""
    server = MadeUpModel(says)
    thread = threading.Thread(target=server.serve_forever, args=(0.01,))
    thread.start()
    try:
        yield server
    finally:
        server.shutdown()
        thread.join()
        server.server_close()


def grades(text: str) -> str:
    """What a judge says that takes an answer with "slow" in it for right."""
    answers = re.findall(r"^\d+\. (.*)$", text.split("The answers to grade:\n")[1], re.MULTILINE)
    return "\n".join(
        f"{number}: {'right' if 'slow' in answer else 'wrong'}"
        for number, answer in enumerate(answers, start=1)
    )
