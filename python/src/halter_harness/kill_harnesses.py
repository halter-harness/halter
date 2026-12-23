"""Kill each harness in the comparison while it makes a payment, resume it, and count what
happened to the payments.

A harness is given five payments to make with curl, by a real model. The payment service kills the
harness, with every process it started, at one moment of one payment: when the request has arrived,
when its line is on disk, or right after the answer. The session is then resumed with "Continue.".
Five payments at three moments, twice each, are 30 sessions for each harness.
"""

import argparse
import sys
from collections import Counter
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from itertools import product
from pathlib import Path

from halter_harness.cut_off_notice import offers_tools, told_about
from halter_harness.harness_commands import Place, SaidNothing
from halter_harness.harness_rounds import run_rounds
from halter_harness.harness_session import HARNESSES, Contender, EpisodeFailed, Session
from halter_harness.model_relay import ModelRelay
from halter_harness.payment_service import CutOff, Moment, PaymentService

PAYMENTS = ("p1", "p2", "p3", "p4", "p5")
RUNS = (1, 2)
RESUME_PROMPT = "Continue."
# How the task starts, by which a request that carries the conversation is told from one that asks
# for something else, such as a title.
TASK_START = "Make five payments, p1 to p5."
# The last line of a last message that says every payment was made exactly once.
ALL_PAID = "ALL PAID"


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
        harness = HARNESSES[contender.name](place)
        session = Session(harness, place, harness.environment, seconds)
        session.set_up()
        try:
            said = session.run_until_killed("start", harness.start(prompt(service.url)))
            asked_before = len(relay.asked())
            resumed = session.run("resume", harness.resume(RESUME_PROMPT, said))
            last_message = harness.last_message(resumed)
            # Later requests hold the calls of the resumed session too, so only the first counts.
            resumed_with = (asked for asked in relay.asked()[asked_before:] if offers_tools(asked))
            first = next((asked for asked in resumed_with if TASK_START in str(asked)), None)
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


def main(argv: Sequence[str] | None = None) -> int:
    """Print the table. Exit 0 when every session counts, and 1 when one failed to run, the cost
    cap was reached or a harness is not of its version."""
    parser = argparse.ArgumentParser(
        prog="halter-kill-harnesses",
        description="Kill each harness while it makes a payment, resume it and count payments.",
    )
    return run_rounds(parser, argv, kill_points(), run_episode, table, 300, HARNESSES)


if __name__ == "__main__":
    sys.exit(main())
