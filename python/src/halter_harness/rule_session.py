"""Plays one session of twelve prompts at Halter's own screen, some of them typed while it works.

The session's record says when a prompt has ended or a call has started, so nothing on the screen
is read. What the screen showed is kept beside the record.
"""

import contextlib
import fcntl
import json
import os
import shutil
import struct
import subprocess
import termios
import threading
import time
import tomllib
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

# The files whose text is kept after each prompt.
KEPT = ("api/*.py", "shop/*.py", "CHANGES.txt")
_ROWS_AND_COLUMNS = (40, 120)
_LOOK_AGAIN_SECONDS = 0.5
_PROMPT_SECONDS = 1800
_START_SECONDS = 60
# A no that Halter didn't take is given again after this many looks. One that came twice would stand
# in the box in front of the next message.
_LOOKS_FOR_A_NO = 20
# What Halter writes once it reads the keys, since it asks for pasted text to be marked.
_READS_KEYS = b"\x1b[?2004h"
# Says no to a question of Halter's.
_NO = b"n"
# Empties the box and quits.
_QUIT = b"\x03\x04"


class SessionLost(Exception):
    """The session did not get through all of its prompts."""


@dataclass(frozen=True)
class Prompt:
    """One prompt, and what the user adds once its first command has started, if anything."""

    ticket: str
    text: str
    new_names: list[str]
    meanwhile: str | None


def read_prompts(session: Path) -> list[Prompt]:
    """The prompts of a session's file, in order."""
    return [
        Prompt(one["ticket"], one["text"], one.get("new_names", []), one.get("meanwhile"))
        for one in tomllib.loads(session.read_text())["prompts"]
    ]


class Screen:
    """Halter running in a terminal of its own, which keeps what it shows in `log`."""

    def __init__(self, command: list[str], folder: Path, env: dict[str, str], log: Path) -> None:
        self._keys, inside = os.openpty()
        self.log = log
        size = struct.pack("HHHH", *_ROWS_AND_COLUMNS, 0, 0)
        fcntl.ioctl(inside, termios.TIOCSWINSZ, size)
        try:
            self.process = subprocess.Popen(
                command,
                cwd=folder,
                env=env,
                stdin=inside,
                stdout=inside,
                stderr=inside,
                start_new_session=True,
            )
        finally:
            os.close(inside)
        self._reader = threading.Thread(target=self._keep)
        self._reader.start()

    def _keep(self) -> None:
        with self.log.open("wb", buffering=0) as shown:
            while True:
                try:
                    piece = os.read(self._keys, 65536)
                except OSError:
                    # Linux says so once the program has closed its end.
                    return
                if not piece:
                    return
                shown.write(piece)

    def reads_keys(self) -> bool:
        """Whether Halter has come so far that it takes what is typed."""
        return self.log.exists() and _READS_KEYS in self.log.read_bytes()

    def send(self, text: str) -> None:
        """Paste a message and send it."""
        os.write(self._keys, b"\x1b[200~" + text.encode() + b"\x1b[201~")
        os.write(self._keys, b"\r")

    def say_no(self) -> None:
        """Refuse what Halter asks about."""
        # On a Mac this fails once Halter has ended, which the next look finds out.
        with contextlib.suppress(OSError):
            os.write(self._keys, _NO)

    def close(self) -> None:
        """Quit Halter, or kill it when it does not, and wait for it."""
        try:
            os.write(self._keys, _QUIT)
            self.process.wait(10)
        except (OSError, subprocess.TimeoutExpired):
            self.process.kill()
            self.process.wait()
        self._reader.join()
        os.close(self._keys)


class Questions:
    """What Halter asks while a session is played, and when to say no to it."""

    def __init__(self) -> None:
        self._open: str | None = None
        self._looks = 0

    def wants_a_no(self, lines: list[dict[str, Any]]) -> bool:
        """Whether to say no now, given the record at this look.

        The record holds a question before the screen shows it, so the first no comes at the second
        look at it.
        """
        asked = [line["call_id"] for line in lines if line["type"] == "approval_requested"]
        answers = sum(line["type"] == "approval_decided" for line in lines)
        newest = asked[-1] if len(asked) > answers else None
        self._looks = self._looks + 1 if newest == self._open else 0
        self._open = newest
        return newest is not None and self._looks % _LOOKS_FOR_A_NO == 1


def play(
    command: list[str],
    env: dict[str, str],
    repository: Path,
    prompts: list[Prompt],
    folder: Path,
    pause: Callable[[float], None] = time.sleep,
) -> None:
    """Play `prompts` in a copy of `repository` at `folder/work`, with Halter's home beside it.

    A question of Halter's, such as whether a command may reach a host, gets a no, since nobody is
    there to answer it and Halter waits for an answer without end.

    `folder/files.json` holds the texts of the kept files before the first prompt and after each
    one. Raises SessionLost when a prompt ends as anything but completed or takes too long, or when
    Halter stops. Halter has ended when this returns or raises.
    """
    workspace, home = folder / "work", folder / "halter"
    shutil.copytree(repository, workspace)
    home.mkdir(exist_ok=True)
    kept = [_texts(workspace)]
    screen = Screen(command, workspace, {**env, "HALTER_HOME": str(home)}, folder / "screen.log")

    questions = Questions()

    def wait_for(what: str, is_there: Callable[[], bool], most: float = _PROMPT_SECONDS) -> None:
        for _ in range(int(most / _LOOK_AGAIN_SECONDS)):
            if is_there():
                return
            if screen.process.poll() is not None:
                raise SessionLost(f"halter ended with {screen.process.returncode}: no {what}")
            if questions.wants_a_no(lines_so_far(home)):
                screen.say_no()
            pause(_LOOK_AGAIN_SECONDS)
        raise SessionLost(f"no {what} after {most:.0f} s")

    try:
        wait_for("screen", screen.reads_keys, _START_SECONDS)
        for number, prompt in enumerate(prompts, start=1):
            screen.send(prompt.text)
            wait_for("prompt", lambda n=number: _count(home, "prompt_started") >= n)
            if prompt.meanwhile is not None:
                wait_for("call", lambda n=number: _has_called(lines_so_far(home), n))
                screen.send(prompt.meanwhile)
                wait_for("message", lambda text=prompt.meanwhile: _holds(home, text))
                if _count(home, "prompt_started") > number:
                    raise SessionLost(f"prompt {number} had ended before its second message came")
            wait_for("end", lambda n=number: _count(home, "prompt_ended") >= n)
            kept.append(_texts(workspace))
            (folder / "files.json").write_text(json.dumps(kept))
            reason = ends(lines_so_far(home))[-1]["reason"]
            if reason != "completed":
                raise SessionLost(f"prompt {number} ended as {reason}")
    finally:
        screen.close()


def lines_so_far(home: Path) -> list[dict[str, Any]]:
    """The whole lines of the one record in Halter's `home`, none while there is no record."""
    records = list((home / "sessions").glob("*/record.jsonl"))
    if not records:
        return []
    # Halter may be writing the last line, so a character in it can be cut in two.
    return [json.loads(line) for line in records[0].read_bytes().split(b"\n")[:-1]]


def ends(lines: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The lines that end a prompt."""
    return [line for line in lines if line["type"] == "prompt_ended"]


def _count(home: Path, kind: str) -> int:
    return sum(line["type"] == kind for line in lines_so_far(home))


def _has_called(lines: list[dict[str, Any]], number: int) -> bool:
    """Whether a call has started since the prompt with this number did."""
    starts = [at for at, line in enumerate(lines) if line["type"] == "prompt_started"]
    return any(line["type"] == "tool_call_started" for line in lines[starts[number - 1] :])


def _holds(home: Path, text: str) -> bool:
    """Whether the record holds a message with this text."""
    kinds = ("prompt_started", "user_message")
    return any(line["type"] in kinds and line["text"] == text for line in lines_so_far(home))


def _texts(workspace: Path) -> dict[str, str]:
    """The texts of the kept files. A link out of the workspace is left out, since it could name a
    file that the session may not read."""
    inside = workspace.resolve()
    return {
        str(path.relative_to(workspace)): path.read_text(errors="replace")
        for pattern in KEPT
        for path in sorted(workspace.glob(pattern))
        if path.resolve().is_relative_to(inside)
    }
