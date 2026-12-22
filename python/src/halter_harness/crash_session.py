"""The scripted session that is killed for the crash table: its steps, and running and resuming it
with the real Halter binary in a folder of its own.

It makes five payments at a service on this machine, two edits and two commands that change files.
"""

from pathlib import Path
from typing import Any

from halter_harness.halter_session import HalterProgram, SessionFailed, write_profile
from halter_harness.scripted_model import Step, ToolCall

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
# How long one run of Halter may take. A session takes about two seconds.
_HALTER_SECONDS = 120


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
        self._profile = folder / "profile.toml"
        self._model_url = model_url
        self._host = host
        self.workspace = folder / "workspace"
        self._program = HalterProgram(halter, folder, self.workspace, _HALTER_SECONDS)

    def set_up(self) -> None:
        """Make the workspace, the profile and a home folder whose policy opens the host."""
        self.workspace.mkdir()
        for name, text in FILES_BEFORE.items():
            (self.workspace / name).write_text(text, encoding="utf-8")
        self._program.open_host(self._host)
        write_profile(self._profile, self._model_url)

    def run(self, crash_at: str | None) -> int:
        """Run the session from its start and return Halter's exit status, which is negative when
        it was killed. With `crash_at`, Halter ends itself at that point of its record."""
        arguments = ["run", PROMPT, "--profile", str(self._profile)]
        return self._program.call(arguments, "run.log", crash_at)

    def resume(self) -> int:
        """Resume the session and return Halter's exit status. The prompt is given again when the
        kill came before the record had it."""
        prompt = [] if len(self.record()) > 1 else [PROMPT]
        return self._program.call(["resume", self._only_session().name, *prompt], "resume.log")

    def kill(self) -> None:
        """Kill the Halter that is running."""
        self._program.kill()

    def record(self) -> list[dict[str, Any]]:
        """The lines of the session's record so far."""
        return self._program.record(self._only_session())

    def _only_session(self) -> Path:
        sessions = [path.parent for path in self._program.sessions.glob("*/record.jsonl")]
        if len(sessions) != 1:
            raise SessionFailed(
                f"{self._program.sessions} holds {len(sessions)} records and not one"
            )
        return sessions[0]
