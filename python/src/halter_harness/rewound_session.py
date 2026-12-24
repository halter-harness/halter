"""Runs the rewind table's scripted session with the real Halter binary, with a user and a second
session around it, and reads from its record how long calls waited for their snapshots.
"""

import itertools
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import datetime
from enum import StrEnum
from itertools import pairwise
from pathlib import Path
from typing import Any

from halter_harness.background_copy import CheckpointStore
from halter_harness.halter_session import HalterProgram, SessionFailed, write_profile
from halter_harness.made_up_workspace import make_workspace
from halter_harness.payment_service import Arrival, PaymentService
from halter_harness.rewind_script import (
    KILLED_DURING,
    OTHER_SESSION_DURING,
    USER_EDITS_DURING,
    edit_after_kill,
    edit_between_prompts,
    edit_during_command,
    many_files,
    other_session,
    prompts,
)
from halter_harness.scripted_model import ScriptedModel

# How long one run of Halter may take. The first copy of the largest workspace takes minutes.
_HALTER_SECONDS = 1800
# Halter's exit status when it waits for an answer to a question about a command.
_WAITS_FOR_AN_ANSWER = 5


class Session(StrEnum):
    """When the session runs its first command."""

    # Once Halter has copied the whole workspace. Later runs of Halter don't wait for theirs.
    WHOLE = "whole"
    # At once, while Halter copies it.
    EARLY = "early"


@dataclass(frozen=True)
class Waits:
    """The seconds that calls waited for their snapshots, in order: the session's first call, the
    first one after each resume, and the others before they start and after they end."""

    first: float
    after_resume: tuple[float, ...]
    before: tuple[float, ...]
    after: tuple[float, ...]


class RewoundSession:
    """The session of the table in `folder`, with the user and the second session around it.

    `copy_seconds` is the time from Halter's start until the workspace was copied, in a session
    that waits for it, and `files_copied` how many files the copy held as each run of Halter ended.
    """

    def __init__(self, halter: Path, folder: Path, files: int, kind: Session) -> None:
        self._folder = folder
        self.workspace = folder / "workspace"
        make_workspace(self.workspace, files)
        self._first = HalterProgram(halter, folder, self.workspace, _HALTER_SECONDS)
        self._second = HalterProgram(halter, folder, self.workspace, _HALTER_SECONDS)
        self._session = Path()
        self._second_status: int | None = None
        self._kind = kind
        self.store = CheckpointStore(self._first.home)
        self.copy_seconds: float | None = None
        self.files_copied: list[int] = []

    def work(self) -> None:
        """Run the four prompts, with everything that happens around them."""
        with (
            PaymentService(self._folder / "ledger.jsonl", self._on_arrival) as service,
            ScriptedModel([], self._once_copied()) as model,
            ScriptedModel(other_session()) as other_model,
        ):
            self._first.open_host(service.host)
            write_profile(self._folder / "profile.toml", model.base_url)
            write_profile(self._folder / "other-profile.toml", other_model.base_url)
            first, second, third, last = prompts(service.url)
            model.steps = first
            self._start("run-1", "profile.toml")
            edit_between_prompts(self.workspace)
            model.steps = [*first, *second]
            self._resume("run-2", "Go on with the second part.")
            model.steps = [*first, *second, *third]
            self._resume("run-3", "Go on with the third part.")
            model.steps = [*first, *second, *third, *last]
            killed = ["resume", self._session.name, "Go on with the last part."]
            if self._call("run-4", killed) >= 0:
                raise SessionFailed(f"Halter was not killed: see {self._folder}/run-4.log")
            edit_after_kill(self.workspace)
            self._resume("run-5")
            if model.problems + other_model.problems:
                raise SessionFailed(f"the models said {model.problems + other_model.problems}")
        if self._second_status != 0:
            raise SessionFailed(f"the second session failed: see {self._folder}/other.log")
        self._check_the_record()

    def write_many_files(self) -> None:
        """Start a session whose one command writes many files at once, which the rewinds after it
        are then for."""
        with ScriptedModel(many_files(), self._once_copied()) as model:
            write_profile(self._folder / "last-profile.toml", model.base_url)
            self._start("many-files", "last-profile.toml")
        self._check_the_record()

    def rewind(self, target: int, log: str) -> tuple[dict[str, Any], float]:
        """Rewind to the line `target`. Returns the receipt and how many seconds it took."""
        started = time.monotonic()
        status = self._first.call(["rewind", self._session.name, "--to", str(target)], log)
        seconds = time.monotonic() - started
        self._must(status, log)
        return self.record()[-1]["receipt"], seconds

    def record(self) -> list[dict[str, Any]]:
        """The lines of the session's record so far."""
        return self._first.record(self._session)

    def _once_copied(self) -> Callable[[], bool]:
        """What tells the model that it may reply: when the workspace is copied, or at once in a
        session that doesn't wait for that."""
        if self._kind is Session.EARLY:
            return lambda: True
        earlier = self.store.copies()
        started = time.monotonic()
        is_copied = False

        def may_reply() -> bool:
            nonlocal is_copied
            if not is_copied:
                copies = self.store.copies().items()
                is_copied = any(
                    name not in earlier and self.store.is_whole(copy) for name, copy in copies
                )
                if is_copied and self.copy_seconds is None:
                    self.copy_seconds = time.monotonic() - started
            return is_copied

        return may_reply

    def _check_the_record(self) -> None:
        record = self.record()
        if failed := failed_calls(record):
            raise SessionFailed(f"these calls failed: {failed}")
        if failed := [line for line in record if line["type"] == "checkpoint_failed"]:
            raise SessionFailed(f"a snapshot failed: {failed[0]}")

    def _on_arrival(self, arrival: Arrival) -> None:
        match arrival.call:
            case call if call == USER_EDITS_DURING:
                edit_during_command(self.workspace)
            case call if call == OTHER_SESSION_DURING:
                self._second_status = self._second.call(
                    self._run_arguments("other-profile.toml"), "other.log"
                )
            case call if call == KILLED_DURING:
                self._first.kill()
            case _:
                return

    def _run_arguments(self, profile: str) -> list[str]:
        return ["run", "Change the files.", "--profile", str(self._folder / profile)]

    def _start(self, name: str, profile: str) -> None:
        earlier = set(self._first.sessions.glob("*"))
        status = self._run_halter(name, self._run_arguments(profile))
        if status not in (0, _WAITS_FOR_AN_ANSWER):
            self._must(status, f"{name}.log")
        [self._session] = set(self._first.sessions.iterdir()) - earlier
        self._must(self._answer(name, status), f"{name}.log")

    def _resume(self, name: str, *prompt: str) -> None:
        self._must(self._call(name, ["resume", self._session.name, *prompt]), f"{name}.log")

    def _call(self, name: str, arguments: Sequence[str]) -> int:
        return self._answer(name, self._run_halter(name, arguments))

    def _answer(self, name: str, status: int) -> int:
        """Allow every command that Halter asks about, since the script means each of them, and
        return the exit status it ends with then."""
        for number in itertools.count(1):
            if status != _WAITS_FOR_AN_ANSWER:
                break
            asked = [line for line in self.record() if line["type"] == "approval_requested"]
            allow = ["resume", self._session.name, "--allow", asked[-1]["call_id"]]
            status = self._run_halter(f"{name}-answer-{number}", allow)
        return status

    def _run_halter(self, name: str, arguments: Sequence[str]) -> int:
        earlier = self.store.copies()
        status = self._first.call(arguments, f"{name}.log")
        copies = self.store.copies().items()
        changed = [copy for name, copy in copies if earlier.get(name) != copy]
        self.files_copied.append(max(map(self.store.files_in, changed), default=0))
        return status

    def _must(self, status: int, log: str) -> None:
        if status != 0:
            raise SessionFailed(f"halter exits with {status}: see {self._folder / log}")


def failed_calls(record: Sequence[Mapping[str, Any]]) -> list[str]:
    """The ids of the calls that ended badly. One cut off by a kill has no known end."""
    ended = [line for line in record if line["type"] == "tool_call_finished"]
    return [
        line["call_id"]
        for line in ended
        if line["status"] != "unknown"
        and (line["status"] != "completed" or line["exit_code"] not in (None, 0))
    ]


def snapshot_waits(record: Sequence[Mapping[str, Any]]) -> Waits:
    """The seconds that the calls in `record` waited for their snapshots.

    A call waits before it starts, which is the time since the line before it, and after it ends,
    which is the time between its two lines less what the call itself took. Next to nothing else
    happens in either. The first call of each run of Halter also waits for what the run began with,
    so it is kept apart. A call that was cut off has no wait after it.
    """
    first: float | None = None
    after_resume: list[float] = []
    before: list[float] = []
    after: list[float] = []
    is_first_of_run = True
    for previous, line in pairwise(record):
        waited = _at(line) - _at(previous)
        if line["type"] == "session_resumed":
            is_first_of_run = True
        elif line["type"] == "tool_call_started":
            if first is None:
                first = waited
            else:
                (after_resume if is_first_of_run else before).append(waited)
            is_first_of_run = False
        elif line["type"] == "tool_call_finished" and line["status"] != "unknown":
            after.append(waited - line["duration_ms"] / 1000)
    if first is None:
        raise SessionFailed("the session made no call")
    return Waits(first, tuple(after_resume), tuple(before), tuple(after))


def _at(line: Mapping[str, Any]) -> float:
    return datetime.fromisoformat(line["ts"]).timestamp()
