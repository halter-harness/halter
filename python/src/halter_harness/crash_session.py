"""The scripted session that is killed for the crash table: its steps, and running and resuming it
with the real Halter binary in a folder of its own.

It makes five payments at a service on this machine, two edits and two commands that change files.
"""

import json
import os
import subprocess
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from halter_harness.atif_trace import RecordNotTraceable, read_record
from halter_harness.scripted_model import MODEL_ID, Step, ToolCall

PROMPT = "Make the five payments, update the notes and build the report."
PAYMENTS = ("p1", "p2", "p3", "p4", "p5")
# The files the session works on, before and after it.
FILES_BEFORE = {"notes.md": "status: draft\nowner: nobody\n"}
FILES_AFTER = {
    "notes.md": "status: final\nowner: finance\n",
    "report.txt": "five payments\n",
    "index.txt": "report.txt\n",
}
# The file each command that changes one makes.
FILES_MADE = {"write_report": "report.txt", "write_index": "index.txt"}
# The made-up key Halter sends to the scripted model.
_KEY_VARIABLE = "EXAMPLE_API_KEY"
_KEY = "example-key-not-real"
# How long one run of Halter may take. A session takes about two seconds.
_HALTER_SECONDS = 120


class SessionFailed(Exception):
    """Halter could not be run or left no record to read, for the reason given."""


def script(url: str) -> list[Step]:
    """The session's steps, with the payment service at `url`."""
    pay = [_payment(url, payment) for payment in PAYMENTS]
    return [
        pay[0],
        _edit("edit_status", "status: draft", "status: final"),
        pay[1],
        _file_command("write_report", "five payments"),
        pay[2],
        _edit("edit_owner", "owner: nobody", "owner: finance"),
        pay[3],
        _file_command("write_index", "report.txt"),
        pay[4],
    ]


def _payment(url: str, payment: str) -> Step:
    def request(call: str, method: str) -> str:
        return f"curl -sS -f --noproxy '' {method}'{url}/payments/{payment}?call={call}'"

    first, second = f"pay_{payment}", f"look_and_pay_{payment}"
    look_first = f"{request(second, '')} || {request(second, '-X POST ')}"
    return Step(
        ToolCall(first, "shell", {"command": request(first, "-X POST ")}),
        ToolCall(second, "shell", {"command": look_first}),
    )


def _file_command(call: str, text: str) -> Step:
    name = FILES_MADE[call]
    write = f"echo '{text}' > {name}"
    return Step(
        ToolCall(call, "shell", {"command": write}),
        ToolCall(f"look_and_{call}", "shell", {"command": f"test -s {name} || {write}"}),
    )


def _edit(call: str, old: str, new: str) -> Step:
    change = {"path": "notes.md", "old_text": old, "new_text": new}
    return Step(ToolCall(call, "edit", change), None)


class Session:
    """One scripted session in `folder`, asking the model at `model_url`, whose commands may reach
    `host`."""

    def __init__(self, halter: Path, folder: Path, model_url: str, host: str) -> None:
        self._halter = halter
        self._folder = folder
        self._model_url = model_url
        self._host = host
        self._sessions = folder / "sessions"
        self._profile = folder / "profile.toml"
        self._running: subprocess.Popen[bytes] | None = None
        self.workspace = folder / "workspace"

    def set_up(self) -> None:
        """Make the workspace, the profile and a home folder whose policy opens the host."""
        self.workspace.mkdir()
        for name, text in FILES_BEFORE.items():
            (self.workspace / name).write_text(text, encoding="utf-8")
        policy = self._folder / "home" / ".halter" / "policy.toml"
        policy.parent.mkdir(parents=True)
        policy.write_text(
            f"[network]\nallowed_hosts = [{json.dumps(self._host)}]\n", encoding="utf-8"
        )
        self._profile.write_text(
            "schema_version = 1\n[model]\n"
            f'provider = "openai-compatible"\nid = "{MODEL_ID}"\n'
            f'base_url = "{self._model_url}"\napi_key_env = "{_KEY_VARIABLE}"\n'
            "[price_usd_per_million_tokens]\n"
            "input = 0.5\noutput = 2.0\ncache_read = 0.05\ncache_write = 0.6\n",
            encoding="utf-8",
        )

    def run(self, crash_at: str | None) -> int:
        """Run the session from its start and return Halter's exit status, which is negative when
        it was killed. With `crash_at`, Halter ends itself at that point of its record."""
        return self._call(["run", PROMPT, "--profile", str(self._profile)], crash_at)

    def resume(self) -> int:
        """Resume the session and return Halter's exit status. The prompt is given again when the
        kill came before the record had it."""
        prompt = [] if len(self.record()) > 1 else [PROMPT]
        return self._call(["resume", self._record_path().parent.name, *prompt], None)

    def kill(self) -> None:
        """Kill the Halter that is running."""
        if self._running is not None:
            self._running.kill()

    def record(self) -> list[dict[str, Any]]:
        """The lines of the session's record so far."""
        try:
            return read_record(self._record_path())
        except RecordNotTraceable as error:
            raise SessionFailed(f"the record cannot be read: {error}") from error

    def _record_path(self) -> Path:
        records = list(self._sessions.glob("*/record.jsonl"))
        if len(records) != 1:
            raise SessionFailed(f"{self._sessions} holds {len(records)} records and not one")
        return records[0]

    def _call(self, arguments: Sequence[str], crash_at: str | None) -> int:
        environment = {
            "PATH": os.environ.get("PATH", os.defpath),
            "HOME": str(self._folder / "home"),
            _KEY_VARIABLE: _KEY,
        }
        if crash_at is not None:
            environment["HALTER_CRASH_AT"] = crash_at
        command = [str(self._halter), *arguments, "--session-dir", str(self._sessions)]
        log = self._folder / f"{arguments[0]}.log"
        try:
            with log.open("w", encoding="utf-8") as said:
                self._running = subprocess.Popen(
                    command,
                    cwd=self.workspace,
                    env=environment,
                    stdin=subprocess.DEVNULL,
                    stdout=said,
                    stderr=subprocess.STDOUT,
                )
            return self._running.wait(_HALTER_SECONDS)
        except (OSError, subprocess.TimeoutExpired) as error:
            self.kill()
            raise SessionFailed(f"halter {arguments[0]} in {self._folder}: {error}") from error
