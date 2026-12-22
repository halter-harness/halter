"""How each harness in the comparison takes the files of a session back to before its first prompt,
and undoes that.
"""

import sys
from collections.abc import Callable
from typing import Any, Protocol

from halter_harness.harness_commands import Place, SaidNothing, events, read_session

# Runs a command of the session to its end and gives what it printed. The first argument is what a
# failure calls it.
type Run = Callable[[str, list[str]], str]


class Rewind(Protocol):
    """The rewind of one harness, for one session.

    The session has to run with `environment` on top of the harness's own. `said` is what the
    command of the first prompt printed. `rewind` and `undo` give what the harness tells the user,
    and `undo` gives None when the harness has no way to undo a rewind. Both raise SaidNothing when
    the session or its first prompt can't be found, and pass on what `run` raises.
    """

    environment: dict[str, str]

    def rewind(self, run: Run, said: str) -> str: ...

    def undo(self, run: Run, said: str) -> str | None: ...


class ClaudeCodeRewind:
    """`claude --rewind-files`, which takes the id of a prompt."""

    environment = {"CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING": "true"}

    def __init__(self, place: Place) -> None:
        self._place = place

    def rewind(self, run: Run, said: str) -> str:
        session = _found(said, "session_id", "Claude Code")
        first = self._first_prompt(session)
        command = [self._place.program, "-p", "--resume", session, "--rewind-files", first]
        return run("rewind", command)

    def undo(self, run: Run, said: str) -> str | None:
        return None

    def _first_prompt(self, session: str) -> str:
        for transcript in (self._place.home / ".claude" / "projects").glob(f"*/{session}.jsonl"):
            for line in events(transcript.read_text(encoding="utf-8")):
                if line.get("type") == "user":
                    return line["uuid"]
        raise SaidNothing("Claude Code kept no prompt of the session")


class OpenCodeRewind:
    """The revert calls of OpenCode's own server, which `opencode_revert` makes."""

    environment: dict[str, str] = {}

    def __init__(self, place: Place) -> None:
        self._program = place.program

    def rewind(self, run: Run, said: str) -> str:
        return run("rewind", self._command("revert", said))

    def undo(self, run: Run, said: str) -> str | None:
        return run("undo", self._command("unrevert", said))

    def _command(self, call: str, said: str) -> list[str]:
        session = _found(said, "sessionID", "OpenCode")
        return [
            sys.executable,
            # The folder it runs in holds what the model wrote, so nothing is imported from there.
            "-P",
            "-m",
            "halter_harness.opencode_revert",
            self._program,
            session,
            call,
        ]


class HalterRewind:
    """`halter rewind`, which takes a line of the record. The line a rewind left undoes it."""

    environment: dict[str, str] = {}

    def __init__(self, place: Place) -> None:
        self._place = place

    def rewind(self, run: Run, said: str) -> str:
        return run("rewind", self._command("prompt_started"))

    def undo(self, run: Run, said: str) -> str | None:
        return run("undo", self._command("rewind_started"))

    def _command(self, before: str) -> list[str]:
        """The rewind to the line that the first line of the type `before` follows."""
        session, record = read_session(self._place.home)
        for line in record:
            if line["type"] == before:
                return [self._place.program, "rewind", session, "--to", str(line["parent"])]
        raise SaidNothing(f"Halter's record has no {before} line")


REWINDS: dict[str, Callable[[Place], Rewind]] = {
    "claude-code": ClaudeCodeRewind,
    "opencode": OpenCodeRewind,
    "halter": HalterRewind,
}


def _found(said: str, key: str, harness: str) -> str:
    """The session's id, which the harness printed under `key`."""
    event: dict[str, Any]
    for event in events(said):
        if isinstance(event.get(key), str):
            return event[key]
    raise SaidNothing(f"{harness} printed no session")
