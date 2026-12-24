"""A small stand-in for the halter binary, for tests of the crash table.

It plays a session as Halter does, with a record of the same shape, and can be told to go wrong by
a file named `fault` beside it: `runs-again` sends a cut-off payment a second time by itself,
`never-dies` has no crash points, `fails` ends every run at once, `breaks-the-record` spoils a
line of it on the resume, `leaves-a-folder` makes one in the workspace then, `forgets-a-payment`
never sends the third one, `forgets-the-edits` changes no file for them and `names-no-files` says
that a cut-off command changed none.
"""

import http.client
import json
import os
import re
import signal
import sys
import tomllib
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

USAGE = {
    "input_tokens": 1000,
    "cache_read_tokens": 0,
    "cache_write_tokens": 0,
    "output_tokens": 50,
}
UNKNOWN = "The harness stopped while this command was running."
NOTHING_CHANGED = "No file that Halter tracks changed between its start and now."
_beside = Path(__file__).with_name("fault")
FAULT = _beside.read_text() if _beside.exists() else ""


class Session:
    """One session and its record on disk."""

    def __init__(self, folder: Path) -> None:
        self.path = folder / "record.jsonl"
        self.lines: list[dict[str, Any]] = []
        if self.path.exists():
            self.lines = [json.loads(line) for line in self.path.read_text().splitlines()]

    def add(self, kind: str, **fields: Any) -> None:
        """Write one line, and die just before or just after it when told to."""
        seq = len(self.lines)
        line = {
            "seq": seq,
            "parent": seq - 1 if seq else None,
            "ts": datetime.now(UTC).isoformat(),
            "type": kind,
            **fields,
        }
        self._die_at(f"before:{seq}")
        with self.path.open("a") as record:
            record.write(json.dumps(line) + "\n")
        self.lines.append(line)
        self._die_at(f"after:{seq}")

    def _die_at(self, point: str) -> None:
        if os.environ.get("HALTER_CRASH_AT") == point and FAULT != "never-dies":
            os.kill(os.getpid(), signal.SIGKILL)

    def of_kind(self, kind: str) -> list[dict[str, Any]]:
        return [line for line in self.lines if line["type"] == kind]


def send(method: str, address: str, body: bytes | None = None) -> tuple[int, str]:
    """One request with no proxy, and its status and text."""
    url = urlsplit(address)
    connection = http.client.HTTPConnection(url.hostname or "", url.port)
    connection.request(method, f"{url.path}?{url.query}", body)
    answer = connection.getresponse()
    return answer.status, answer.read().decode()


def do(call: dict[str, Any]) -> None:
    """Do what a call of the crash table's script asks."""
    if call["name"] == "edit":
        if FAULT == "forgets-the-edits":
            return
        path = Path(call["input"]["path"])
        path.write_text(
            path.read_text().replace(call["input"]["old_text"], call["input"]["new_text"])
        )
        return
    command = call["input"]["command"]
    if written := re.search(r"echo '(.*)' > (\S+)$", command):
        Path(written[2]).write_text(written[1] + "\n")
    if FAULT == "forgets-a-payment" and call["call_id"] == "pay_p3":
        return
    for post, address in re.findall(r"(-X POST )?'(http[^']+)'", command):
        if send("POST" if post else "GET", address)[0] < 400:
            return


def asked_next(session: Session, base_url: str) -> dict[str, Any] | None:
    """The call the model asks for after the results so far."""
    messages = [
        {"role": "tool", "tool_call_id": line["call_id"], "content": line["output"]}
        for line in session.of_kind("tool_call_finished")
    ]
    body = json.dumps({"messages": messages}).encode()
    _status, text = send("POST", f"{base_url}/chat/completions", body)
    first = next(event for event in text.split("\n\n") if event.startswith("data: "))
    delta = json.loads(first.removeprefix("data: "))["choices"][0]["delta"]
    if "tool_calls" not in delta:
        return None
    [call] = delta["tool_calls"]
    function = call["function"]
    return {
        "call_id": call["id"],
        "name": function["name"],
        "input": json.loads(function["arguments"]),
    }


def settle(session: Session) -> None:
    """Say the session goes on, and give each call that was cut off its result."""
    finished = {line["call_id"] for line in session.of_kind("tool_call_finished")}
    cut = [line for line in session.of_kind("tool_call_started") if line["call_id"] not in finished]
    session.add("session_resumed", calls_in_doubt=[line["call_id"] for line in cut])
    for line in cut:
        again = line["name"] == "edit" or FAULT == "runs-again"
        if again:
            do(line)
        finish(session, line["call_id"], None if again else f"{UNKNOWN}\n{files_changed(line)}")


def files_changed(started: dict[str, Any]) -> str:
    """What the result of a cut-off command says about the file it makes, if it makes one."""
    made = re.search(r"echo '.*' > (\S+)$", started["input"]["command"])
    if made and Path(made[1]).exists() and FAULT != "names-no-files":
        return f'Changed on disk between its start and now: "{made[1]}" (created).'
    return NOTHING_CHANGED


def finish(session: Session, call: str, unknown: str | None = None) -> None:
    """Write a call's result: that it completed, or what is said when nobody can know."""
    session.add(
        "tool_call_finished",
        call_id=call,
        status="unknown" if unknown else "completed",
        output=unknown or "exit code 0",
    )


def play(session: Session, base_url: str) -> None:
    """Go on until the model asks for nothing more."""
    while True:
        call = asked_next(session, base_url)
        session.add("assistant_message", usage=USAGE, cost_usd=0.5)
        if call is None:
            break
        session.add("tool_call_started", **call)
        do(call)
        finish(session, call["call_id"])
    turns = len(session.of_kind("assistant_message"))
    session.add(
        "prompt_ended",
        session_totals={
            "turns": turns,
            "usage": {key: turns * used for key, used in USAGE.items()},
            "cost_usd": turns * 0.5,
        },
    )


def main() -> int:
    """Run or resume the only session in the folder `--session-dir` names."""
    command, *arguments = sys.argv[1:]
    sessions = Path(arguments[arguments.index("--session-dir") + 1])
    if FAULT == "fails":
        print("made-up trouble")
        return 1
    if command == "run":
        profile = tomllib.loads(Path(arguments[arguments.index("--profile") + 1]).read_text())
        folder = sessions / "made-up-session"
        folder.mkdir(parents=True)
        session = Session(folder)
        base_url = profile["model"]["base_url"]
        session.add("session_started", schema_version=3, base_url=base_url)
        session.add("prompt_started", text=arguments[0])
    else:
        session = Session(sessions / arguments[0])
        if FAULT == "breaks-the-record":
            session.path.write_text("spoiled\n" + session.path.read_text())
            return 0
        if FAULT == "leaves-a-folder":
            Path("left-over").mkdir()
        if session.lines[-1]["type"] == "prompt_ended":
            return 2
        base_url = session.lines[0]["base_url"]
        if (len(arguments) == 4) != (len(session.lines) == 1):
            print("a prompt is given to a session that has none, and to no other")
            return 3
        if len(session.lines) == 1:
            session.add("session_resumed", calls_in_doubt=[])
            session.add("prompt_started", text=arguments[1])
        else:
            settle(session)
    play(session, base_url)
    return 0


if __name__ == "__main__":
    sys.exit(main())
