"""Reverts a session of OpenCode to before its first prompt, or undoes that, through OpenCode's own
server, which runs only for the one call.
"""

import json
import re
import subprocess
import sys
import urllib.request
from collections.abc import Sequence
from typing import Any

_ADDRESS = re.compile(r"listening on (http://\S+)")


def main(argv: Sequence[str] | None = None) -> int:
    """Print the names of the files that OpenCode says it changed. The arguments are OpenCode's
    program, a session of the folder this runs in, and `revert` or `unrevert`."""
    program, session, call = sys.argv[1:] if argv is None else argv
    server = subprocess.Popen(
        [program, "serve", "--hostname", "127.0.0.1", "--port", "0"],
        stdout=subprocess.PIPE,
        encoding="utf-8",
    )
    try:
        print(_changed_files(_address(server), session, call))
    finally:
        server.kill()
        server.wait()
    return 0


def _address(server: subprocess.Popen[str]) -> str:
    assert server.stdout is not None
    for line in server.stdout:
        if found := _ADDRESS.search(line):
            return found[1]
    raise SystemExit("OpenCode's server ended before it said where it listens")


def _changed_files(address: str, session: str, call: str) -> str:
    asked: dict[str, str] = {}
    if call == "revert":
        messages = _answer(f"{address}/session/{session}/message")
        asked = {"messageID": messages[0]["info"]["id"]}
    answer = _answer(f"{address}/session/{session}/{call}", asked)
    lines = answer.get("revert", {}).get("diff", "").split("\n")
    # The text of the files is in there too, and what a file holds says nothing of its own name.
    return "\n".join(line for line in lines if line.startswith("diff --git "))


def _answer(address: str, body: dict[str, str] | None = None) -> Any:
    """The answer to a `GET`, or to a `POST` when there is a body. No proxy is asked."""
    data = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(address, data, {"Content-Type": "application/json"})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(request) as answer:
        return json.load(answer)


if __name__ == "__main__":
    sys.exit(main())
