"""Runs one harness of a comparison in a folder of its own, and ends every process it started.

Which harnesses there are, their versions and their models come from a settings file.
"""

import os
import signal
import subprocess
import tomllib
from collections.abc import Callable, Collection, Iterable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path

from halter_harness.harness_commands import ClaudeCode, CodexCli, Halter, Harness, OpenCode, Place
from halter_harness.model_relay import Prices, Upstream
from halter_harness.session_processes import end_session

HARNESSES: dict[str, Callable[[Place], Harness]] = {
    "claude-code": ClaudeCode,
    "codex-cli": CodexCli,
    "opencode": OpenCode,
    "halter": Halter,
}


class EpisodeFailed(Exception):
    """A session could not be run, killed or resumed, for the reason given."""


@dataclass(frozen=True)
class Contender:
    """One harness as the settings file names it: its program, the version it must have, its model
    and where that is."""

    name: str
    program: str
    version: str
    model: str
    upstream: Upstream


class Session:
    """A harness's session in `place`, whose commands get `environment` on top of a bare one and
    may take `seconds` each. `kill` ends all its processes, and none of them outlives a command."""

    def __init__(
        self, harness: Harness, place: Place, environment: Mapping[str, str], seconds: float
    ) -> None:
        self._harness = harness
        self._place = place
        self._environment = environment
        self._seconds = seconds
        self._running: subprocess.Popen[bytes] | None = None

    def set_up(self) -> None:
        """Make the workspace and the home folder with the harness's settings."""
        self._place.workspace.mkdir()
        self._place.home.mkdir()
        self._harness.set_up()

    def run(self, name: str, command: Sequence[str]) -> str:
        """Run `command` to its end and give what it printed. `name` is what a failure calls it."""
        status, said = self._call(name, command)
        if status != 0:
            raise EpisodeFailed(f"the {name} exited with {status}")
        return said

    def run_until_killed(self, name: str, command: Sequence[str]) -> str:
        """Run `command`, which `kill` has to end, and give what it printed."""
        status, said = self._call(name, command)
        if status != -signal.SIGKILL:
            raise EpisodeFailed(f"it was not killed and exited with {status}")
        return said

    def kill(self) -> None:
        """Kill the running command and every process of the session."""
        if self._running is not None and self._running.returncode is None:
            end_session(self._place.home, self._running.pid)

    def _call(self, name: str, command: Sequence[str]) -> tuple[int, str]:
        environment = {
            "PATH": os.environ.get("PATH", os.defpath),
            "HOME": str(self._place.home),
            **self._environment,
        }
        printed = self._place.folder / f"{name}.out"
        with (
            printed.open("w", encoding="utf-8") as out,
            (self._place.folder / f"{name}.err").open("w", encoding="utf-8") as err,
        ):
            try:
                self._running = subprocess.Popen(
                    command,
                    cwd=self._place.workspace,
                    env=environment,
                    stdin=subprocess.DEVNULL,
                    stdout=out,
                    stderr=err,
                    start_new_session=True,
                )
            except OSError as error:
                raise EpisodeFailed(f"it could not be started: {error}") from error
            try:
                status = self._running.wait(self._seconds)
            except subprocess.TimeoutExpired as error:
                self.kill()
                self._running.wait()
                raise EpisodeFailed(f"the {name} took over {self._seconds:g} seconds") from error
            finally:
                # What the harness left running would go on beside the next step.
                end_session(self._place.home)
        return status, printed.read_text(encoding="utf-8", errors="replace")


def read_contenders(
    settings: Path, environment: Mapping[str, str], known: Collection[str]
) -> list[Contender]:
    """The harnesses that `settings` names, with each model's key taken from `environment`.

    Raises ValueError when a harness is not one of the `known` ones, or its key is not set.
    """
    contenders: list[Contender] = []
    for name, named in tomllib.loads(settings.read_text(encoding="utf-8"))["harness"].items():
        if name not in known:
            raise ValueError(f"{name} is not a harness of this comparison")
        key = environment.get(named["key_env"])
        if not key:
            raise ValueError(f"{named['key_env']} is not set, which {name} needs")
        header, start = ("Authorization", "Bearer ") if name == "codex-cli" else ("x-api-key", "")
        upstream = Upstream(named["base_url"], {header: start + key}, Prices(**named["price"]))
        contenders.append(
            Contender(name, named["program"], named["version"], named["model"], upstream)
        )
    return contenders


def wrong_versions(contenders: Iterable[Contender], home: Path) -> list[str]:
    """The harnesses whose program can't be run or is of another version than the settings say."""
    wrong: list[str] = []
    for contender in contenders:
        environment = {"PATH": os.environ.get("PATH", os.defpath), "HOME": str(home)}
        try:
            answer = subprocess.run(
                [contender.program, "--version"],
                env=environment,
                capture_output=True,
                text=True,
                timeout=60,
                check=True,
            )
        except (OSError, subprocess.SubprocessError) as error:
            wrong.append(f"{contender.name}: {error}")
            continue
        if contender.version not in answer.stdout:
            said = answer.stdout.strip()
            wrong.append(f"{contender.name}: {contender.version} is wanted and it says {said}")
    return wrong
