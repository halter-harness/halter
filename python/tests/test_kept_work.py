"""Check that a try's container is copied as it stood, with a stand-in for Docker."""

import asyncio
import os
from collections.abc import Iterator
from hashlib import sha256
from pathlib import Path
from typing import Any

import pytest
from test_first_done import CALL_STARTED, DONE, GOES_ON, LocalSandbox, at_once

from halter_harness import kept_work
from halter_harness.first_done import FirstDoneSaver
from halter_harness.kept_work import ContainerKeeper, DockerFailed, KeptAs, NotSaved, run_docker

CONTAINER = "c" * 64


class Docker:
    """Copies the made-up task's one file, and notes whether Halter stood still meanwhile."""

    def __init__(self, sandbox: LocalSandbox) -> None:
        self.sandbox = sandbox
        self.running = f"{CONTAINER}\n"
        self.mounted = "/logs/agent\n/logs/verifier\n\n"
        self.paused = False
        self.commands: list[list[str]] = []
        self.stood_still: list[bool] = []
        self.images: dict[str, str] = {}
        self.fails: BaseException | None = None
        self.failures = 2
        self.says = ""

    async def __call__(self, arguments: list[str]) -> str:
        self.commands.append(arguments)
        if arguments[0] == "ps":
            return self.running
        if arguments[0] == "inspect":
            return self.mounted
        if arguments[0] == "unpause":
            self.paused = False
            return ""
        # A stopped process shows as stopped a moment after its signal, so this looks a few times.
        self.stood_still.append(any(self.sandbox.stands_still() for _ in range(20)))
        self.sandbox.saves_tried += 1
        if self.fails is not None and self.failures > 0:
            self.failures -= 1
            self.paused = True
            raise self.fails
        work = (self.sandbox.app / "work.txt").read_text()
        image = f"sha256:{sha256(f'{len(self.images)} {work}'.encode()).hexdigest()}"
        self.images[image] = work
        return self.says or f"{image}\n"


@pytest.fixture
def sandbox(tmp_path: Path) -> Iterator[LocalSandbox]:
    made = LocalSandbox(tmp_path)
    yield made
    made.halter.kill()
    made.halter.communicate()


@pytest.fixture
def docker(sandbox: LocalSandbox) -> Docker:
    return Docker(sandbox)


@pytest.fixture
def paused_takes_no_command(
    sandbox: LocalSandbox, docker: Docker, monkeypatch: pytest.MonkeyPatch
) -> None:
    """Have the container refuse commands while Docker holds it still."""
    run_command = sandbox.exec

    async def exec_unless_paused(*words: Any, **named: Any) -> Any:
        if docker.paused:
            raise RuntimeError("the made-up container is paused")
        return await run_command(*words, **named)

    monkeypatch.setattr(sandbox, "exec", exec_unless_paused)


def run_beside(sandbox: LocalSandbox, docker: Docker, run: Any) -> None:
    async def whole() -> None:
        keeper = ContainerKeeper(sandbox, sandbox.logs, docker)  # type: ignore[arg-type]
        pid_file = str(sandbox.pid_file)
        saver = FirstDoneSaver(sandbox, sandbox.logs, pid_file, keeper, at_once)  # type: ignore[arg-type]
        await saver.prepare()
        try:
            await saver.beside(run())
        finally:
            sandbox.saved = await saver.save_end()

    asyncio.run(whole())


def test_the_container_is_copied_at_the_first_done_and_at_the_end(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    async def run() -> None:
        sandbox.commit("first")
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        while sandbox.stands_still():
            await asyncio.sleep(0)
        sandbox.write(CALL_STARTED)
        sandbox.commit("second")

    run_beside(sandbox, docker, run)
    saved = sandbox.saved
    assert (saved.kept_as, saved.done_seq, saved.problem) == (KeptAs.CONTAINER, 0, None)
    assert saved.first is not None
    assert saved.end is not None
    assert docker.images == {saved.first: "first\n", saved.end: "second\n"}
    assert docker.stood_still == [True, False]
    assert not sandbox.stands_still()
    # The container is found by the logs folder it shares, and named in both copies.
    looked, _, *copied = docker.commands
    assert f"volume={sandbox.logs}" in looked
    assert [(words[0], words[-1]) for words in copied] == [("commit", CONTAINER)] * 2
    # Compose would delete an image with its project's label at the end of the try.
    labels = f'LABEL com.docker.compose.project= halter.kept-work="{sandbox.logs.parent.name}"'
    assert all(labels in words for words in copied)


def test_a_container_in_which_nothing_ran_after_the_first_done_is_copied_once(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    async def run() -> None:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        sandbox.write({"type": "prompt_ended"})

    run_beside(sandbox, docker, run)
    assert sandbox.saved.first == sandbox.saved.end
    assert len(docker.images) == 1


def test_a_container_with_a_background_job_is_copied_again(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    async def run() -> None:
        sandbox.write({"type": "job_started", "job": 1})
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()

    run_beside(sandbox, docker, run)
    assert sandbox.saved.problem is None
    assert len(docker.images) == 2


def test_a_container_that_a_helper_may_have_changed_is_copied_again(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    async def run() -> None:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        while sandbox.stands_still():
            await asyncio.sleep(0)
        sandbox.write({"type": "helper_started", "helper": 1})

    run_beside(sandbox, docker, run)
    assert sandbox.saved.problem is None
    assert len(docker.images) == 2


def test_a_record_that_turns_to_junk_after_the_first_done_has_its_end_copied_too(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    async def run() -> None:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()
        while sandbox.stands_still():
            await asyncio.sleep(0)
        with sandbox.record.open("a") as file:
            file.write("junk\n")

    run_beside(sandbox, docker, run)
    assert sandbox.saved.problem is None
    assert len(docker.images) == 2


def test_a_run_without_a_done_has_only_its_end_copied(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    async def run() -> None:
        sandbox.write(CALL_STARTED)

    run_beside(sandbox, docker, run)
    assert (sandbox.saved.done_seq, sandbox.saved.first) == (None, None)
    assert list(docker.images) == [sandbox.saved.end]


@pytest.mark.parametrize("running", ["", f"{CONTAINER}\n{'d' * 64}\n"])
def test_a_container_that_can_not_be_told_apart_fails_before_the_run(
    sandbox: LocalSandbox, docker: Docker, running: str
) -> None:
    docker.running = running

    async def run() -> None:
        raise AssertionError("the run must not start")

    with pytest.raises(NotSaved, match="share the try's logs, not 1"):
        run_beside(sandbox, docker, run)


def test_a_container_that_keeps_work_in_a_volume_fails_before_the_run(
    sandbox: LocalSandbox, docker: Docker
) -> None:
    docker.mounted += "/var/lib/example\n"

    async def run() -> None:
        raise AssertionError("the run must not start")

    with pytest.raises(NotSaved, match="keeps work in a volume"):
        run_beside(sandbox, docker, run)


def test_a_container_is_found_by_the_real_path_of_its_logs(
    sandbox: LocalSandbox, docker: Docker, tmp_path: Path
) -> None:
    link = tmp_path / "link"
    link.symlink_to(sandbox.logs)
    asyncio.run(ContainerKeeper(sandbox, link, docker).prepare())  # type: ignore[arg-type]
    assert f"volume={sandbox.logs.resolve()}" in docker.commands[0]


@pytest.mark.usefixtures("paused_takes_no_command")
@pytest.mark.parametrize(
    ("fails", "says", "problem"),
    [
        (DockerFailed("docker commit failed", "no space"), "", "docker commit failed"),
        (None, "strange words", "docker commit named no image"),
    ],
)
def test_a_copy_that_fails_is_told_and_halter_goes_on(
    sandbox: LocalSandbox, docker: Docker, fails: NotSaved | None, says: str, problem: str
) -> None:
    docker.fails, docker.says = fails, says

    async def run() -> None:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()

    run_beside(sandbox, docker, run)
    assert (sandbox.saved.problem, sandbox.saved.detail) == (problem, says or "no space")
    assert not sandbox.stands_still()


@pytest.mark.usefixtures("paused_takes_no_command")
@pytest.mark.parametrize(
    ("fails", "is_saved"), [(DockerFailed("docker commit failed"), True), (NotSaved("slow"), False)]
)
def test_a_copy_that_docker_refused_once_is_made_again(
    sandbox: LocalSandbox, docker: Docker, fails: NotSaved, is_saved: bool
) -> None:
    docker.fails, docker.failures = fails, 1

    async def run() -> None:
        sandbox.write(DONE, GOES_ON)
        await sandbox.until_a_save_was_tried()

    run_beside(sandbox, docker, run)
    assert (sandbox.saved.first in docker.images) == is_saved
    assert not sandbox.stands_still()


@pytest.fixture
def stand_in(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    """A program that is found as `docker`, to be written by the test."""
    program = tmp_path / "bin" / "docker"
    program.parent.mkdir()
    program.touch(mode=0o755)
    monkeypatch.setenv("PATH", str(program.parent), prepend=os.pathsep)
    return program


def test_a_docker_command_gives_what_it_printed(stand_in: Path) -> None:
    stand_in.write_text('#!/bin/sh\necho "$1 $2"\necho a warning >&2\n')
    assert asyncio.run(run_docker(["commit", "two words"])) == "commit two words\n"


def test_a_docker_command_that_fails_tells_why(stand_in: Path) -> None:
    stand_in.write_text("#!/bin/sh\necho no such container >&2\nexit 1\n")
    with pytest.raises(NotSaved) as told:
        asyncio.run(run_docker(["commit", "made-up"]))
    assert told.value.problem == "docker commit failed"
    assert told.value.detail == "no such container\n"


def test_a_docker_command_that_a_signal_ended_has_failed(stand_in: Path) -> None:
    stand_in.write_text("#!/bin/sh\necho sha256:half\nkill -9 $$\n")
    with pytest.raises(DockerFailed, match="docker commit failed"):
        asyncio.run(run_docker(["commit", "made-up"]))


def test_a_machine_without_docker_is_told(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("PATH", "")
    with pytest.raises(NotSaved, match="docker could not be started"):
        asyncio.run(run_docker(["ps"]))


def test_a_docker_command_that_takes_too_long_is_stopped(
    stand_in: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    pid = stand_in.parent / "pid"
    stand_in.write_text(f"#!/bin/sh\necho $$ > {pid}\nexec tail -f /dev/null\n")
    monkeypatch.setattr(kept_work, "COPY_SECONDS", 0.3)
    with pytest.raises(NotSaved, match="docker commit took more than"):
        asyncio.run(run_docker(["commit", "made-up"]))
    with pytest.raises(ProcessLookupError):
        os.kill(int(pid.read_text()), 0)
