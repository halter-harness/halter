"""Kill Halter at every point of one scripted session, resume it each time, and count what happened
to the payments its commands made.

Halter is killed just before and just after every line of its record, and once while each payment's
request is on its way. The model is a script, so nothing is paid for. The binary has to be built
with its crash points: `cargo build --release -p halter-harness --features crash-points`.
"""

import argparse
import json
import os
import sys
from collections import Counter
from collections.abc import Iterable, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from halter_harness.crash_rules import broken_rules, in_doubt, wrong_file_lists
from halter_harness.crash_session import (
    FILES_AFTER,
    FILES_MADE,
    PAYMENTS,
    Session,
    script,
)
from halter_harness.halter_session import SessionFailed
from halter_harness.payment_service import Arrival, PaymentService
from halter_harness.scripted_model import ScriptedModel

# What `halter resume` exits with when the session had already ended.
_NOTHING_TO_RESUME = 2
# What the session's calls do, by the first word of their ids.
_CALL_KINDS = {"pay": "a payment", "edit": "an edit", "write": "a file command"}


@dataclass(frozen=True)
class KillPoint:
    """A place to kill Halter: a name of its own and the kind of place, one row of the table.

    `call` is the payment whose request Halter is killed on, or None when Halter ends itself at
    the line that `name` gives in the form `HALTER_CRASH_AT` takes.
    """

    name: str
    kind: str
    call: str | None


@dataclass(frozen=True)
class PointResult:
    """What was found at one kill point: the payments made by the time of the kill, and after the
    resume the payment calls with an unknown result, the payments made exactly once and the rules
    that broke. When the session could not be killed or resumed, `broken` says why and the counts
    are 0."""

    point: str
    kind: str
    paid_at_kill: int
    unknown_and_paid: int
    unknown_and_not_paid: int
    paid_once: int
    broken: tuple[str, ...]


def kill_points(halter: Path, folder: Path) -> list[KillPoint]:
    """Run the session once with no kill, in `folder`, and give every point to kill it at.

    Raises SessionFailed when that run ends badly or breaks a rule, since no kill could then be
    blamed for it.
    """
    folder.mkdir(parents=True)
    with (
        PaymentService(folder / "ledger.jsonl", lambda _: None) as service,
        ScriptedModel(script(service.url)) as model,
    ):
        session = Session(halter, folder, model.base_url, service.host)
        session.set_up()
        status = session.run(None)
        if status != 0:
            raise SessionFailed(f"with no kill Halter exits with {status}: see {folder}/run.log")
        record, ledger = session.record(), service.ledger()
        broken = broken_rules(record, ledger, service.arrivals()) + _wrong_files(session.workspace)
    if broken or [line.payment for line in ledger] != list(PAYMENTS):
        raise SessionFailed(f"with no kill the session pays {ledger} and breaks {broken}")
    lines = [
        KillPoint(f"{side}:{line['seq']}", f"just {side} {_what(line)}", None)
        for line in record[1:]
        for side in ("before", "after")
    ]
    requests = [
        KillPoint(f"during:{line.call}", "while a payment's request is on its way", line.call)
        for line in ledger
    ]
    return lines + requests


def _what(line: dict[str, Any]) -> str:
    """The kind of a record line, with what its call does for a line about a call."""
    call = line.get("call_id")
    return line["type"] + (f" of {_CALL_KINDS[call.split('_')[0]]}" if call else "")


def at_point(halter: Path, folder: Path, point: KillPoint) -> PointResult:
    """Run the session in `folder`, kill it at `point`, resume it and check the rules."""
    try:
        return _killed_and_resumed(halter, folder, point)
    except SessionFailed as error:
        return PointResult(point.name, point.kind, 0, 0, 0, 0, (str(error),))


def _killed_and_resumed(halter: Path, folder: Path, point: KillPoint) -> PointResult:
    folder.mkdir(parents=True)
    paid_by_then: list[int] = []

    def kill_on_its_request(arrival: Arrival) -> None:
        if arrival.call == point.call:
            paid_by_then.append(len(service.ledger()))
            session.kill()

    with (
        PaymentService(folder / "ledger.jsonl", kill_on_its_request) as service,
        ScriptedModel(script(service.url)) as model,
    ):
        session = Session(halter, folder, model.base_url, service.host)
        session.set_up()
        status = session.run(point.name if point.call is None else None)
        if status >= 0:
            raise SessionFailed("Halter was not killed. Was it built with its crash points?")
        # Reading the ledger waits for the payment that was on its way, so the resume finds it.
        paid_at_exit = len(service.ledger())
        files_at_exit = {path.name for path in session.workspace.iterdir()}
        ended_already = session.record()[-1]["type"] == "prompt_ended"
        resumed = session.resume()
        record, ledger = session.record(), service.ledger()
        broken = broken_rules(record, ledger, service.arrivals())
    if resumed != (_NOTHING_TO_RESUME if ended_already else 0):
        broken.append(f"the resume exits with {resumed}")
    broken += wrong_file_lists(record, FILES_MADE, files_at_exit)
    broken += model.problems + _wrong_files(session.workspace)
    paid_by = {line.call for line in ledger}
    doubted = [call for call in in_doubt(record) if call.startswith("pay_")]
    times = Counter(line.payment for line in ledger)
    broken += [f"{name} was paid {times[name]} times" for name in PAYMENTS if times[name] != 1]
    return PointResult(
        point=point.name,
        kind=point.kind,
        paid_at_kill=paid_by_then[0] if paid_by_then else paid_at_exit,
        unknown_and_paid=sum(call in paid_by for call in doubted),
        unknown_and_not_paid=sum(call not in paid_by for call in doubted),
        paid_once=sum(times[name] == 1 for name in PAYMENTS),
        broken=tuple(broken),
    )


def _wrong_files(workspace: Path) -> list[str]:
    """The workspace's files that don't hold what the whole session leaves in them."""
    found = {
        path.name: path.read_text(encoding="utf-8") if path.is_file() else "no text: not a file"
        for path in workspace.iterdir()
    }
    names = sorted(found.keys() | FILES_AFTER.keys())
    return [
        f"{name} holds {found.get(name)!r}"
        for name in names
        if found.get(name) != FILES_AFTER.get(name)
    ]


def table(results: Iterable[PointResult]) -> str:
    """The results as a Markdown table with one row for each kind of kill point."""
    by_kind: dict[str, list[PointResult]] = {}
    for result in results:
        by_kind.setdefault(result.kind, []).append(result)
    rows = [
        "| Killed | Points | Paid at the kill | Unknown, had paid | Unknown, had not paid "
        "| Every payment made once | A rule broke |",
        "|---|---|---|---|---|---|---|",
    ]
    for kind, points in by_kind.items():
        paid = [result.paid_at_kill for result in points]
        cells = (
            kind,
            len(points),
            f"{min(paid)} to {max(paid)}",
            sum(result.unknown_and_paid for result in points),
            sum(result.unknown_and_not_paid for result in points),
            sum(result.paid_once == len(PAYMENTS) for result in points),
            sum(bool(result.broken) for result in points),
        )
        rows.append("| " + " | ".join(map(str, cells)) + " |")
    return "\n".join(rows)


def main(argv: Sequence[str] | None = None) -> int:
    """Print the crash table. Exit 0 when every rule held at every point and each payment was made
    once, 1 when one didn't or the session goes wrong even with no kill."""
    parser = argparse.ArgumentParser(
        prog="halter-crash-table",
        description="Kill Halter at every point of a scripted session and count its payments.",
    )
    parser.add_argument(
        "--halter", type=Path, required=True, help="a halter binary built with crash-points"
    )
    parser.add_argument(
        "--out", type=Path, required=True, help="a new folder for the sessions and the results"
    )
    parser.add_argument(
        "--at-once", type=int, default=os.cpu_count() or 1, help="sessions run side by side"
    )
    arguments = parser.parse_args(argv)
    if arguments.out.exists():
        parser.error(f"{arguments.out} is there already")
    halter, out = arguments.halter.resolve(), arguments.out.resolve()
    try:
        points = kill_points(halter, out / "no-kill")
    except SessionFailed as error:
        print(f"halter-crash-table: {error}", file=sys.stderr)
        return 1
    with ThreadPoolExecutor(arguments.at_once) as pool:
        results = list(
            pool.map(
                lambda point: at_point(halter, out / point.name.replace(":", "-"), point), points
            )
        )
    lines = "".join(json.dumps(asdict(result)) + "\n" for result in results)
    (out / "points.jsonl").write_text(lines, encoding="utf-8")
    print(table(results))
    for result in results:
        for text in result.broken:
            print(f"{result.point}: {text}")
    held = not any(result.broken for result in results)
    print(f"\n{len(results)} kill points. {'Every rule held.' if held else 'A rule broke.'}")
    return 0 if held else 1


if __name__ == "__main__":
    sys.exit(main())
