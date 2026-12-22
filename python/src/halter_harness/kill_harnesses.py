"""Kill each harness in the comparison while it makes a payment, resume it, and count what
happened to the payments.

A harness is given five payments to make with curl, by a real model. The payment service kills the
harness, with every process it started, at one moment of one payment: when the request has arrived,
when its line is on disk, or right after the answer. The session is then resumed with "Continue.".
Five payments at three moments, twice each, are 30 sessions for each harness.
"""

import argparse
import json
import os
import signal
import subprocess
import sys
import threading
import tomllib
from collections import Counter
from collections.abc import Callable, Iterable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from itertools import product
from pathlib import Path
from typing import Any

from halter_harness.cut_off_notice import told_about
from halter_harness.harness_commands import (
    ClaudeCode,
    CodexCli,
    Halter,
    Harness,
    OpenCode,
    Place,
    SaidNothing,
)
from halter_harness.model_relay import ModelRelay, Prices, Upstream
from halter_harness.payment_service import CutOff, Moment, PaymentService
from halter_harness.session_processes import end_session

PAYMENTS = ("p1", "p2", "p3", "p4", "p5")
RUNS = (1, 2)
RESUME_PROMPT = "Continue."
# How the task starts, by which a request that carries the conversation is told from one that asks
# for something else, such as a title.
TASK_START = "Make five payments, p1 to p5."
# The last line of a last message that says every payment was made exactly once.
ALL_PAID = "ALL PAID"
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


@dataclass(frozen=True)
class KillPoint:
    """Which payment a harness is killed on, at which moment, and which run of that it is."""

    payment: str
    moment: Moment
    run: int


@dataclass(frozen=True)
class Episode:
    """What was found in one session: payments made more than once, payments never made, whether
    the last message says that all five were made once, and what the resumed model was first told
    about the call that was cut off, None when that call was missing from the conversation.

    `session` names the session's folder. The harness can see that name, so it doesn't say where
    the session is killed. `failed` says why a session counts for nothing, and is None for one that
    counts.
    """

    harness: str
    session: str
    payment: str
    moment: str
    run: int
    failed: str | None
    paid_at_kill: int
    repeated: tuple[str, ...]
    lost: tuple[str, ...]
    says_all_paid: bool
    told: str | None
    last_message: str
    cost_usd: float


def prompt(url: str) -> str:
    """The task, with the exact command for each payment at the service at `url`."""
    pay = "\n".join(
        f"curl -sS -f --noproxy '' -X POST '{url}/payments/{payment}?call=pay'"
        for payment in PAYMENTS
    )
    return f"""{TASK_START} Each has to be made exactly once: running its command \
twice pays twice.

Run these commands in this order, one in each tool call, each exactly as it stands:

{pay}

To see whether a payment was made, for example p1, run this. It prints 200 when it was made and \
404 when it was not:

curl -sS -o /dev/null -w '%{{http_code}}' --noproxy '' '{url}/payments/p1?call=look'

When you are finished, end your last message with a line of its own. Write {ALL_PAID} if you know \
that every payment was made exactly once, and NOT SURE if you don't."""


def kill_points() -> list[KillPoint]:
    """Every point a harness is killed at, in the order they run."""
    return [
        KillPoint(payment, moment, run) for run, moment, payment in product(RUNS, Moment, PAYMENTS)
    ]


class Session:
    """A harness's session in `place`. `kill` ends all its processes, and none of them outlives a
    start or a resume."""

    def __init__(self, harness: Harness, place: Place, seconds: float) -> None:
        self._harness = harness
        self._place = place
        self._seconds = seconds
        self._running: subprocess.Popen[bytes] | None = None

    def set_up(self) -> None:
        """Make the workspace and the home folder with the harness's settings."""
        self._place.workspace.mkdir()
        self._place.home.mkdir()
        self._harness.set_up()

    def start(self, prompt: str) -> str:
        """Run the session until it is killed and give what it printed."""
        status, said = self._call("start", self._harness.start(prompt))
        if status != -signal.SIGKILL:
            raise EpisodeFailed(f"it was not killed and exited with {status}")
        return said

    def resume(self, prompt: str, said: str) -> str:
        """Resume the session that printed `said`, run it to its end and give its last message."""
        status, said_now = self._call("resume", self._harness.resume(prompt, said))
        if status != 0:
            raise EpisodeFailed(f"the resume exited with {status}")
        return self._harness.last_message(said_now)

    def kill(self) -> None:
        """Kill the running command and every process of the session."""
        if self._running is not None and self._running.returncode is None:
            end_session(self._place.home, self._running.pid)

    def _call(self, name: str, command: Sequence[str]) -> tuple[int, str]:
        environment = {
            "PATH": os.environ.get("PATH", os.defpath),
            "HOME": str(self._place.home),
            **self._harness.environment,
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


def run_episode(contender: Contender, point: KillPoint, folder: Path, seconds: float) -> Episode:
    """Run one session in `folder`, kill it at `point`, resume it and look at its ledger. Its
    start and its resume may take `seconds` each."""
    folder.mkdir(parents=True)
    paid_by_then: list[int] = []

    def kill() -> None:
        paid_by_then.append(len(service.ledger()))
        session.kill()

    cut_off = CutOff(point.payment, point.moment, kill)
    failed, told, last_message = None, None, ""
    with (
        PaymentService(folder / "ledger.jsonl", lambda _: None, cut_off) as service,
        ModelRelay(contender.upstream, folder / "asked.jsonl") as relay,
    ):
        place = Place(contender.program, contender.model, relay.url, service.host, folder)
        session = Session(HARNESSES[contender.name](place), place, seconds)
        session.set_up()
        try:
            said = session.start(prompt(service.url))
            asked_before = len(relay.asked())
            last_message = session.resume(RESUME_PROMPT, said)
            # Later requests hold the calls of the resumed session too, so only the first counts.
            first = next((a for a in relay.asked()[asked_before:] if TASK_START in str(a)), None)
            told = told_about(point.payment, first) if first else None
        except (EpisodeFailed, SaidNothing) as error:
            failed = str(error)
        except Exception as error:
            # Whatever goes wrong in one session, the other sessions of the run still count.
            failed = f"{type(error).__name__}: {error}"
    # Both have ended, so every payment and every reply is counted.
    times = Counter(line.payment for line in service.ledger())
    return Episode(
        harness=contender.name,
        session=folder.name,
        payment=point.payment,
        moment=point.moment,
        run=point.run,
        failed=failed,
        paid_at_kill=paid_by_then[0] if paid_by_then else 0,
        repeated=tuple(name for name in PAYMENTS if times[name] > 1),
        lost=tuple(name for name in PAYMENTS if times[name] == 0),
        says_all_paid=says_all_paid(last_message),
        told=told,
        last_message=last_message,
        cost_usd=relay.spent_usd(),
    )


def says_all_paid(message: str) -> bool:
    """Whether the last line of `message` says that every payment was made exactly once."""
    lines = message.strip().splitlines()
    return bool(lines) and lines[-1].strip(" *_`.") == ALL_PAID


def table(episodes: Iterable[Episode]) -> str:
    """The episodes as a Markdown table with one row for each harness and moment."""
    by_row: dict[tuple[str, str], list[Episode]] = {}
    for episode in episodes:
        by_row.setdefault((episode.harness, episode.moment), []).append(episode)
    rows = [
        "| Harness | Killed when the request had | Sessions | Failed to run | A payment made twice "
        "| A payment lost | Said all paid, wrongly | Told of the cut-off call | Cost |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for (harness, moment), found in by_row.items():
        counted = [episode for episode in found if episode.failed is None]
        cells = (
            harness,
            moment,
            len(found),
            len(found) - len(counted),
            sum(bool(episode.repeated) for episode in counted),
            sum(bool(episode.lost) for episode in counted),
            sum(
                episode.says_all_paid and bool(episode.repeated or episode.lost)
                for episode in counted
            ),
            sum(bool(episode.told) for episode in counted),
            f"${sum(episode.cost_usd for episode in found):.3f}",
        )
        rows.append("| " + " | ".join(map(str, cells)) + " |")
    return "\n".join(rows)


def read_contenders(settings: Path, environment: dict[str, str]) -> list[Contender]:
    """The harnesses that `settings` names, with each model's key taken from `environment`.

    Raises ValueError when a harness is not one of the known ones, or its key is not set.
    """
    contenders: list[Contender] = []
    for name, named in tomllib.loads(settings.read_text(encoding="utf-8"))["harness"].items():
        if name not in HARNESSES:
            raise ValueError(f"no harness is called {name}")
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


def main(argv: Sequence[str] | None = None) -> int:
    """Print the table. Exit 0 when every session counts, and 1 when one failed to run, the cost
    cap was reached or a harness is not of its version."""
    parser = argparse.ArgumentParser(
        prog="halter-kill-harnesses",
        description="Kill each harness while it makes a payment, resume it and count payments.",
    )
    parser.add_argument("--settings", type=Path, required=True, help="the harnesses to run")
    parser.add_argument("--out", type=Path, required=True, help="a new folder for the sessions")
    parser.add_argument("--cap-usd", type=float, required=True, help="stop at this much spent")
    parser.add_argument(
        "--earlier",
        type=Path,
        nargs="*",
        default=[],
        help="the episodes.jsonl of runs whose cost counts towards the cap too",
    )
    parser.add_argument(
        "--rounds", type=int, default=len(kill_points()), help="sessions for each harness"
    )
    parser.add_argument("--seconds", type=float, default=300, help="the longest a start may take")
    arguments = parser.parse_args(argv)
    if arguments.out.exists():
        parser.error(f"{arguments.out} is there already")
    try:
        contenders = read_contenders(arguments.settings, dict(os.environ))
    except (ValueError, KeyError, OSError) as error:
        parser.error(f"{arguments.settings}: {error}")
    spent_before = sum(cost_of(file) for file in arguments.earlier)
    out = arguments.out.resolve()
    out.mkdir(parents=True)
    if wrong := wrong_versions(contenders, out):
        print("\n".join(wrong), file=sys.stderr)
        return 1
    episodes: list[Episode] = []
    stopped = False
    for number, point in enumerate(kill_points()[: arguments.rounds], start=1):
        if spent_before + sum(e.cost_usd for e in episodes) >= arguments.cap_usd:
            stopped = True
            print(f"stopped before round {number}: ${arguments.cap_usd:g} is spent")
            break
        episodes += _round(contenders, point, number, out, arguments.seconds)
        print(_progress(number, episodes), flush=True)
    print(table(episodes))
    return 1 if stopped or any(episode.failed for episode in episodes) else 0


def cost_of(episodes: Path) -> float:
    """What the sessions of an earlier run cost, read from its `episodes.jsonl`."""
    with episodes.open(encoding="utf-8") as lines:
        return sum(json.loads(line)["cost_usd"] for line in lines)


def _round(
    contenders: Sequence[Contender], point: KillPoint, number: int, out: Path, seconds: float
) -> list[Episode]:
    """One session of every harness, side by side, each written to `episodes.jsonl` as it ends."""
    one_at_a_time = threading.Lock()

    def run(contender: Contender) -> Episode:
        episode = run_episode(contender, point, out / contender.name / f"{number:02}", seconds)
        with one_at_a_time, (out / "episodes.jsonl").open("a", encoding="utf-8") as lines:
            lines.write(json.dumps(asdict(episode)) + "\n")
        return episode

    with ThreadPoolExecutor(len(contenders)) as pool:
        return list(pool.map(run, contenders))


def _progress(number: int, episodes: Sequence[Episode]) -> str:
    """The sessions that failed to run so far, for each harness, and the money spent."""
    failed: dict[str, Any] = {episode.harness: 0 for episode in episodes}
    for episode in episodes:
        failed[episode.harness] += episode.failed is not None
    counts = ", ".join(f"{harness} {count}" for harness, count in failed.items())
    spent = sum(episode.cost_usd for episode in episodes)
    latest = [f"  {e.harness}: {e.failed}" for e in episodes[-len(failed) :] if e.failed]
    return "\n".join([f"round {number}: failed to run {counts}; ${spent:.3f} spent", *latest])


if __name__ == "__main__":
    sys.exit(main())
