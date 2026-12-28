"""Check that the work at the first "done" is saved as it stood, and never costs the try."""

import asyncio
import json
import os
import shutil
import subprocess
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path
from typing import Any

import pytest

from halter_harness.error_classes import COUNTED_FOR_CLASS, Counted
from halter_harness.first_done import FirstDoneSaver, Saved, open_record
from halter_harness.kept_work import KeptAs, NotSaved, PatchKeeper

TEXT = {"type": "text", "text": "The dates are fixed."}
DONE = {"type": "assistant_message", "stop": "end_turn", "blocks": [TEXT]}
# What Halter writes right after a reply that it takes for an answer.
GOES_ON = {"type": "guard_message", "guard": "finish_check"}
CALL_STARTED = {"type": "tool_call_started"}


@dataclass
class Ran:
    """What a command gave back, as Harbor returns it."""

    stdout: str
    return_code: int


class LocalSandbox:
    """A task with its repository, whose commands run on this machine in a temporary folder.

    A process that only waits stands in for Halter, so a signal has something to reach.
    """

    def __init__(self, folder: Path) -> None:
        self.app = folder / "app"
        self.logs = folder / "logs"
        self.record = self.logs / "halter" / "session-1" / "record.jsonl"
        self.record.parent.mkdir(parents=True)
        self.pid_file = folder / "halter.pid"
        self.halter = subprocess.Popen(["cat"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL)
        self.pid_file.write_text(str(self.halter.pid))
        self.before_a_save: Callable[[], None] = lambda: None
        self.after_a_save: Callable[[], None] = lambda: None
        self.told_by_a_save: str | None = None
        self.fails: dict[str, BaseException] = {}
        """What the command that holds a word fails with, after its first step was done."""
        self.mounts = True
        self.saves_tried = 0
        self.lines = 0
        self.saved: Saved
        """What the saver told at the end of the run."""
        self.app.mkdir()
        self.git("init", "-q")
        self.commit("start")

    def git(self, *arguments: str) -> str:
        names = ["-c", "user.name=Example", "-c", "user.email=dev@example.com"]
        names += ["-c", "commit.gpgsign=false"]
        command = ["git", "-C", str(self.app), *names, *arguments]
        return subprocess.run(command, check=True, capture_output=True, text=True).stdout

    def commit(self, content: str) -> None:
        (self.app / "work.txt").write_text(content + "\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", content)

    def write(self, *lines: dict[str, Any]) -> None:
        with self.record.open("a") as file:
            for line in lines:
                file.write(json.dumps({"seq": self.lines, **line}) + "\n")
                self.lines += 1

    def is_path_mounted(self, environment_path: str, host_path: Path) -> bool:
        return self.mounts and (environment_path, host_path) == ("/logs/agent", self.logs)

    async def exec(self, command: str, **_: Any) -> Ran:
        command = command.replace("/app", str(self.app)).replace("/logs/agent", str(self.logs))
        if "first.patch" in command:
            self.before_a_save()
            self.saves_tried += 1
        for word, error in self.fails.items():
            if word in command:
                subprocess.run(["bash", "-c", command.split(";")[0]], capture_output=True)
                raise error
        ran = subprocess.run(["bash", "-c", command], capture_output=True, text=True)
        if "first.patch" in command:
            self.after_a_save()
            if self.told_by_a_save is not None:
                return Ran(self.told_by_a_save, 0)
        return Ran(f"WARN[0000] a made-up warning\n{ran.stdout}{ran.stderr}", ran.returncode)

    def stands_still(self) -> bool:
        state = ["ps", "-o", "state=", "-p", str(self.halter.pid)]
        return subprocess.check_output(state, text=True).startswith("T")

    def patch(self, name: str) -> str:
        return (self.logs / "first-done" / name).read_text()

    async def until_a_save_was_tried(self) -> None:
        while not self.saves_tried:
            await asyncio.sleep(0)


@pytest.fixture
def sandbox(tmp_path: Path) -> Iterator[LocalSandbox]:
    made = LocalSandbox(tmp_path)
    yield made
    made.halter.kill()
    made.halter.communicate()


async def at_once() -> None:
    await asyncio.sleep(0)


def run_beside(sandbox: LocalSandbox, run: Callable[[], Any]) -> str:
    """Run `run` as Halter's run with the saver beside it, and return what `run` gave."""

    async def whole() -> str:
        keeper = PatchKeeper(sandbox, sandbox.logs)  # type: ignore[arg-type]
        saver = FirstDoneSaver(sandbox, sandbox.logs, str(sandbox.pid_file), keeper, at_once)  # type: ignore[arg-type]
        await saver.prepare()
        try:
            return await saver.beside(run())
        finally:
            sandbox.saved = await saver.save_end()

    return asyncio.run(whole())


def test_the_first_patch_holds_the_first_done_and_the_end_patch_the_end(
    sandbox: LocalSandbox,
) -> None:
    base = sandbox.git("rev-parse", "HEAD").strip()

    async def run() -> str:
        sandbox.write({"type": "prompt_started"})
        sandbox.commit("first")
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        sandbox.write(CALL_STARTED)
        sandbox.commit("second")
        sandbox.write(DONE, GOES_ON)
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert "+first\n" in sandbox.patch("first.patch")
    assert "+second\n" not in sandbox.patch("first.patch")
    # What a DeepSWE task's own hook would take for the grader.
    assert sandbox.patch("end.patch") == sandbox.git("diff", "--binary", base, "HEAD")
    assert "+second\n" in sandbox.patch("end.patch")
    end = sha256(sandbox.patch("end.patch").encode()).hexdigest()
    first = sha256(sandbox.patch("first.patch").encode()).hexdigest()
    assert sandbox.saved == Saved(
        KeptAs.PATCH, done_seq=1, first=first, end=end, problem=None, detail=""
    )


def test_a_patch_the_model_swaps_after_the_save_does_not_match_its_digest(
    sandbox: LocalSandbox,
) -> None:
    def swap() -> None:
        (sandbox.logs / "first-done" / "first.patch").write_text("a better patch\n")

    sandbox.after_a_save = swap

    async def run() -> str:
        sandbox.commit("first")
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert sandbox.patch("first.patch") == "a better patch\n"
    # At the end the work is what it was at the first "done".
    kept = sha256(sandbox.patch("end.patch").encode()).hexdigest()
    assert (sandbox.saved.first, sandbox.saved.problem) == (kept, None)


def test_halter_stands_still_while_the_patch_is_taken_and_goes_on_after(
    sandbox: LocalSandbox, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    state = ["ps", "-o", "stat=", "-p", str(sandbox.halter.pid)]
    during = tmp_path / "during"
    git = tmp_path / "bin" / "git"
    git.parent.mkdir()
    # A stopped process shows as stopped a moment after its signal, so a patch looks a few times.
    git.write_text(
        "#!/bin/sh\n"
        "looks=0\n"
        f'until case "$({" ".join(state)}) $looks" in T*|*" 40") true;; *) false;; esac; do\n'
        "  looks=$((looks + 1))\n"
        "done\n"
        f"{' '.join(state)} >> {during}\n"
        f'exec {shutil.which("git")} "$@"\n'
    )
    git.chmod(0o755)
    monkeypatch.setenv("PATH", str(git.parent), prepend=os.pathsep)
    after: list[str] = []
    sandbox.after_a_save = lambda: after.append(subprocess.check_output(state, text=True))

    async def run() -> str:
        sandbox.commit("first")
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    # The last two times Git ran were for the two patches.
    *_, first_patch, end_patch = during.read_text().splitlines()
    assert first_patch.startswith("T")
    assert not end_patch.startswith("T")
    assert not after[0].startswith("T")


def test_a_run_that_ends_at_its_first_done_has_its_work_saved(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        sandbox.commit("first")
        sandbox.write(DONE, GOES_ON)
        sandbox.halter.kill()
        sandbox.halter.wait()
        return ""

    run_beside(sandbox, run)
    assert sandbox.saved.problem is None
    assert sandbox.patch("first.patch") == sandbox.patch("end.patch") != ""


@pytest.mark.parametrize("late", [json.dumps(CALL_STARTED) + "\n", '{"type":"tool_ca'])
def test_a_command_that_started_before_the_save_leaves_no_first_grade(
    sandbox: LocalSandbox, late: str
) -> None:
    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        with sandbox.record.open("a") as file:
            file.write(late)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert sandbox.saved.problem is not None
    assert "had started before the work was saved" in sandbox.saved.problem


def test_a_command_that_starts_just_before_halter_stands_still_leaves_no_first_grade(
    sandbox: LocalSandbox,
) -> None:
    sandbox.before_a_save = lambda: sandbox.write(CALL_STARTED)

    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert sandbox.saved.problem is not None
    assert "had started before the work was saved" in sandbox.saved.problem


DIGEST = f"{'0' * 64}  -\n"


@pytest.mark.parametrize(
    ("told", "problem"),
    [
        ("", "the patch's digest is not known"),
        ("strange words", "the patch's digest is not known"),
        (DIGEST, "the record's size at the save is not known"),
        (f"{DIGEST}strange words", "the record's size at the save is not known"),
    ],
)
def test_a_save_that_does_not_tell_its_digest_and_the_records_size_leaves_no_first_grade(
    sandbox: LocalSandbox, told: str, problem: str
) -> None:
    sandbox.told_by_a_save = told

    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert sandbox.saved.problem == problem
    assert sandbox.saved.detail == told.removeprefix(DIGEST)


def test_looking_for_a_record_that_is_not_there_yet_keeps_no_file_open(tmp_path: Path) -> None:
    (tmp_path / "halter" / "session-1").mkdir(parents=True)
    before = len(os.listdir("/dev/fd"))

    assert open_record(tmp_path) is None
    assert len(os.listdir("/dev/fd")) == before


def write_helper(sandbox: LocalSandbox, number: int, *lines: dict[str, Any]) -> None:
    """Add lines to the record of a helper's own, as compact as Halter writes them."""
    record = sandbox.record.parent / "helpers" / str(number) / "record.jsonl"
    record.parent.mkdir(parents=True, exist_ok=True)
    with record.open("a") as file:
        file.writelines(json.dumps(line, separators=(",", ":")) + "\n" for line in lines)


@pytest.mark.parametrize(
    ("its_lines", "saved"), [([{"type": "session_started"}], True), ([CALL_STARTED], False)]
)
def test_a_helper_that_starts_at_the_first_done_spoils_it_only_with_a_command(
    sandbox: LocalSandbox, its_lines: list[dict[str, Any]], saved: bool
) -> None:
    async def run() -> str:
        # A helper that worked before the first done is a part of it.
        write_helper(sandbox, 1, CALL_STARTED)
        sandbox.write({"type": "helper_started", "helper": 1})
        sandbox.write(DONE, GOES_ON)
        sandbox.write({"type": "helper_started", "helper": 2})
        write_helper(sandbox, 2, *its_lines)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert (sandbox.saved.problem is None) == saved
    assert (sandbox.saved.first is not None) == saved


@pytest.mark.parametrize("just_before", [[], ["turn_started"], ["prompt_ended"]])
def test_a_command_that_starts_right_after_the_save_does_no_harm(
    sandbox: LocalSandbox, just_before: list[str]
) -> None:
    def write_just_before() -> None:
        for kind in just_before:
            sandbox.write({"type": kind})

    sandbox.before_a_save = write_just_before
    sandbox.after_a_save = lambda: sandbox.write(CALL_STARTED)

    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert sandbox.saved.problem is None


@pytest.mark.parametrize(
    "reply",
    [
        {**DONE, "stop": "output_limit"},
        {**DONE, "stop": "refused"},
        {**DONE, "blocks": [TEXT, {"type": "tool_call"}]},
    ],
)
def test_a_reply_that_asks_for_a_call_or_was_cut_off_is_not_done(
    sandbox: LocalSandbox, reply: dict[str, Any]
) -> None:
    async def run() -> str:
        sandbox.write(reply)
        return ""

    run_beside(sandbox, run)
    assert (sandbox.saved.done_seq, sandbox.saved.problem) == (None, None)
    assert not (sandbox.logs / "first-done" / "first.patch").exists()
    assert sandbox.patch("end.patch") == ""


@pytest.mark.parametrize(
    "told",
    [
        {"type": "guard_message", "guard": "empty_reply"},
        {"type": "guard_message", "guard": "typed_call"},
        {"type": "prompt_ended", "reason": "no_usable_reply"},
    ],
)
def test_a_reply_that_halter_took_for_no_answer_is_not_done(
    sandbox: LocalSandbox, told: dict[str, Any]
) -> None:
    async def run() -> str:
        sandbox.write(DONE)
        for _ in range(20):
            await asyncio.sleep(0)
        assert not sandbox.saves_tried
        sandbox.write(told, DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert (sandbox.saved.done_seq, sandbox.saved.problem) == (2, None)


@pytest.mark.parametrize(
    "taken",
    [
        GOES_ON,
        {"type": "check_started"},
        {"type": "user_message"},
        {"type": "prompt_ended", "reason": "completed"},
        {"type": "prompt_ended", "reason": "turn_cap"},
    ],
)
def test_a_reply_that_halter_took_for_an_answer_is_done(
    sandbox: LocalSandbox, taken: dict[str, Any]
) -> None:
    async def run() -> str:
        sandbox.write(DONE, taken)
        await sandbox.until_a_save_was_tried()
        return ""

    run_beside(sandbox, run)
    assert (sandbox.saved.done_seq, sandbox.saved.problem) == (0, None)


def test_a_run_that_was_stopped_stays_stopped(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        raise asyncio.CancelledError

    with pytest.raises(asyncio.CancelledError):
        run_beside(sandbox, run)


def test_a_task_without_a_repository_is_refused_before_the_run(sandbox: LocalSandbox) -> None:
    (sandbox.app / ".git").rename(sandbox.app / "moved")

    async def run() -> str:
        raise AssertionError("the run must not start")

    with pytest.raises(NotSaved, match="status 128"):
        run_beside(sandbox, run)


TIMED_OUT = RuntimeError("Command timed out after 30 seconds")


def test_a_save_that_runs_out_of_time_is_told_and_halter_goes_on(sandbox: LocalSandbox) -> None:
    sandbox.fails = {"first.patch": TIMED_OUT}

    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert sandbox.saved.problem == "a command of the saver did not run to its end"
    assert "timed out after 30 seconds" in sandbox.saved.detail
    assert not sandbox.stands_still()


def test_a_run_stopped_during_a_save_leaves_halter_going(sandbox: LocalSandbox) -> None:
    sandbox.fails = {"first.patch": asyncio.CancelledError()}

    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        for _ in range(20):
            await asyncio.sleep(0)
        raise asyncio.CancelledError

    with pytest.raises(asyncio.CancelledError):
        run_beside(sandbox, run)
    assert not sandbox.stands_still()
    assert sandbox.saved.problem is not None
    assert "cut off before the work was saved" in sandbox.saved.problem


def test_a_run_cut_off_after_its_first_done_has_both_states_saved(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        sandbox.commit("first")
        sandbox.write(DONE, GOES_ON)
        for _ in range(20):
            await asyncio.sleep(0)
        sandbox.commit("spoiled later")
        raise asyncio.CancelledError

    with pytest.raises(asyncio.CancelledError):
        run_beside(sandbox, run)
    assert (sandbox.saved.done_seq, sandbox.saved.problem) == (0, None)
    assert "+first" in sandbox.patch("first.patch")
    assert "+spoiled later" in sandbox.patch("end.patch")


def test_a_run_cut_off_before_the_watching_saw_its_done_is_told(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        sandbox.write(CALL_STARTED)
        for _ in range(20):
            await asyncio.sleep(0)
        sandbox.write(DONE, GOES_ON)
        raise asyncio.CancelledError

    with pytest.raises(asyncio.CancelledError):
        run_beside(sandbox, run)
    assert sandbox.saved.problem is not None
    assert "cut off before the work was saved" in sandbox.saved.problem


@pytest.mark.parametrize("error", [TIMED_OUT, OSError("too many open files")])
def test_a_save_at_the_end_that_fails_is_told_and_the_run_counts(
    sandbox: LocalSandbox, error: Exception
) -> None:
    sandbox.fails = {"end.patch": error}

    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert sandbox.saved.problem == "a command of the saver did not run to its end"
    assert sandbox.saved.detail == str(error)


def test_what_a_failed_command_printed_is_kept_apart_from_the_problem(
    sandbox: LocalSandbox, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    async def run() -> str:
        git = tmp_path / "bin" / "git"
        git.parent.mkdir()
        git.write_text(f"#!/bin/sh\necho made-up words {'x' * 5000} >&2\nexit 3\n")
        git.chmod(0o755)
        monkeypatch.setenv("PATH", str(git.parent), prepend=os.pathsep)
        return ""

    sandbox.write({"type": "prompt_started"})
    run_beside(sandbox, run)
    assert sandbox.saved.problem == "a command of the saver failed"
    assert "status 3" in sandbox.saved.detail
    assert "made-up words" in sandbox.saved.detail
    assert len(sandbox.saved.detail) == 2000


def test_a_run_whose_record_can_not_be_seen_is_told(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert sandbox.saved.problem == "no record of the run could be read"


def test_a_try_that_could_not_get_ready_to_save_counts_as_lost() -> None:
    assert COUNTED_FOR_CLASS[NotSaved.__name__] is Counted.LOST


@pytest.mark.parametrize(
    "junk", ["not JSON", "[]", '{"no":"type"}', json.dumps({**DONE, "seq": "x"})]
)
def test_junk_in_the_record_is_told_and_the_run_counts(sandbox: LocalSandbox, junk: str) -> None:
    async def run() -> str:
        sandbox.record.write_text(junk + "\n")
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert sandbox.saved.problem is not None
    assert "a line Halter did not write" in sandbox.saved.problem


@pytest.mark.parametrize("linked", ["halter", "halter/session-1", "halter/session-1/record.jsonl"])
def test_a_record_that_links_out_of_the_trial_is_not_read(
    sandbox: LocalSandbox, tmp_path: Path, linked: str
) -> None:
    async def run() -> str:
        sandbox.write(DONE, GOES_ON)
        moved = tmp_path / "outside"
        (sandbox.logs / linked).rename(moved)
        (sandbox.logs / linked).symlink_to(moved)
        return ""

    run_beside(sandbox, run)
    assert sandbox.saved.done_seq is None
    assert sandbox.saved.problem is not None
    assert "the logs can't be read: " in sandbox.saved.problem
    assert linked not in sandbox.saved.problem


def test_a_record_swapped_for_a_link_during_the_run_is_not_read(
    sandbox: LocalSandbox, tmp_path: Path
) -> None:
    outside = tmp_path / "outside"
    outside.mkdir()
    (outside / "record.jsonl").write_text("\n" * 40 + json.dumps({"seq": 1, **DONE}) + "\n")

    async def run() -> str:
        sandbox.write(CALL_STARTED)
        for _ in range(20):
            await asyncio.sleep(0)
        shutil.rmtree(sandbox.record.parent)
        sandbox.record.parent.symlink_to(outside)
        return ""

    run_beside(sandbox, run)
    assert (sandbox.saved.done_seq, sandbox.saved.problem) == (None, None)


def test_what_a_strange_record_says_stays_out_of_the_note(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        sandbox.record.write_bytes(b"made-up private text \xff\n")
        return ""

    run_beside(sandbox, run)
    assert sandbox.saved.problem is not None
    assert "a line Halter did not write" in sandbox.saved.problem
    assert "private" not in f"{sandbox.saved}"


def test_a_record_that_is_a_pipe_does_not_hold_the_run(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        os.mkfifo(sandbox.record)
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"
    assert sandbox.saved.problem is not None
    assert "not a plain file" in sandbox.saved.problem


def test_a_log_folder_the_model_removed_does_not_fail_the_run(sandbox: LocalSandbox) -> None:
    async def run() -> str:
        (sandbox.logs / "first-done").rmdir()
        return "the run's result"

    assert run_beside(sandbox, run) == "the run's result"


def test_a_task_whose_logs_stay_in_the_container_fails_before_the_run(sandbox: LocalSandbox):
    sandbox.mounts = False
    started: list[str] = []

    async def halter() -> str:
        started.append("halter")
        return "ended"

    with pytest.raises(NotSaved, match="auto_mounting"):
        run_beside(sandbox, halter)
    assert started == []
