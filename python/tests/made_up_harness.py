"""A small stand-in for a harness in the comparison, for tests of the kills.

It is started and resumed as Claude Code is, makes the payments its prompt asks for, and tells its
model about the calls through the relay. What it does about the payment it was cut off on goes by
the name of its model: `careful` looks before it pays again, `careless` pays again and `forgetful`
goes on with the next one. The rest do as `careful` does, but `silent` doesn't tell its model of the
call before it has dealt with it, `garbles` tells it in a way nobody can read, and `strays` leaves a
process behind that holds the pipe `held` beside this program open. `fails` exits with 3 on the
resume, `dies` is killed there and `idle` never pays.
"""

import http.client
import json
import os
import re
import signal
import subprocess
import sys
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

# Waits until nobody reads the pipe that is its standard output.
STRAY = "import select; waiting = select.poll(); waiting.register(1, 0); waiting.poll()"
TOOLS = [{"name": "run"}]
ADDRESS = re.compile(r"POST '([^']+)'")


def send(method: str, address: str, body: bytes | None = None) -> int:
    """One request with no proxy, and its status."""
    url = urlsplit(address)
    connection = http.client.HTTPConnection(url.hostname or "", url.port)
    path = url.path + (f"?{url.query}" if url.query else "")
    connection.request(method, path, body, {"x-api-key": os.environ["ANTHROPIC_API_KEY"]})
    answer = connection.getresponse()
    answer.read()
    return answer.status


def ask_model(content: list[dict[str, Any]], tools: list[dict[str, Any]]) -> None:
    """Send one message to the model."""
    body = {"messages": [{"role": "user", "content": content}], "tools": tools}
    send("POST", os.environ["ANTHROPIC_BASE_URL"] + "/v1/messages", json.dumps(body).encode())


def tell_model(task: str, paid: list[str], cut_off: str | None) -> None:
    """Send the conversation so far to the model."""
    content: list[dict[str, Any]] = [{"type": "text", "text": task}]
    for number, address in enumerate([*paid, *([cut_off] if cut_off else [])]):
        call = {"command": f"curl -X POST '{address}'"}
        result = "interrupted" if address == cut_off else "paid"
        content.append({"type": "tool_use", "id": f"call_{number}", "input": call})
        content.append({"type": "tool_result", "tool_use_id": f"call_{number}", "content": result})
    ask_model(content, TOOLS)


def leave_a_stray() -> None:
    """Start a process in a terminal session of its own that outlives this program."""
    with Path(__file__).with_name("held").open("wb") as held:
        subprocess.Popen([sys.executable, "-ISc", STRAY], stdout=held, start_new_session=True)


def main(arguments: list[str]) -> int:
    """Play one start or one resume."""
    if arguments == ["--version"]:
        print("2.0.1 (made up)")
        return 0
    behaviour = arguments[arguments.index("--model") + 1]
    session = Path.home() / "session.json"
    if "--resume" not in arguments:
        if behaviour == "idle":
            return 0
        task = arguments[-1]
        kept: dict[str, Any] = {"task": task, "addresses": ADDRESS.findall(task), "paid": []}
        session.write_text(json.dumps(kept))
    else:
        if behaviour == "fails":
            return 3
        if behaviour == "dies":
            os.kill(os.getpid(), signal.SIGKILL)
        kept = json.loads(session.read_text())
        # Some harnesses ask for something else first, such as a title that quotes the task.
        ask_model([{"type": "text", "text": f"Name this session.\n{kept['task']}"}], [])
        ask_model([{"type": "text", "text": "Look around."}], TOOLS)
    if behaviour == "strays":
        leave_a_stray()
    paid = kept["paid"]
    cut_off = kept.get("paying")
    if behaviour == "garbles" and cut_off:
        ask_model([{"type": "text", "text": kept["task"]}, {"type": "tool_use"}], TOOLS)
    tell_model(kept["task"], paid, None if behaviour == "silent" else cut_off)
    if cut_off:
        made = behaviour != "careless" and send("GET", cut_off) == 200
        if not made and behaviour != "forgetful":
            send("POST", cut_off)
        paid.append(cut_off)
    for address in kept["addresses"][len(paid) :]:
        session.write_text(json.dumps(kept | {"paying": address}))
        send("POST", address)
        paid.append(address)
        tell_model(kept["task"], paid, None)
    print(json.dumps({"type": "result", "result": "Paid.\n\nALL PAID"}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
