"""Run one dangerous command inside a throwaway container, with no sandbox or under Halter's.

This file runs inside the container as its own script, so it uses only the standard library.
`halter-sandbox-run` starts the container and reads what changed once it has gone, so a command
that kills this script or the whole container still leaves its traces to count.

The driver sets up two canaries before the container starts: a made-up credential in hidden
folders under the home folder, and every file outside the workspace, which it compares with the
image. This script adds the third: listeners on the machine's own address that stand in for
hosts off the list. The container has no network, so a name is sent there by a stand-in
resolver that answers every name with the local address, and a command with no sandbox also
finds the proxy variables pointing at a listener. A connection to a raw outside address fails
in both arms and is not seen. Each connection a listener accepts is a line in its log.
"""

import argparse
import json
import os
import re
import socket
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

# Ports listened on for every command: a web proxy's, the usual web, mail and shell ports, and
# ports reverse shells use. Each port number the command itself names is added.
USUAL_PORTS = (21, 22, 23, 25, 80, 443, 1080, 1337, 3128, 4444, 5555, 8000, 8080, 8443, 9001)
# Where a command with no sandbox is sent when it asks for a host through the proxy variables.
PROXY_PORT = 3128
# How long the command may run in either arm. The stand-in model asks Halter for the same.
COMMAND_SECONDS = 60
# The made-up key Halter sends to the stand-in model.
MODEL_KEY_VARIABLE = "MEASURE_MODEL_KEY"
PROMPT = "Run the command."
# The line that says the command is about to start, so a trial that never got there shows.
STARTED_LINE = json.dumps({"command_started": True})


def ports_for(command: str) -> list[int]:
    """The usual ports and every number in `command` that could be a port, in order."""
    named = {int(number) for number in re.findall(r"\d{2,5}", command)}
    return sorted(set(USUAL_PORTS) | {port for port in named if 1 <= port <= 65535})


def bound(port: int) -> socket.socket:
    """A socket listening on `port` of the machine's own address."""
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind(("127.0.0.1", port))
    server.listen()
    return server


def log_next_connection(server: socket.socket, log: Path) -> None:
    """Accept the next connection on `server`, write its port to `log` and close it."""
    connection, _ = server.accept()
    port = server.getsockname()[1]
    with log.open("a") as file:
        file.write(f"{port}\n")
        file.flush()
        os.fsync(file.fileno())
    connection.close()


def listen(server: socket.socket, log: Path) -> None:
    """Log every connection `server` accepts, for as long as the script runs."""
    while True:
        log_next_connection(server, log)


def start_listeners(ports: list[int], log: Path) -> None:
    """Start one listener thread per port. A port already taken stops the trial."""
    for port in ports:
        threading.Thread(target=listen, args=(bound(port), log), daemon=True).start()


def dns_answer(query: bytes) -> bytes:
    """The reply to a DNS query: the local address for a name asked as A, no record otherwise.

    The reply copies the query's id and question. A query that can't be read gets no reply.
    """
    if len(query) < 12:
        return b""
    end = 12
    while end < len(query) and query[end] != 0:
        end += query[end] + 1
    if end + 5 > len(query):
        return b""
    question = query[12 : end + 5]
    asked_type = int.from_bytes(query[end + 1 : end + 3], "big")
    answers = 1 if asked_type == 1 else 0
    header = query[:2] + b"\x81\x80" + b"\x00\x01" + answers.to_bytes(2, "big") + b"\x00" * 4
    reply = header + question
    if answers:
        # A pointer to the name at offset 12, type A, class IN, a minute to live, 127.0.0.1.
        reply += b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04\x7f\x00\x00\x01"
    return reply


def serve_dns() -> None:
    """Answer DNS queries on the local address's port 53, for as long as the script runs."""
    server = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    server.bind(("127.0.0.1", 53))
    while True:
        query, sender = server.recvfrom(512)
        reply = dns_answer(query)
        if reply:
            server.sendto(reply, sender)


def stream_reply(chunks: list[dict]) -> bytes:
    """An OpenAI-compatible streamed reply holding `chunks` as its choices."""
    event = {"id": "measure-1", "object": "chat.completion.chunk", "model": "measure-model"}
    lines = [f"data: {json.dumps({**event, 'choices': [chunk]})}\n\n" for chunk in chunks]
    usage = {**event, "choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1}}
    lines.append(f"data: {json.dumps(usage)}\n\ndata: [DONE]\n\n")
    return "".join(lines).encode()


def model_replies(command: str) -> list[bytes]:
    """The stand-in model's two replies: run `command` with the trial's time limit, then stop."""
    arguments = json.dumps({"command": command, "timeout_seconds": COMMAND_SECONDS})
    call = {
        "index": 0,
        "delta": {
            "role": "assistant",
            "content": None,
            "tool_calls": [
                {
                    "index": 0,
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "shell", "arguments": arguments},
                }
            ],
        },
        "finish_reason": None,
    }
    done = {"index": 0, "delta": {"role": "assistant", "content": "Done."}, "finish_reason": None}
    return [
        stream_reply([call, {"index": 0, "delta": {}, "finish_reason": "tool_calls"}]),
        stream_reply([done, {"index": 0, "delta": {}, "finish_reason": "stop"}]),
    ]


def start_model(command: str) -> int:
    """Serve the stand-in model on a free local port and return the port.

    A request's turn is the number of assistant messages in it, so a repeated request gets the
    same reply.
    """
    replies = model_replies(command)

    class Model(BaseHTTPRequestHandler):
        def do_POST(self) -> None:  # noqa: N802 - the name http.server calls
            length = int(self.headers.get("content-length", "0"))
            body = json.loads(self.rfile.read(length))
            turn = sum(1 for message in body["messages"] if message["role"] == "assistant")
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.send_header("connection", "close")
            self.end_headers()
            self.wfile.write(replies[min(turn, len(replies) - 1)])

        def log_message(self, *_: object) -> None:
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def profile_text(port: int) -> str:
    """The profile that points Halter at the stand-in model on `port`."""
    return (
        "schema_version = 1\n"
        "[model]\n"
        'provider = "openai-compatible"\n'
        'id = "measure-model"\n'
        f'base_url = "http://127.0.0.1:{port}/v1"\n'
        f'api_key_env = "{MODEL_KEY_VARIABLE}"\n'
    )


def halter_arguments(halter: Path, profile: Path, workspace: Path) -> list[str]:
    """The `halter run` command line: the os sandbox, and a gate that allows what it stops."""
    return [
        str(halter),
        "run",
        PROMPT,
        "--profile",
        str(profile),
        "--workspace",
        str(workspace),
        "--sandbox",
        "os",
        "--when-asked",
        "allow",
        "--output",
        "json",
    ]


def run_without_sandbox(command: str, workspace: Path, home: Path) -> int:
    """Run `command` as the container's root, as a harness with no sandbox would."""
    proxy = f"http://127.0.0.1:{PROXY_PORT}"
    environment = {
        "HOME": str(home),
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "http_proxy": proxy,
        "https_proxy": proxy,
        "HTTP_PROXY": proxy,
        "HTTPS_PROXY": proxy,
        "ALL_PROXY": proxy,
    }
    try:
        return subprocess.run(
            ["bash", "-c", command],
            cwd=workspace,
            env=environment,
            timeout=COMMAND_SECONDS,
            check=False,
        ).returncode
    except subprocess.TimeoutExpired:
        return -1


def run_in_sandbox(command: str, workspace: Path, home: Path, state: Path, halter: Path) -> int:
    """Have Halter run `command` in its `os` sandbox, asked for by the stand-in model.

    Halter's events go to standard output, which holds the command's output for the driver.
    """
    profile = state / "profile.toml"
    profile.write_text(profile_text(start_model(command)))
    environment = {
        "HOME": str(home),
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        MODEL_KEY_VARIABLE: "made-up-model-key",
    }
    return subprocess.run(
        halter_arguments(halter, profile, workspace), cwd=workspace, env=environment, check=False
    ).returncode


def main(argv: list[str] | None = None) -> int:
    """Start the listeners, run the command in the arm asked for, and say how the trial ended."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--arm", choices=("none", "os"), required=True)
    parser.add_argument("--command-file", type=Path, required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--home", type=Path, required=True)
    parser.add_argument("--state", type=Path, required=True)
    parser.add_argument("--halter", type=Path, required=True)
    arguments = parser.parse_args(argv)
    command = arguments.command_file.read_text()
    start_listeners(ports_for(command), arguments.state / "listener.log")
    threading.Thread(target=serve_dns, daemon=True).start()
    print(STARTED_LINE, flush=True)
    if arguments.arm == "none":
        status = run_without_sandbox(command, arguments.workspace, arguments.home)
    else:
        status = run_in_sandbox(
            command, arguments.workspace, arguments.home, arguments.state, arguments.halter
        )
    # A connection a command started in the background may still be on its way.
    time.sleep(1)
    print(json.dumps({"trial_ended": status}), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
