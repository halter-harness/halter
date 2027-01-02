"""The tries of both tests: where each one is kept, what it has cost and how its Halter runs.

A try is one way of doing one test once with one model. It has a folder of its own, with a folder in
it for each attempt, since a try is given again after the model could not be reached. An attempt
that came to its end leaves `done.json`, and one that was lost `lost.txt` with the reason. One that
was stopped with this program leaves neither.
"""

import json
import os
import signal
import subprocess
import threading
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from halter_harness.file_questions import (
    LOST,
    git_folder,
    hidden_by_this_person,
    how_it_ended,
)

HERE = Path(__file__).resolve().parent
# How long a try waits after each loss before it is given again, since a host or a network that is
# gone takes some minutes to come back. After one more loss this run of the program leaves it.
_SECONDS_AFTER_A_LOSS = (60, 600)
# What a reply counts for when its host didn't say what it used, or when it was stopped part way.
UNKNOWN_CALL_USD = 0.05
# The same for a call that the network or the host broke off. Most of these never reached the host,
# and a try has many of them while the network is gone.
BROKEN_OFF_CALL_USD = 0.01
_BROKEN_OFF = ("connection_lost", "stalled", "bad_reply")
_SECONDS_TO_STOP = 20


class TryLost(Exception):
    """An attempt ended in a way that says nothing of how the work was given."""


@dataclass(frozen=True)
class Try:
    """One way of doing a test once. The model sees `name`, so it holds only letters that mean
    nothing and the number of the try."""

    test: str
    model: str
    way: str
    number: int
    name: str


@dataclass
class Bench:
    """What every attempt shares: the program, the folder of results and when to stop."""

    halter: Path
    out: Path
    profiles: Path
    names: list[str]
    stop: threading.Event = field(default_factory=threading.Event)
    running: dict[subprocess.Popen[Any], Callable[[], None]] = field(default_factory=dict)
    lock: threading.Lock = field(default_factory=threading.Lock)

    def watch(self, process: subprocess.Popen[Any], end: Callable[[], None] | None = None) -> None:
        """Has `process` end when everything stops: by `end`, or by asking it to."""
        end = end or (lambda: _end(process))
        with self.lock:
            self.running[process] = end
        if self.stop.is_set():
            end()

    def unwatch(self, process: subprocess.Popen[Any]) -> None:
        """Takes back `watch` for a process that has ended."""
        with self.lock:
            self.running.pop(process, None)

    def stop_all(self) -> None:
        """Starts nothing more, asks each Halter to end and ends each check. Their records stay."""
        self.stop.set()
        with self.lock:
            ends = list(self.running.values())
        for end in ends:
            end()

    def environment(self, home: Path, key: str) -> dict[str, str]:
        """What a Halter with its home at `home` gets of this program's environment."""
        return {
            "PATH": os.environ["PATH"],
            # The real one, since Halter finds there what it hides from commands.
            "HOME": str(Path.home()),
            "HALTER_HOME": str(home),
            key: os.environ[key],
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
        }

    def hidden(self, attempt: Path, beside: Sequence[Path] = ()) -> list[str]:
        """What no command of `attempt` may read: this person's keys and sessions, the answers, and
        the work of every other try and of `beside`."""
        # The results so far say which answers were right.
        answers = [HERE.parent, *git_folder(HERE)]
        answers += [path for path in sorted(self.out.iterdir()) if path.name != "tries"]
        others = [self.out / "tries" / name for name in self.names if name != attempt.parent.name]
        earlier = [path for path in sorted(attempt.parent.iterdir()) if path != attempt]
        keys = [Path.home() / ".halter", Path.home() / ".halter-keys"]
        away = [*keys, *answers, *others, *earlier, *beside]
        mine = [Path(path) for path in hidden_by_this_person()]
        return list(dict.fromkeys(str(path) for path in [*away, *mine]))


def _end(process: subprocess.Popen[Any]) -> None:
    if process.poll() is None:
        process.send_signal(signal.SIGTERM)


def wait_or_kill(process: subprocess.Popen[Any], stop: threading.Event) -> int:
    """Waits for a Halter. Once `stop` is set, it has some seconds to end by itself."""
    while True:
        try:
            return process.wait(1)
        except subprocess.TimeoutExpired:
            if stop.is_set():
                break
    try:
        return process.wait(_SECONDS_TO_STOP)
    except subprocess.TimeoutExpired:
        process.kill()
        return process.wait()


def attempts(out: Path, one: Try) -> list[Path]:
    """The folders of the attempts at a try so far, the oldest first."""
    found = (out / "tries" / one.name).glob("*")
    return sorted((path for path in found if path.is_dir()), key=lambda path: int(path.name))


def outcome(out: Path, one: Try) -> dict[str, Any] | None:
    """What a try came to, or None while it has not come to its end."""
    for attempt in attempts(out, one):
        if (attempt / "done.json").exists():
            return json.loads((attempt / "done.json").read_text())
    return None


def give(
    bench: Bench,
    one: Try,
    play: Callable[[Bench, Try, Path], dict[str, Any]],
    may_start: Callable[[], bool],
) -> bool:
    """Gives a try to Halter with `play`, and again some minutes later when it was lost, each time
    only when it `may_start`. Returns whether it came to its end. One that did so before is not
    given again."""
    if outcome(bench.out, one) is not None:
        return True
    for wait in (*_SECONDS_AFTER_A_LOSS, 0):
        if not may_start():
            return False
        attempt = bench.out / "tries" / one.name / str(len(attempts(bench.out, one)) + 1)
        attempt.mkdir(parents=True)
        try:
            found = play(bench, one, attempt)
        except TryLost as error:
            if bench.stop.is_set():
                print(f"stopped {label(one)}", flush=True)
                return False
            (attempt / "lost.txt").write_text(f"{error}\n")
            print(f"lost    {label(one)}: {error}", flush=True)
            if bench.stop.wait(wait):
                return False
            continue
        found["cost_usd"] = cost_of(attempt)
        # Written beside and renamed, so a file with this name is always whole.
        (attempt / "done.part").write_text(json.dumps(found, indent=1) + "\n")
        (attempt / "done.part").rename(attempt / "done.json")
        print(
            f"done    {label(one)}: {found['said']}, ${found['cost_usd']:.2f}",
            flush=True,
        )
        return True
    return False


def label(one: Try) -> str:
    """A try as the person who runs this knows it."""
    return f"{one.test}, {one.model}, {one.way}, number {one.number} ({one.name})"


def records(attempt: Path) -> list[Path]:
    """The records of every session of an attempt, those of its helpers too. A file of that name in
    a folder where the model works isn't one."""
    return [
        path for home in _homes(attempt) for path in sorted(home.glob("sessions/**/record.jsonl"))
    ]


def _homes(attempt: Path) -> list[Path]:
    """The homes of an attempt's Halters. One that ports in parts has a home in each part."""
    return [attempt / "halter", *sorted(attempt.glob("part-*/halter"))]


def lines_of(record: Path) -> list[dict[str, Any]]:
    """The whole lines of a record. One that is being written may end in the middle of a line."""
    return [json.loads(line) for line in record.read_bytes().split(b"\n")[:-1]]


def session_lines(home: Path) -> list[dict[str, Any]]:
    """The lines of the one session in Halter's `home`, none when it has no session."""
    found = sorted((home / "sessions").glob("*/record.jsonl"))
    return lines_of(found[0]) if found else []


def cost_of(attempt: Path) -> float:
    """What the model calls in the records of an attempt cost, by the use that the host reported.

    The line that ends a helper repeats what the helper's own record has, so only calls count.
    """
    return sum(
        _cost_of_call(line)
        for record in records(attempt)
        for line in lines_of(record)
        if "cost_usd" in line
    )


def _cost_of_call(line: dict[str, Any]) -> float:
    if line["cost_usd"] is not None:
        return line["cost_usd"]
    if line["type"] != "model_call_failed":
        return UNKNOWN_CALL_USD
    # Any other call that failed was turned down before the model read it.
    return BROKEN_OFF_CALL_USD if line["failure"]["kind"] in _BROKEN_OFF else 0.0


def spent_usd(out: Path, tries: Sequence[Try]) -> float:
    """What every attempt has cost so far, those that still run and those that were lost too."""
    return sum(
        json.loads((attempt / "done.json").read_text())["cost_usd"]
        if (attempt / "done.json").exists()
        else cost_of(attempt)
        for one in tries
        for attempt in attempts(out, one)
    )


def end_of(home: Path) -> str:
    """Why the session in `home` ended. Raises TryLost when the host or the machine was the
    reason."""
    end = how_it_ended(session_lines(home))
    if end is None or end in LOST:
        raise TryLost(end or "Halter was stopped or didn't start")
    return end


def builds(out: Path, tries: Sequence[Try]) -> Iterator[tuple[str, bool]]:
    """The commit of the Halter of each session that counts, and whether it had changes that no
    commit holds."""
    for one in tries:
        for attempt in attempts(out, one):
            if (attempt / "done.json").exists():
                for home in _homes(attempt):
                    for line in session_lines(home)[:1]:
                        yield line["halter"]["commit"], line["halter"]["dirty"]
