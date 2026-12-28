"""Saves a try's work at the moment the model first says it is done, so one try gets two grades."""

import asyncio
import contextlib
import json
import os
import re
import stat
from collections.abc import Awaitable, Callable, Coroutine
from dataclasses import dataclass
from pathlib import Path
from typing import Any, BinaryIO

from harbor.environments.base import BaseEnvironment

from halter_harness.kept_work import LOGS, KeptAs, NotSaved, WorkKeeper, run_in

# Where the metadata in a trial's result tells how the saving went.
SAVED = "first_done"

# Halter's commands by their start in a record, and what `grep -c` prints for a helper's record.
COMMAND_STARTED = '"type":"tool_call_started"'
HELPERS_COMMANDS = re.compile(r"/helpers/(\d{1,9})/record\.jsonl:(\d{1,9})$", re.MULTILINE)

LOOK_AGAIN_SECONDS = 0.1

# How a reply that arrived whole ends, by Halter's names.
WHOLE = ("end_turn", "tool_use")

# The guards that tell the model that its last reply was no answer, so Halter goes on.
NO_ANSWER = ("empty_reply", "typed_call")

MOST_RECORD_BYTES = 1_000_000_000

# How many characters of a failed command's output are kept.
MOST_DETAIL = 2000

SUBFOLDER = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW


@dataclass(frozen=True)
class Saved:
    """How the saving went.

    The model's commands can change every file the saver leaves with the logs, so this is kept
    where they can't reach. `first` and `end` are the digests of the two kept states, the first
    taken while Halter stood still.
    """

    kept_as: KeptAs
    done_seq: int | None
    first: str | None
    end: str | None
    problem: str | None
    detail: str


async def look_again_soon() -> None:
    """Wait a moment before the record is read again."""
    await asyncio.sleep(LOOK_AGAIN_SECONDS)


def open_record(logs_dir: Path) -> BinaryIO | None:
    """Open the record of the one session among a trial's logs, or None while there is none.

    The model's commands can change the logs at any time, so nothing is checked by its name and
    opened later: each step opens from the one before it and follows no link. Raises OSError for a
    link or a folder that can't be read, and `NotSaved` for a record that is no plain file.
    """
    opened = [os.open(logs_dir, os.O_RDONLY | os.O_DIRECTORY)]
    try:
        opened.append(os.open("halter", SUBFOLDER, dir_fd=opened[-1]))
        for session in sorted(os.listdir(opened[-1]))[:1]:
            opened.append(os.open(session, SUBFOLDER, dir_fd=opened[-1]))
            # A pipe opened without O_NONBLOCK would wait for a writer.
            flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
            record = os.fdopen(os.open("record.jsonl", flags, dir_fd=opened[-1]), "rb")
            if stat.S_ISREG(os.fstat(record.fileno()).st_mode):
                return record
            record.close()
            raise NotSaved("the record is not a plain file")
        return None
    except FileNotFoundError:
        return None
    finally:
        for descriptor in opened:
            os.close(descriptor)


class GrowingRecord:
    """Reads a record that Halter is still writing, each line once, up to the first "done"."""

    def __init__(self, logs_dir: Path) -> None:
        """Read the one session that will appear among a trial's logs."""
        self._logs_dir = logs_dir
        self._file: BinaryIO | None = None
        self._bytes_read = 0
        self._torn = b""
        self._ran_a_call_later = False
        self._may_be_done: int | None = None
        self.done_seq: int | None = None
        """The number of the first whole reply without a tool call, once there is one.

        It counts once the line after it is there, which tells whether Halter took it for an answer.
        """
        self.started_a_job = False
        """Whether a background job ever started. It can go on after the first "done"."""
        self.later_helpers: set[int] = set()
        """The helpers that started after it. Their commands are in records of their own."""

    @property
    def found(self) -> bool:
        """Whether there was a record to read."""
        return self._file is not None

    @property
    def went_on(self) -> bool:
        """Whether a call started after the first "done", or may have: its line is half written."""
        return self._ran_a_call_later or self._torn != b""

    def read_on(self, up_to: int = MOST_RECORD_BYTES) -> None:
        """Take in the lines written since the last reading, as far as the first `up_to` bytes.

        Raises `NotSaved` or OSError for a record that can't be read, and `NotSaved` for one that
        holds a line Halter did not write. What the line says is never in the error.
        """
        if self._file is None:
            self._file = open_record(self._logs_dir)
        if self._file is None:
            return
        new = self._file.read(max(0, up_to - self._bytes_read))
        self._bytes_read += len(new)
        *lines, self._torn = (self._torn + new).split(b"\n")
        try:
            for line in lines:
                self._take(json.loads(line))
        except (ValueError, KeyError, TypeError) as error:
            kind = type(error).__name__
            raise NotSaved(f"the record holds a line Halter did not write: {kind}") from None

    def close(self) -> None:
        """Let go of the record."""
        if self._file is not None:
            self._file.close()

    def _take(self, line: dict[str, Any]) -> None:
        self.started_a_job |= line["type"] == "job_started"
        if self._may_be_done is not None:
            if not _says_no_answer(line):
                self.done_seq = self._may_be_done
            self._may_be_done = None
        if self.done_seq is not None:
            self._ran_a_call_later |= line["type"] == "tool_call_started"
            if line["type"] == "helper_started":
                self.later_helpers.add(int(line["helper"]))
        elif line["type"] == "assistant_message" and line["stop"] in WHOLE:
            if all(block["type"] == "text" for block in line["blocks"]):
                self._may_be_done = int(line["seq"])


def _says_no_answer(line: dict[str, Any]) -> bool:
    if line["type"] == "prompt_ended":
        return line.get("reason") == "no_usable_reply"
    return line["type"] == "guard_message" and line["guard"] in NO_ANSWER


class FirstDoneSaver:
    """Watches a running Halter's record and keeps the work as it is at the first "done".

    Halter is stopped with SIGSTOP while the work is kept, so nothing the model asks for next
    can be in it. A state kept too late shows in the record and is not used. A save that fails
    never fails the try: `save_end` tells what went wrong, and the try has no first grade.
    """

    def __init__(
        self,
        environment: BaseEnvironment,
        logs_dir: Path,
        pid_file: str,
        keeper: WorkKeeper,
        pause: Callable[[], Awaitable[None]] = look_again_soon,
    ) -> None:
        """Save what happens in `environment`, whose `/logs/agent` is `logs_dir` on this machine."""
        self._environment = environment
        self._logs_dir = logs_dir
        self._pid_file = pid_file
        self._keeper = keeper
        self._pause = pause
        self._record = GrowingRecord(logs_dir)
        self._first: str | None = None
        self._end: str | None = None
        self._problem: NotSaved | None = None

    async def prepare(self) -> None:
        """Get ready to keep the work.

        Fails before the run if that can't work, or if the record can't be read while Halter runs.
        """
        if not self._environment.is_path_mounted(LOGS, self._logs_dir):
            raise NotSaved(f"{LOGS} is not on this machine during the run: turn on auto_mounting")
        await self._keeper.prepare()

    async def beside[Result](self, run: Coroutine[Any, Any, Result]) -> Result:
        """Await `run`, which runs Halter, and save the work at the first "done".

        Returns or raises what `run` does. When `run` raises or is cancelled the watching stops,
        and Halter is never left stopped. `save_end` comes after this either way.
        """
        run_is_over = asyncio.Event()
        watching = asyncio.create_task(self._watch(run_is_over))
        try:
            result = await run
        except BaseException:
            watching.cancel()
            await asyncio.wait([watching])
            raise
        run_is_over.set()
        await watching
        return result

    async def save_end(self) -> Saved:
        """Save the work as the run left it, and tell how the saving went.

        Call it once Halter has ended or was stopped. A try that its time limit cut off is graded
        too, so it needs both states like any other.
        """
        try:
            if self._problem is None:
                await self._save_end()
        except (NotSaved, OSError) as error:
            self._problem = _as_not_saved(error)
        finally:
            self._record.close()
        return Saved(
            kept_as=self._keeper.kept_as,
            done_seq=self._record.done_seq,
            first=self._first,
            end=self._end,
            problem=self._problem.problem if self._problem else None,
            detail=self._problem.detail[:MOST_DETAIL] if self._problem else "",
        )

    async def _watch(self, run_is_over: asyncio.Event) -> None:
        try:
            if await self._comes_to_first_done(run_is_over):
                self._first = await self._save_first()
        except (NotSaved, OSError) as error:
            self._problem = _as_not_saved(error)

    async def _save_end(self) -> None:
        if self._first is None:
            # A run that was cut off can hold lines the watching had not come to.
            self._record.read_on()
            if self._record.done_seq is not None:
                raise NotSaved("the run was cut off before the work was saved")
        if not self._record.found:
            raise NotSaved("no record of the run could be read")
        self._end = await self._keeper.keep_end(self._first if self._nothing_ran_since() else None)

    def _nothing_ran_since(self) -> bool:
        try:
            self._record.read_on()
        except (NotSaved, OSError):
            return False
        record = self._record
        ran = record.went_on or record.later_helpers or record.started_a_job
        return self._first is not None and not ran

    async def _comes_to_first_done(self, run_is_over: asyncio.Event) -> bool:
        while True:
            # Asked before the reading, so the last reading sees the whole record.
            was_over = run_is_over.is_set()
            self._record.read_on()
            if self._record.done_seq is not None or was_over:
                return self._record.done_seq is not None
            await self._pause()

    async def _save_first(self) -> str:
        """Keep the first state and return its digest."""
        # A Halter that has ended by now can't be stopped and changes nothing more. The record's
        # size and its helpers' commands are taken while it stands still, since the next command may
        # start before this one's output is back.
        go_on = f"kill -CONT $(cat {self._pid_file}) 2>/dev/null; true"
        try:
            kept = await self._keeper.keep_first(
                before=f"kill -STOP $(cat {self._pid_file}) 2>/dev/null",
                after=f"grep -c '{COMMAND_STARTED}' {LOGS}/halter/*/helpers/*/record.jsonl "
                f"/dev/null 2>/dev/null; cat {LOGS}/halter/*/record.jsonl | wc -c; {go_on}",
            )
        except BaseException:
            # A command given up on from here may still be at its work in the container.
            with contextlib.suppress(NotSaved):
                await run_in(self._environment, go_on)
            raise
        try:
            size = int(kept.told.split()[-1])
        except (ValueError, IndexError):
            raise NotSaved("the record's size at the save is not known", kept.told) from None
        self._record.read_on(up_to=size)
        commands = {int(helper): int(n) for helper, n in HELPERS_COMMANDS.findall(kept.told)}
        if self._record.went_on or any(commands.get(n) for n in self._record.later_helpers):
            raise NotSaved("the model's next command had started before the work was saved")
        return kept.digest


def _as_not_saved(error: NotSaved | OSError) -> NotSaved:
    if isinstance(error, NotSaved):
        return error
    # The error's own text holds a path, and the model can name folders among the logs.
    return NotSaved(f"the logs can't be read: {error.strerror}", str(error))
