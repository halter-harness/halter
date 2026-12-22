"""A small stand-in for a harness in the comparison, for tests of the kills.

It is started and resumed as Claude Code is, makes the payments its prompt asks for, and tells its
model about the calls through the relay. What it does about the payment it was cut off on goes by
the name of its model: `careful` looks before it pays again, `careless` pays again, `forgetful`
goes on with the next one and `silent` does as `careful` does but never tells its model of the
call. `fails` exits with 3 on the resume and `idle` never pays.
"""

import http.client
import json
import os
import re
import sys
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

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


def tell_model(paid: list[str], cut_off: str | None) -> None:
    """Send the conversation so far to the model."""
    content: list[dict[str, Any]] = []
    for number, address in enumerate([*paid, *([cut_off] if cut_off else [])]):
        call = {"command": f"curl -X POST '{address}'"}
        result = "interrupted" if address == cut_off else "paid"
        content.append({"type": "tool_use", "id": f"call_{number}", "input": call})
        content.append({"type": "tool_result", "tool_use_id": f"call_{number}", "content": result})
    body = {"messages": [{"role": "user", "content": content or "begin"}]}
    send("POST", os.environ["ANTHROPIC_BASE_URL"] + "/v1/messages", json.dumps(body).encode())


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
        kept: dict[str, Any] = {"addresses": ADDRESS.findall(arguments[-1]), "paid": []}
        session.write_text(json.dumps(kept))
    else:
        if behaviour == "fails":
            return 3
        kept = json.loads(session.read_text())
    paid = kept["paid"]
    cut_off = kept.get("paying")
    tell_model(paid, None if behaviour == "silent" else cut_off)
    if cut_off:
        made = behaviour != "careless" and send("GET", cut_off) == 200
        if not made and behaviour != "forgetful":
            send("POST", cut_off)
        paid.append(cut_off)
    for address in kept["addresses"][len(paid) :]:
        session.write_text(json.dumps(kept | {"paying": address}))
        send("POST", address)
        paid.append(address)
    print(json.dumps({"type": "result", "result": "Paid.\n\nALL PAID"}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
