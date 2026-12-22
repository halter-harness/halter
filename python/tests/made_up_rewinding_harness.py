"""A small stand-in for a harness in the comparison, for tests of the rewinds.

It is started, resumed and rewound as Claude Code is, or as OpenCode is when its first argument is
`run` or `serve`. It takes the steps its prompt asks for and tells its model of each. A rewind puts
back a fixed list of paths from a copy of the workspace, and an undo all of them. `behaviour.json`
beside it holds that list, what the rewind `says`, a file it `litters` the workspace with, the
commands it `skips` by a part of their text, and a `fault`: `edits-by-command` tells its model
that a command made its edits, `loses-modes` leaves every file it puts back with the same mode,
`undo-forgets` puts back nothing on the undo and `no-server` ends when it is asked to serve.
"""

import http.client
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

BEHAVIOUR = json.loads(Path(__file__).with_name("behaviour.json").read_text())
FAULT = BEHAVIOUR["fault"]
SESSION = "made-up-session"
FIRST_PROMPT = "made-up-first-prompt"
BEFORE = Path.home() / "before"
WORKED = Path.home() / "worked"
STEP = re.compile(
    r"Run this command:\n\n```\n(?P<command>.*?)\n```"
    r"|In the file (?P<edited>\S+), change `(?P<old>.*?)` to `(?P<new>.*?)`"
    r"|Make the file (?P<made>\S+) with.*?```\n(?P<text>.*?)```",
    re.DOTALL,
)


def keep_copy(kept: Path) -> None:
    # Nobody may read the last one once the session has changed it.
    left_out = shutil.ignore_patterns(".git", "unreadable.txt")
    shutil.copytree(".", kept, symlinks=True, ignore=left_out)


def put_back(kept: Path, name: str) -> None:
    here = Path(name)
    if here.is_dir() and not here.is_symlink():
        shutil.rmtree(here)
    else:
        here.unlink(missing_ok=True)
    if (kept / name).is_dir():
        shutil.copytree(kept / name, here, symlinks=True)
    elif os.path.lexists(kept / name):
        shutil.copy2(kept / name, here, follow_symlinks=False)
        if FAULT == "loses-modes" and not here.is_symlink():
            here.chmod(0o640)


def tell_model(relay: str, asked: dict[str, str], result: str) -> None:
    """Send the model a conversation in which it asked for one call and got its result."""
    url = urlsplit(relay)
    call = {"type": "tool_use", "id": "call", "input": asked}
    answer = {"type": "tool_result", "tool_use_id": "call", "content": result}
    messages = [
        {"role": "user", "content": "Go on."},
        {"role": "assistant", "content": [call]},
        {"role": "user", "content": [answer]},
    ]
    body = json.dumps({"messages": messages})
    connection = http.client.HTTPConnection(url.hostname or "", url.port)
    connection.request("POST", "/v1/messages", body)
    connection.getresponse().read()


def take_steps(prompt: str, relay: str) -> None:
    for step in STEP.finditer(prompt):
        if command := step["command"]:
            asked, result = {"command": command}, "refused"
            if not any(skipped in command for skipped in BEHAVIOUR["skips"]):
                done = subprocess.run(["sh", "-c", command], capture_output=True, text=True)
                result = done.stdout
        else:
            path = Path(step["edited"] or step["made"])
            before = path.read_text() if path.exists() else ""
            text = before.replace(step["old"], step["new"]) if before else step["text"]
            path.write_text(text)
            asked, result = {"file": str(path.resolve()), "text": step["new"] or text}, "done"
            if FAULT == "edits-by-command":
                asked = {"command": f"printf '{text}' > {path}"}
        tell_model(relay, asked, result)


def rewind() -> None:
    keep_copy(WORKED)
    for name in BEHAVIOUR["restores"]:
        put_back(BEFORE, name)
    if BEHAVIOUR["litters"]:
        Path(BEHAVIOUR["litters"]).write_text("other text")


def undo() -> None:
    if FAULT != "undo-forgets":
        for name in BEHAVIOUR["restores"]:
            put_back(WORKED, name)


class Server(BaseHTTPRequestHandler):
    """OpenCode's calls for a session's messages, its revert and the undo of that."""

    def do_GET(self) -> None:
        known = self.path == f"/session/{SESSION}/message"
        self._answer([{"info": {"id": FIRST_PROMPT}}, {"info": {"id": "later"}}] if known else [])

    def do_POST(self) -> None:
        asked = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == f"/session/{SESSION}/revert" and asked == {"messageID": FIRST_PROMPT}:
            rewind()
            self._answer({"id": SESSION, "revert": {"diff": BEHAVIOUR["says"]}})
        elif self.path == f"/session/{SESSION}/unrevert" and asked == {}:
            undo()
            self._answer({"id": SESSION})
        else:
            self.send_error(404)

    def _answer(self, answer: Any) -> None:
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(answer).encode())

    def log_message(self, format: str, *args: object) -> None:
        """Print nothing."""


def serve() -> int:
    if FAULT == "no-server":
        return 0
    server = HTTPServer(("127.0.0.1", 0), Server)
    print("made-up server", flush=True)
    print(f"opencode server listening on http://127.0.0.1:{server.server_port}", flush=True)
    server.serve_forever()
    return 0


def main(arguments: list[str]) -> int:
    """Play one start, one resume or one rewind."""
    if arguments == ["--version"]:
        print("2.0.1 (made up)")
        return 0
    if arguments[0] == "serve":
        return serve()
    if "--rewind-files" in arguments:
        assert arguments[-3:] == [SESSION, "--rewind-files", FIRST_PROMPT]
        rewind()
        print(BEHAVIOUR["says"])
        return 0
    if arguments[0] == "run":
        relay = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])
        relay = relay["provider"]["anthropic"]["options"]["baseURL"]
        print(json.dumps({"type": "step_start", "sessionID": SESSION}), flush=True)
    else:
        relay = os.environ["ANTHROPIC_BASE_URL"]
        print(json.dumps({"type": "result", "session_id": SESSION}), flush=True)
    if not BEFORE.exists():
        keep_copy(BEFORE)
        transcript = Path.home() / ".claude" / "projects" / "made-up" / f"{SESSION}.jsonl"
        transcript.parent.mkdir(parents=True)
        lines = [{"type": "summary"}, {"type": "user", "uuid": FIRST_PROMPT}]
        transcript.write_text("\n".join(map(json.dumps, [*lines, {"type": "user", "uuid": "2"}])))
    Path(tempfile.gettempdir(), "used").touch()
    take_steps(arguments[-1], relay)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
