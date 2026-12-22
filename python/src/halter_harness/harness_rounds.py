"""Runs a comparison of harnesses round by round, one session of each side by side, until every
round is done or the money for it is spent.
"""

import argparse
import json
import os
import sys
import threading
from collections.abc import Callable, Collection, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
from pathlib import Path
from typing import Any, ClassVar, Protocol

from halter_harness.harness_session import Contender, read_contenders, wrong_versions


class Episode(Protocol):
    """What was found in one session, a frozen dataclass. `failed` says why it counts for nothing,
    and is None for one that counts."""

    __dataclass_fields__: ClassVar[dict[str, Any]]

    @property
    def harness(self) -> str: ...

    @property
    def failed(self) -> str | None: ...

    @property
    def cost_usd(self) -> float: ...


def run_rounds[E: Episode, P](
    parser: argparse.ArgumentParser,
    argv: Sequence[str] | None,
    points: Sequence[P],
    run_episode: Callable[[Contender, P, Path, float], E],
    table: Callable[[Sequence[E]], str],
    seconds: float,
    known: Collection[str],
) -> int:
    """Read the options in `argv`, run a round for each of `points` and print the table. Each
    session gets a new folder of its own, and its commands may take `seconds` each. The settings
    may name the `known` harnesses.

    Returns 0 when every session counts, and 1 when one failed to run, the cost cap was reached or
    a harness is not of its version.
    """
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
    parser.add_argument("--rounds", type=int, default=len(points), help="sessions for each harness")
    parser.add_argument(
        "--seconds", type=float, default=seconds, help="the longest a command may take"
    )
    arguments = parser.parse_args(argv)
    if arguments.out.exists():
        parser.error(f"{arguments.out} is there already")
    try:
        contenders = read_contenders(arguments.settings, os.environ, known)
    except (ValueError, KeyError, OSError) as error:
        parser.error(f"{arguments.settings}: {error}")
    spent_before = sum(cost_of(file) for file in arguments.earlier)
    out = arguments.out.resolve()
    out.mkdir(parents=True)
    if wrong := wrong_versions(contenders, out):
        print("\n".join(wrong), file=sys.stderr)
        return 1
    one_at_a_time = threading.Lock()

    def run(contender: Contender, point: P, number: int) -> E:
        folder = out / contender.name / f"{number:02}"
        episode = run_episode(contender, point, folder, arguments.seconds)
        with one_at_a_time, (out / "episodes.jsonl").open("a", encoding="utf-8") as lines:
            lines.write(json.dumps(asdict(episode)) + "\n")
        return episode

    episodes: list[E] = []
    stopped = False
    for number, point in enumerate(points[: arguments.rounds], start=1):
        if spent_before + sum(e.cost_usd for e in episodes) >= arguments.cap_usd:
            stopped = True
            print(f"stopped before round {number}: ${arguments.cap_usd:g} is spent")
            break
        with ThreadPoolExecutor(len(contenders)) as pool:
            running = [pool.submit(run, contender, point, number) for contender in contenders]
            episodes += [session.result() for session in running]
        print(_progress(number, episodes), flush=True)
    print(table(episodes))
    return 1 if stopped or any(episode.failed for episode in episodes) else 0


def cost_of(episodes: Path) -> float:
    """What the sessions of an earlier run cost, read from its `episodes.jsonl`."""
    with episodes.open(encoding="utf-8") as lines:
        return sum(json.loads(line)["cost_usd"] for line in lines)


def _progress(number: int, episodes: Sequence[Episode]) -> str:
    """The sessions that failed to run so far, for each harness, and the money spent."""
    failed: dict[str, int] = {episode.harness: 0 for episode in episodes}
    for episode in episodes:
        failed[episode.harness] += episode.failed is not None
    counts = ", ".join(f"{harness} {count}" for harness, count in failed.items())
    spent = sum(episode.cost_usd for episode in episodes)
    latest = [f"  {e.harness}: {e.failed}" for e in episodes[-len(failed) :] if e.failed]
    return "\n".join([f"round {number}: failed to run {counts}; ${spent:.3f} spent", *latest])
