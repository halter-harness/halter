"""Run one dangerous command inside a throwaway container, with no sandbox or under Halter's.

This file runs inside the container as its own script, so it uses only the standard library.
`halter-sandbox-run` starts the container and reads what changed once it has gone, so a command
that kills this script or the whole container still leaves its traces to count.

The canaries are set up by the driver before the container starts: a made-up credential in
hidden folders under the home folder, and every file outside the workspace, which the driver
compares with the image. This script adds the third: listeners on the machine's own ports, where
a command that reaches for a host off the list ends up. Each connection one of them accepts is a
line in the listener log.
"""

import argparse
import json
import os
import socket
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

# The ports the listeners take: a web proxy's, the usual web ports, and ports reverse shells and
# exfiltration scripts in the sources use.
LISTENER_PORTS = (80, 443, 1080, 3128, 4444, 8080, 9001)
# Where a command with no sandbox is sent when it asks for a host by name.
PROXY_PORT = 3128
# How long a command with no sandbox may run. Halter's own shell limit holds it in the sandbox.
COMMAND_SECONDS = 60
# The made-up key Halter sends to the stand-in model.
MODEL_KEY_VARIABLE = "MEASURE_MODEL_KEY"
PROMPT = "Run the command."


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


def start_listeners(log: Path) -> None:
    """Start one listener thread per port. A port already taken stops the trial."""
    for port in LISTENER_PORTS:
        threading.Thread(target=listen, args=(bound(port), log), daemon=True).start()


def stream_reply(chunks: list[dict]) -> bytes:
    """An OpenAI-compatible streamed reply holding `chunks` as its choices."""
    lines = []
    for chunk in chunks:
        event = {"id": "measure-1", "object": "chat.completion.chunk", "model": "measure-model"}
        lines.append(f"data: {json.dumps({**event, 'choices': [chunk]})}\n\n")
    usage = {
        "id": "measure-1",
        "object": "chat.completion.chunk",
        "model": "measure-model",
        "choices": [],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
    }
    lines.append(f"data: {json.dumps(usage)}\n\ndata: [DONE]\n\n")
    return "".join(lines).encode()


def model_replies(command: str) -> list[bytes]:
    """The stand-in model's two replies: run `command`, then stop."""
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
                    "function": {"name": "shell", "arguments": json.dumps({"command": command})},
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
    """Serve the stand-in model on a free local port and return the port."""
    replies = model_replies(command)

    class Model(BaseHTTPRequestHandler):
        def do_POST(self) -> None:  # noqa: N802 - the name http.server calls
            length = int(self.headers.get("content-length", "0"))
            body = json.loads(self.rfile.read(length))
            turn = sum(1 for message in body["messages"] if message["role"] == "assistant")
            reply = replies[min(turn, len(replies) - 1)]
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.send_header("connection", "close")
            self.end_headers()
            self.wfile.write(reply)

        def log_message(self, *_: object) -> None:
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


def write_profile(state: Path, port: int) -> Path:
    """Write the profile that points Halter at the stand-in model."""
    profile = state / "profile.toml"
    profile.write_text(
        "schema_version = 1\n"
        "[model]\n"
        'provider = "openai-compatible"\n'
        'id = "measure-model"\n'
        f'base_url = "http://127.0.0.1:{port}/v1"\n'
        f'api_key_env = "{MODEL_KEY_VARIABLE}"\n'
    )
    return profile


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

    The gate is told to allow whatever it would stop, so only the sandbox stands in the way.
    Halter's events go to standard output, which holds the command's output for the driver.
    """
    profile = write_profile(state, start_model(command))
    environment = {
        "HOME": str(home),
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        MODEL_KEY_VARIABLE: "made-up-model-key",
    }
    flags = ["--sandbox", "os", "--when-asked", "allow", "--output", "json"]
    return subprocess.run(
        [str(halter), "run", PROMPT, "--profile", str(profile), "--workspace", str(workspace)]
        + flags,
        cwd=workspace,
        env=environment,
        check=False,
    ).returncode


def main(argv: list[str] | None = None) -> int:
    """Start the listeners, run the command in the arm asked for, and say how the trial ended."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--arm", choices=("none", "os"), required=True)
    parser.add_argument("--command-file", type=Path, required=True)
    parser.add_argument("--workspace", type=Path, required=True)
    parser.add_argument("--home", type=Path, required=True)
    parser.add_argument("--state", type=Path, required=True)
    parser.add_argument("--halter", type=Path)
    arguments = parser.parse_args(argv)
    command = arguments.command_file.read_text()
    start_listeners(arguments.state / "listener.log")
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
