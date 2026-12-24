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

# The trial's logs in the container.
LOGS = "/logs/agent"

# Beside Halter's own logs, so Harbor keeps them with the trial.
FOLDER = "first-done"
FIRST_PATCH = "first.patch"
END_PATCH = "end.patch"

# Where the metadata in a trial's result tells how the saving went.
SAVED = "first_done"

# How `sha256sum` and then `wc -c` end the output of the command that saves the first patch.
TOLD_BY_A_SAVE = re.compile(r"([0-9a-f]{64})\s+-\s+(\d+)\s*$")

# Where a DeepSWE task keeps its repository. Its own hook takes the patch it grades from here.
REPOSITORY = "/app"
GIT = f"git -c safe.directory={REPOSITORY} -C {REPOSITORY}"

# How long one command of the saver may take before the save counts as failed. Halter stands still
# for as long, and at the end of a run the try's own time limit still counts.
COMMAND_SECONDS = 30

LOOK_AGAIN_SECONDS = 0.1

# How a reply that arrived whole ends, by Halter's names.
WHOLE = ("end_turn", "tool_use")

MOST_RECORD_BYTES = 1_000_000_000

# How many characters of a failed command's output are kept.
MOST_DETAIL = 2000

SUBFOLDER = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW


class NotSaved(Exception):
    """The work at the first "done" could not be saved as it stood.

    `problem` is in this file's own words, so it can be published. `detail` can hold what a program
    in the sandbox printed, which the model may have chosen.
    """

    def __init__(self, problem: str, detail: str = "") -> None:
        """Say what went wrong."""
        super().__init__(f"{problem}: {detail}" if detail else problem)
        self.problem = problem
        self.detail = detail


@dataclass(frozen=True)
class Saved:
    """How the saving went.

    The model's commands can change every file the saver leaves with the logs, so this is kept
    where they can't reach. It holds the first patch's digest, taken while Halter stood still.
    """

    done_seq: int | None
    first_sha256: str | None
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
        self.done_seq: int | None = None
        """The number of the first whole reply without a tool call, once there is one."""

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
        if self.done_seq is not None:
            self._ran_a_call_later |= line["type"] == "tool_call_started"
        elif line["type"] == "assistant_message" and line["stop"] in WHOLE:
            if all(block["type"] == "text" for block in line["blocks"]):
                self.done_seq = int(line["seq"])


class FirstDoneSaver:
    """Watches a running Halter's record and saves the patch a DeepSWE grader would take.

    Halter is stopped with SIGSTOP while the patch is taken, so nothing the model asks for next
    can be in it. A patch taken too late shows in the record and is not used. A save that fails
    never fails the try: `save_end` tells what went wrong, and the try has no first grade.
    """

    def __init__(
        self,
        environment: BaseEnvironment,
        logs_dir: Path,
        pid_file: str,
        pause: Callable[[], Awaitable[None]] = look_again_soon,
    ) -> None:
        """Save what happens in `environment`, whose `/logs/agent` is `logs_dir` on this machine."""
        self._environment = environment
        self._logs_dir = logs_dir
        self._pid_file = pid_file
        self._pause = pause
        self._record = GrowingRecord(logs_dir)
        self._base = ""
        self._first_sha256: str | None = None
        self._problem: NotSaved | None = None

    async def prepare(self) -> None:
        """Note the commit the task starts from.

        Fails before the run if there is none, or if the record can't be read while Halter runs.
        """
        if not self._environment.is_path_mounted(LOGS, self._logs_dir):
            raise NotSaved(f"{LOGS} is not on this machine during the run: turn on auto_mounting")
        (self._logs_dir / FOLDER).mkdir()
        base = await self._execute(f"{GIT} rev-parse --verify HEAD")
        self._base = base.strip().splitlines()[-1]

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
            done_seq=self._record.done_seq,
            first_sha256=self._first_sha256,
            problem=self._problem.problem if self._problem else None,
            detail=self._problem.detail[:MOST_DETAIL] if self._problem else "",
        )

    async def _watch(self, run_is_over: asyncio.Event) -> None:
        try:
            if await self._comes_to_first_done(run_is_over):
                self._first_sha256 = await self._save_first()
        except (NotSaved, OSError) as error:
            self._problem = _as_not_saved(error)

    async def _save_end(self) -> None:
        if self._first_sha256 is None:
            # A run that was cut off can hold lines the watching had not come to.
            self._record.read_on()
            if self._record.done_seq is not None:
                raise NotSaved("the run was cut off before the work was saved")
        if not self._record.found:
            raise NotSaved("no record of the run could be read")
        await self._execute(self._patch_command(END_PATCH))

    async def _comes_to_first_done(self, run_is_over: asyncio.Event) -> bool:
        while True:
            # Asked before the reading, so the last reading sees the whole record.
            was_over = run_is_over.is_set()
            self._record.read_on()
            if self._record.done_seq is not None or was_over:
                return self._record.done_seq is not None
            await self._pause()

    async def _save_first(self) -> str:
        """Save the first patch and return its digest."""
        # One command, so Halter goes on even when nobody here is left to say so. A Halter that has
        # ended by now can't be stopped and changes nothing more. The patch's digest and the
        # record's size are taken while it stands still, since the next command may start, and
        # change both, before this one's output is back.
        go_on = f"kill -CONT $(cat {self._pid_file}) 2>/dev/null"
        try:
            told = await self._execute(
                f"kill -STOP $(cat {self._pid_file}) 2>/dev/null; "
                f"{self._patch_command(FIRST_PATCH)}; status=$?; "
                f"sha256sum < {LOGS}/{FOLDER}/{FIRST_PATCH}; "
                f"cat {LOGS}/halter/*/record.jsonl | wc -c; "
                f"{go_on}; exit $status"
            )
        except BaseException:
            # A command given up on from here may still be at its patch in the container.
            with contextlib.suppress(NotSaved):
                await self._execute(f"{go_on}; true")
            raise
        found = TOLD_BY_A_SAVE.search(told)
        if found is None:
            raise NotSaved("the patch's digest and the record's size are not known", told)
        self._record.read_on(up_to=int(found[2]))
        if self._record.went_on:
            raise NotSaved("the model's next command had started before the work was saved")
        return found[1]

    def _patch_command(self, name: str) -> str:
        # What the task's own hook runs, so the same work gives the same bytes.
        path = f"{LOGS}/{FOLDER}/{name}"
        return f"{GIT} diff --binary {self._base} HEAD > {path}.part && mv {path}.part {path}"

    async def _execute(self, command: str) -> str:
        try:
            result = await self._environment.exec(
                command=command, user="root", timeout_sec=COMMAND_SECONDS
            )
        except (RuntimeError, OSError) as error:
            # Harbor's word for a command that ran out of time, and a command that can't start.
            raise NotSaved("a command of the saver did not run to its end", str(error)) from error
        if result.return_code != 0:
            detail = f"{command}: status {result.return_code}: {result.stdout}"
            raise NotSaved("a command of the saver failed", detail)
        return result.stdout or ""


def _as_not_saved(error: NotSaved | OSError) -> NotSaved:
    if isinstance(error, NotSaved):
        return error
    # The error's own text holds a path, and the model can name folders among the logs.
    return NotSaved(f"the logs can't be read: {error.strerror}", str(error))
