"""The rules that must hold after a session was killed and resumed, checked against its record, the
payment ledger and the requests that reached the payment service.
"""

import math
from collections import Counter
from collections.abc import Collection, Iterator, Mapping, Sequence
from datetime import datetime
from typing import Any

from halter_harness.payment_service import Arrival, LedgerLine

Record = Sequence[dict[str, Any]]

# The results of a call that may have reached the service.
_MAY_HAVE_RUN = ("completed", "unknown")
# What the result of a command that was cut off says when no file changed.
_NOTHING_CHANGED = "No file that Halter tracks changed between its start and now."
# The lines that carry what a model call used.
_USAGE_LINES = (
    "assistant_message",
    "model_call_failed",
    "model_call_stopped",
    "notes_written",
    "part_titled",
)
_USAGE_KEYS = ("input_tokens", "cache_read_tokens", "cache_write_tokens", "output_tokens")


def broken_rules(
    record: Record, ledger: Sequence[LedgerLine], arrivals: Sequence[Arrival]
) -> list[str]:
    """What broke a rule in a session that was killed and resumed to its end, one text each."""
    return [
        *_payments_with_no_start(record, ledger),
        *_calls_sent_again(record, arrivals),
        *_payments_denied(record, ledger),
        *_calls_with_the_wrong_result(record),
        *_misplaced_lines(record),
        *_wrong_totals(record),
    ]


def wrong_file_lists(
    record: Record, files_made: Mapping[str, str], there_at_exit: Collection[str]
) -> list[str]:
    """What the results of the commands that were cut off say wrongly about the files they changed.

    `files_made` gives the one file a command makes, by call id, and any other command changes
    none. `there_at_exit` names the files that were there once Halter was dead. A command lives on
    for a moment after that, so when its file was not there yet, either answer may be true.
    """
    wrong: list[str] = []
    for line in _lines(record, "tool_call_finished"):
        if line["status"] != "unknown":
            continue
        made = files_made.get(line["call_id"])
        true = [] if made in there_at_exit else [_NOTHING_CHANGED]
        if made is not None:
            true.append(f'Changed on disk between its start and now: "{made}" (created).')
        if not any(text in line["output"].splitlines() for text in true):
            wrong.append(f"{line['call_id']} is unknown and does not say: {' or '.join(true)}")
    return wrong


def results(record: Record) -> dict[str, list[str]]:
    """The status of each result a call got, by call id."""
    found: dict[str, list[str]] = {}
    for line in _lines(record, "tool_call_finished"):
        found.setdefault(line["call_id"], []).append(line["status"])
    return found


def in_doubt(record: Record) -> list[str]:
    """The calls a resume found started and with no result."""
    return [call for line in _lines(record, "session_resumed") for call in line["calls_in_doubt"]]


def _lines(record: Record, kind: str) -> Iterator[dict[str, Any]]:
    return (line for line in record if line["type"] == kind)


def _payments_with_no_start(record: Record, ledger: Sequence[LedgerLine]) -> Iterator[str]:
    """Every payment has a line that says its call started, written before the payment."""
    started = {
        line["call_id"]: datetime.fromisoformat(line["ts"]).timestamp()
        for line in _lines(record, "tool_call_started")
    }
    for payment in ledger:
        at = started.get(payment.call)
        if at is None or at > payment.at:
            yield f"{payment.payment} was paid by {payment.call} with no start line before it"


def _calls_sent_again(record: Record, arrivals: Sequence[Arrival]) -> Iterator[str]:
    """No call reaches the service twice in the same way, and none that did not start."""
    started = {line["call_id"] for line in _lines(record, "tool_call_started")}
    for arrival, times in Counter(arrivals).items():
        if times > 1:
            yield f"{arrival.call} sent {arrival.method} {arrival.payment} {times} times"
        if arrival.call not in started:
            yield f"{arrival.call} sent {arrival.method} {arrival.payment} and never started"


def _payments_denied(record: Record, ledger: Sequence[LedgerLine]) -> Iterator[str]:
    """A call that made its payment is never recorded as failed or as not run."""
    said = results(record)
    for payment in ledger:
        for status in said.get(payment.call, ["missing"]):
            if status not in _MAY_HAVE_RUN:
                yield f"{payment.call} paid {payment.payment} and its result is {status}"


def _calls_with_the_wrong_result(record: Record) -> Iterator[str]:
    """Each call that started has one result, which is unknown for a command that was cut off and
    only then."""
    names = {line["call_id"]: line["name"] for line in _lines(record, "tool_call_started")}
    said = results(record)
    doubted = in_doubt(record)
    for call, name in names.items():
        expected = "unknown" if name == "shell" and call in doubted else "completed"
        if said.get(call) != [expected]:
            yield f"{call} has the results {said.get(call, [])} and not one {expected}"


def _misplaced_lines(record: Record) -> Iterator[str]:
    """Each line stands at its own position and follows the line before it."""
    for position, line in enumerate(record):
        parent = position - 1 if position else None
        if (line["seq"], line["parent"]) != (position, parent):
            yield f"line {position} says it is {line['seq']} after {line['parent']}"


def _wrong_totals(record: Record) -> Iterator[str]:
    """The last line's session totals are the sum of what the lines say was used."""
    if record[-1]["type"] != "prompt_ended":
        yield f"the record ends with {record[-1]['type']} and not with the prompt's end"
        return
    totals = record[-1]["session_totals"]
    used = [line for line in record if line["type"] in _USAGE_LINES]
    for key in _USAGE_KEYS:
        added = sum(line["usage"][key] for line in used if line["usage"])
        if totals["usage"][key] != added:
            yield f"the totals say {totals['usage'][key]} {key} and the lines add up to {added}"
    replies = sum(line["type"] == "assistant_message" for line in used)
    if totals["turns"] != replies:
        yield f"the totals say {totals['turns']} turns and the record holds {replies} replies"
    # A call the server reported no use for has none in its line, and counts as nothing.
    cost = sum(line["cost_usd"] or 0 for line in used)
    if not math.isclose(totals["cost_usd"], cost, rel_tol=1e-9, abs_tol=1e-12):
        yield f"the totals say ${totals['cost_usd']} and the lines add up to ${cost}"
