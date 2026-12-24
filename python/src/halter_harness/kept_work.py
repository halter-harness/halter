"""The two ways to keep a try's work as it stood: the patch its grader takes, or a whole copy."""

import asyncio
import contextlib
import json
import re
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path
from typing import Protocol

from harbor.environments.base import BaseEnvironment

# The trial's logs in the container.
LOGS = "/logs/agent"

# Beside Halter's own logs, so Harbor keeps them with the trial.
FOLDER = "first-done"
FIRST_PATCH = "first.patch"
END_PATCH = "end.patch"

# Where a DeepSWE task keeps its repository. Its own hook takes the patch it grades from here.
REPOSITORY = "/app"
GIT = f"git -c safe.directory={REPOSITORY} -C {REPOSITORY}"

# Where Harbor mounts the folders it shares with a container. A copy leaves out every mount.
SHARED = "/logs/"

# How long one command in the container may take before the save counts as failed. Halter stands
# still for as long, and at the end of a run the try's own time limit still counts.
COMMAND_SECONDS = 30

# The same for copying a container, which writes everything the try has added to its disk.
COPY_SECONDS = 120

# How the output of the command that keeps a patch ends: with the digest `sha256sum` printed, and
# then what the caller's own command did.
DIGEST_THEN_REST = re.compile(r"([0-9a-f]{64})\s+-\s(.*)$", re.DOTALL)

# What `docker commit` prints for the image it made.
IMAGE = re.compile(r"sha256:[0-9a-f]{64}")

# On every image a copy makes, so they can be found and deleted together.
LABEL = "halter.kept-work"
COMPOSE_PROJECT = "com.docker.compose.project"

NOTHING = "true"


class KeptAs(StrEnum):
    """What is kept of a try's work, which has to be what the task's grader looks at."""

    PATCH = "patch"
    CONTAINER = "container"


class NotSaved(Exception):
    """The work at the first "done" could not be saved as it stood.

    `problem` is in this package's own words, so it can be published. `detail` can hold what a
    program in the sandbox printed, which the model may have chosen.
    """

    def __init__(self, problem: str, detail: str = "") -> None:
        """Say what went wrong."""
        super().__init__(f"{problem}: {detail}" if detail else problem)
        self.problem = problem
        self.detail = detail


class DockerFailed(NotSaved):
    """A docker command ran to its end and failed."""


@dataclass(frozen=True)
class Kept:
    """One kept state of the work, and what the command that ran right after it printed."""

    digest: str
    """The SHA-256 of the patch, or the id of the image, which is one too."""
    told: str


class WorkKeeper(Protocol):
    """Keeps the state of one try's work. Every method raises `NotSaved` when it can't."""

    kept_as: KeptAs

    async def prepare(self) -> None:
        """Get ready before the run, so that what can't work fails before it costs anything."""
        ...

    async def keep_first(self, before: str, after: str) -> Kept:
        """Keep the work as it is between two shell commands that run in the container.

        When this fails or is cancelled `after` may not have run.
        """
        ...

    async def keep_end(self, unchanged_since: str | None) -> str:
        """Keep the work as the run left it, and return its digest.

        `unchanged_since` is the digest of the first state when nothing ran after it.
        """
        ...


class PatchKeeper:
    """Keeps the patch from the task's first commit, which is what a DeepSWE grader is given."""

    kept_as = KeptAs.PATCH

    def __init__(self, environment: BaseEnvironment, logs_dir: Path) -> None:
        """Keep the patches of the repository in `environment` in its trial's `logs_dir`."""
        self._environment = environment
        self._logs_dir = logs_dir
        self._base = ""

    async def prepare(self) -> None:
        """Note the commit the task starts from."""
        (self._logs_dir / FOLDER).mkdir()
        base = await run_in(self._environment, f"{GIT} rev-parse --verify HEAD")
        self._base = base.strip().splitlines()[-1]

    async def keep_first(self, before: str, after: str) -> Kept:
        """Save the patch and its digest in one command, so `after` runs even with nobody here."""
        return await self._keep(FIRST_PATCH, before, after)

    async def keep_end(self, unchanged_since: str | None) -> str:
        """Save the patch in any case, since it is held against the one the grader was given."""
        return (await self._keep(END_PATCH, NOTHING, NOTHING)).digest

    async def _keep(self, name: str, before: str, after: str) -> Kept:
        path = f"{LOGS}/{FOLDER}/{name}"
        told = await run_in(
            self._environment,
            # What the task's own hook runs, so the same work gives the same bytes.
            f"{before}; {GIT} diff --binary {self._base} HEAD > {path}.part "
            f"&& mv {path}.part {path}; status=$?; sha256sum < {path}; {after}; exit $status",
        )
        found = DIGEST_THEN_REST.search(told)
        if found is None:
            raise NotSaved("the patch's digest is not known", told)
        return Kept(found[1], found[2])


async def run_docker(arguments: list[str]) -> str:
    """Run a docker command on this machine and return what it printed.

    Raises `DockerFailed` when it fails. Raises another `NotSaved` when it can't start or takes
    longer than `COPY_SECONDS`, and stops it then and when it is cancelled.
    """
    try:
        process = await asyncio.create_subprocess_exec(
            "docker",
            *arguments,
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
    except OSError as error:
        raise NotSaved("docker could not be started", str(error)) from error
    try:
        async with asyncio.timeout(COPY_SECONDS):
            printed, errors = await process.communicate()
    except TimeoutError as error:
        raise NotSaved(f"docker {arguments[0]} took more than {COPY_SECONDS} s") from error
    finally:
        if process.returncode is None:
            process.kill()
            await process.wait()
    if process.returncode != 0:
        raise DockerFailed(f"docker {arguments[0]} failed", errors.decode(errors="replace"))
    return printed.decode(errors="replace")


class ContainerKeeper:
    """Copies the try's whole container into an image, for a grader that looks at more than a patch.

    A copy holds the disk, without the folders this machine shares with the container, and no
    running process. The images stay in Docker on this machine until someone deletes them.
    """

    kept_as = KeptAs.CONTAINER

    def __init__(
        self,
        environment: BaseEnvironment,
        logs_dir: Path,
        docker: Callable[[list[str]], Awaitable[str]] = run_docker,
    ) -> None:
        """Copy the container of `environment`, which is the one that shares `logs_dir`."""
        self._environment = environment
        self._logs_dir = logs_dir
        self._docker = docker
        self._container = ""

    async def prepare(self) -> None:
        """Find the container among those that run on this machine.

        One that keeps work in a volume is refused, since its copy would lack that work.
        """
        # A task's containers can all share the folder, and Harbor calls the one it works in main.
        only = [
            # Docker compares the path as Harbor mounted it, with every link followed.
            f"volume={self._logs_dir.resolve()}",
            "label=com.docker.compose.service=main",
        ]
        filters = [word for one in only for word in ("--filter", one)]
        found = (await self._docker(["ps", "--quiet", "--no-trunc", *filters])).split()
        if len(found) != 1:
            raise NotSaved(f"{len(found)} containers on this machine share the try's logs, not 1")
        self._container = found[0]
        asked = ["inspect", "--format", "{{range .Mounts}}{{println .Destination}}{{end}}"]
        mounted = (await self._docker([*asked, self._container])).splitlines()
        if any(folder and not folder.startswith(SHARED) for folder in mounted):
            raise NotSaved("the container keeps work in a volume, which no copy holds")

    async def keep_first(self, before: str, after: str) -> Kept:
        """Copy the container between the two commands."""
        await run_in(self._environment, f"{before}; {NOTHING}")
        image = await self._copy()
        return Kept(image, await run_in(self._environment, after))

    async def keep_end(self, unchanged_since: str | None) -> str:
        """Copy the container, unless the first copy already holds how it ended."""
        return unchanged_since or await self._copy()

    async def _copy(self) -> str:
        # Docker holds every process of the container still until the copy is whole.
        # Compose deletes the images that carry its project's name when Harbor ends the try, and an
        # image takes its container's labels over.
        labels = f"LABEL {COMPOSE_PROJECT}= {LABEL}={json.dumps(self._logs_dir.parent.name)}"
        commit = ["commit", "--change", labels, self._container]
        try:
            told = await self._docker_or_unpause(commit)
        except DockerFailed:
            # Docker can delete a layer that this copy shares while another try's images go.
            told = await self._docker_or_unpause(commit)
        found = IMAGE.search(told)
        if found is None:
            raise NotSaved("docker commit named no image", told)
        return found[0]

    async def _docker_or_unpause(self, commit: list[str]) -> str:
        try:
            return await self._docker(commit)
        except BaseException:
            # Docker can go on with a copy given up on here. Until it is unpaused, the container
            # takes no command, so Halter could be neither woken nor stopped.
            with contextlib.suppress(NotSaved):
                await self._docker(["unpause", self._container])
            raise


async def run_in(environment: BaseEnvironment, command: str) -> str:
    """Run a shell command in the container as root and return what it printed.

    Raises `NotSaved` when it fails, can't start or runs out of time.
    """
    try:
        result = await environment.exec(command=command, user="root", timeout_sec=COMMAND_SECONDS)
    except (RuntimeError, OSError) as error:
        # Harbor's word for a command that ran out of time, and a command that can't start.
        raise NotSaved("a command of the saver did not run to its end", str(error)) from error
    if result.return_code != 0:
        detail = f"{command}: status {result.return_code}: {result.stdout}"
        raise NotSaved("a command of the saver failed", detail)
    return result.stdout or ""
