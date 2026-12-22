"""Runs the real Halter binary for a table: in a home folder of its own, asking a model on this
machine, and with no variable of the person who runs the table.
"""

import json
import os
import subprocess
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from halter_harness.atif_trace import RecordNotTraceable, read_record
from halter_harness.scripted_model import MODEL_ID

# The made-up key Halter sends to the scripted model.
_KEY_VARIABLE = "EXAMPLE_API_KEY"
_KEY = "example-key-not-real"


class SessionFailed(Exception):
    """Halter could not be run or left no record to read, for the reason given."""


class HalterProgram:
    """The binary `halter`, working in `workspace` with its home folder, its sessions and what it
    prints in `folder`. A run that takes longer than `seconds` is killed."""

    def __init__(self, halter: Path, folder: Path, workspace: Path, seconds: float) -> None:
        self._halter = halter
        self._folder = folder
        self._workspace = workspace
        self._seconds = seconds
        self._running: subprocess.Popen[bytes] | None = None
        self.home = folder / "home"
        self.sessions = folder / "sessions"

    def open_host(self, host: str) -> None:
        """Make the home folder, with a policy that lets commands reach `host`."""
        policy = self.home / ".halter" / "policy.toml"
        policy.parent.mkdir(parents=True)
        policy.write_text(f"[network]\nallowed_hosts = [{json.dumps(host)}]\n", encoding="utf-8")

    def call(self, arguments: Sequence[str], log: str, crash_at: str | None = None) -> int:
        """Run Halter with `arguments` and return its exit status, which is negative when it was
        killed. What it prints goes to `log` in the folder. With `crash_at`, Halter ends itself at
        that point of its record."""
        environment = {
            "PATH": os.environ.get("PATH", os.defpath),
            "HOME": str(self.home),
            _KEY_VARIABLE: _KEY,
        }
        if crash_at is not None:
            environment["HALTER_CRASH_AT"] = crash_at
        command = [str(self._halter), *arguments, "--session-dir", str(self.sessions)]
        try:
            with (self._folder / log).open("w", encoding="utf-8") as said:
                self._running = subprocess.Popen(
                    command,
                    cwd=self._workspace,
                    env=environment,
                    stdin=subprocess.DEVNULL,
                    stdout=said,
                    stderr=subprocess.STDOUT,
                )
            return self._running.wait(self._seconds)
        except (OSError, subprocess.TimeoutExpired) as error:
            self.kill()
            raise SessionFailed(f"halter {arguments[0]} in {self._folder}: {error}") from error

    def kill(self) -> None:
        """Kill the Halter that is running."""
        if self._running is not None:
            self._running.kill()

    def record(self, session: Path) -> list[dict[str, Any]]:
        """The lines so far of the record in the session's folder `session`."""
        try:
            return read_record(session / "record.jsonl")
        except RecordNotTraceable as error:
            raise SessionFailed(f"the record cannot be read: {error}") from error


def write_profile(path: Path, model_url: str) -> None:
    """Write a profile that asks the scripted model at `model_url`."""
    path.write_text(
        "schema_version = 1\n[model]\n"
        f'provider = "openai-compatible"\nid = "{MODEL_ID}"\n'
        f'base_url = "{model_url}"\napi_key_env = "{_KEY_VARIABLE}"\n'
        "[price_usd_per_million_tokens]\n"
        "input = 0.5\noutput = 2.0\ncache_read = 0.05\ncache_write = 0.6\n",
        encoding="utf-8",
    )
