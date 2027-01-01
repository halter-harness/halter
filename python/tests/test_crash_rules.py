"""Tests for the crash table's rules: a made-up session that keeps them all, then one break each."""

from datetime import UTC, datetime
from typing import Any

import pytest

from halter_harness.crash_rules import broken_rules, in_doubt, results, wrong_file_lists
from halter_harness.payment_service import Arrival, LedgerLine

USED = {"input_tokens": 10, "cache_read_tokens": 4, "cache_write_tokens": 2, "output_tokens": 1}
TOTAL = {key: 2 * used for key, used in USED.items()}
# The second in which the made-up record's lines were written.
NINE = datetime(2026, 12, 22, 9, tzinfo=UTC).timestamp()

Record = list[dict[str, Any]]


def session() -> tuple[Record, list[LedgerLine], list[Arrival]]:
    """A payment that was cut off after it was made, then an edit, with the end's totals."""
    lines: Record = [
        {"type": "session_started"},
        {"type": "assistant_message", "usage": dict(USED), "cost_usd": 0.1},
        {"type": "tool_call_started", "call_id": "pay", "name": "shell"},
        {"type": "session_resumed", "calls_in_doubt": ["pay"]},
        {"type": "tool_call_finished", "call_id": "pay", "status": "unknown"},
        {"type": "assistant_message", "usage": dict(USED), "cost_usd": 0.2},
        {"type": "tool_call_started", "call_id": "edit", "name": "edit"},
        {"type": "tool_call_finished", "call_id": "edit", "status": "completed"},
        {
            "type": "prompt_ended",
            "session_totals": {"turns": 2, "usage": dict(TOTAL), "cost_usd": 0.30000000000000004},
        },
    ]
    for seq, line in enumerate(lines):
        line |= {"seq": seq, "parent": seq - 1 if seq else None, "ts": "2026-12-22T09:00:00.000Z"}
    return lines, [LedgerLine("p1", "pay", NINE + 0.5)], [Arrival("POST", "p1", "pay")]


def test_a_session_that_kept_every_rule_breaks_none() -> None:
    assert broken_rules(*session()) == []


def test_the_results_and_the_calls_in_doubt_are_read_from_the_record() -> None:
    record, _ledger, _arrivals = session()
    assert results(record) == {"pay": ["unknown"], "edit": ["completed"]}
    assert in_doubt(record) == ["pay"]


def test_a_payment_made_before_its_start_line_breaks_a_rule() -> None:
    record, _ledger, arrivals = session()
    assert broken_rules(record, [LedgerLine("p1", "pay", NINE - 1)], arrivals) == [
        "p1 was paid by pay with no start line before it"
    ]


def test_a_payment_by_a_call_that_never_started_breaks_a_rule() -> None:
    record, ledger, arrivals = session()
    assert broken_rules(record, [*ledger, LedgerLine("p2", "x", NINE)], arrivals) == [
        "p2 was paid by x with no start line before it",
        "x paid p2 and its result is missing",
    ]


def test_a_call_that_reached_the_service_twice_breaks_a_rule() -> None:
    record, ledger, arrivals = session()
    assert broken_rules(record, ledger, arrivals * 2) == ["pay sent POST p1 2 times"]


def test_a_look_and_a_payment_by_one_call_are_not_a_repeat() -> None:
    record, ledger, arrivals = session()
    assert broken_rules(record, ledger, [Arrival("GET", "p1", "pay"), *arrivals]) == []


def test_a_request_from_a_call_that_never_started_breaks_a_rule() -> None:
    record, ledger, arrivals = session()
    assert broken_rules(record, ledger, [*arrivals, Arrival("GET", "p1", "x")]) == [
        "x sent GET p1 and never started"
    ]


@pytest.mark.parametrize("status", ["failed", "not_run"])
def test_a_paid_call_recorded_as_not_done_breaks_a_rule(status: str) -> None:
    record, ledger, arrivals = session()
    record[4]["status"] = status
    assert broken_rules(record, ledger, arrivals) == [
        f"pay paid p1 and its result is {status}",
        f"pay has the results ['{status}'] and not one unknown",
    ]


def test_a_paid_call_with_no_result_breaks_a_rule() -> None:
    record, ledger, arrivals = session()
    record[4]["call_id"] = "edit"
    assert "pay paid p1 and its result is missing" in broken_rules(record, ledger, arrivals)


@pytest.mark.parametrize(
    ("line", "change", "broken"),
    [
        (4, {"status": "completed"}, "pay has the results ['completed'] and not one unknown"),
        (3, {"calls_in_doubt": []}, "pay has the results ['unknown'] and not one completed"),
        (7, {"status": "unknown"}, "edit has the results ['unknown'] and not one completed"),
        (
            8,
            {"type": "context_cleared"},
            "the record ends with context_cleared and not with the prompt's end",
        ),
        (5, {"seq": 6}, "line 5 says it is 6 after 4"),
        (5, {"parent": 3}, "line 5 says it is 5 after 3"),
        (0, {"parent": 0}, "line 0 says it is 0 after 0"),
        (1, {"cost_usd": 0.2}, "the totals say $0.30000000000000004 and the lines add up to $0.4"),
        (1, {"type": "model_call_failed"}, "the totals say 2 turns and the record holds 1 replies"),
        # Its tokens and cost still count, so only the number of turns is wrong.
        (1, {"type": "notes_written"}, "the totals say 2 turns and the record holds 1 replies"),
        (1, {"type": "part_titled"}, "the totals say 2 turns and the record holds 1 replies"),
        (
            8,
            {"type": "turn_started"},
            "the record ends with turn_started and not with the prompt's end",
        ),
    ],
)
def test_one_changed_line_breaks_its_rule(line: int, change: dict[str, Any], broken: str) -> None:
    record, ledger, arrivals = session()
    record[line] |= change
    assert broken_rules(record, ledger, arrivals) == [broken]


@pytest.mark.parametrize("key", list(USED))
@pytest.mark.parametrize("more", [1, -1])
def test_a_total_that_is_not_the_sum_breaks_a_rule(key: str, more: int) -> None:
    record, ledger, arrivals = session()
    record[1]["usage"][key] += more
    assert broken_rules(record, ledger, arrivals) == [
        f"the totals say {TOTAL[key]} {key} and the lines add up to {TOTAL[key] + more}"
    ]


def test_too_few_turns_in_the_totals_break_a_rule() -> None:
    record, ledger, arrivals = session()
    record[-1]["session_totals"]["turns"] = 1
    assert broken_rules(record, ledger, arrivals) == [
        "the totals say 1 turns and the record holds 2 replies"
    ]


def test_a_payment_in_the_millisecond_of_its_start_line_came_after_it() -> None:
    record, _ledger, arrivals = session()
    assert broken_rules(record, [LedgerLine("p1", "pay", NINE)], arrivals) == []


def test_an_edit_that_was_cut_off_is_settled_as_completed() -> None:
    record, ledger, arrivals = session()
    record[3]["calls_in_doubt"] = ["pay", "edit"]
    assert broken_rules(record, ledger, arrivals) == []


def test_a_failed_call_with_no_reported_use_counts_as_nothing() -> None:
    record, ledger, arrivals = session()
    record[1] |= {"type": "model_call_failed", "usage": None, "cost_usd": None}
    record[-1]["session_totals"] = {"turns": 1, "usage": dict(USED), "cost_usd": 0.2}
    assert broken_rules(record, ledger, arrivals) == []


def test_what_a_failed_or_stopped_call_used_counts_in_the_totals() -> None:
    for kind in ("model_call_failed", "model_call_stopped"):
        record, ledger, arrivals = session()
        record[1]["type"] = kind
        record[-1]["session_totals"]["turns"] = 1
        assert broken_rules(record, ledger, arrivals) == []


NO_FILE = "No file that Halter tracks changed between its start and now."
MADE = 'Changed on disk between its start and now: "made.txt" (created).'


def cut_off_command(output: str) -> Record:
    """The made-up session with `output` as the result of the command that was cut off."""
    record, _ledger, _arrivals = session()
    record[4]["output"] = f"It may have run.\n{output}\nCheck first."
    record[7]["output"] = "The edit was made."
    return record


@pytest.mark.parametrize(
    ("said", "files_made", "there_at_exit"),
    [
        (NO_FILE, {}, {"notes.md"}),
        (MADE, {"pay": "made.txt"}, {"made.txt"}),
        (MADE, {"pay": "made.txt"}, {"notes.md"}),
        (NO_FILE, {"pay": "made.txt"}, {"notes.md"}),
    ],
)
def test_a_true_list_of_changed_files_is_not_wrong(
    said: str, files_made: dict[str, str], there_at_exit: set[str]
) -> None:
    assert wrong_file_lists(cut_off_command(said), files_made, there_at_exit) == []


@pytest.mark.parametrize(
    ("said", "files_made", "true"),
    [
        (NO_FILE, {"pay": "made.txt"}, MADE),
        (MADE, {}, NO_FILE),
        ("Halter has no list.", {}, NO_FILE),
        (MADE.replace('"made', '"notes.md" (changed), "made'), {"pay": "made.txt"}, MADE),
    ],
)
def test_a_wrong_list_of_changed_files_is_named(
    said: str, files_made: dict[str, str], true: str
) -> None:
    assert wrong_file_lists(cut_off_command(said), files_made, {"made.txt"}) == [
        f"pay is unknown and does not say: {true}"
    ]


def test_a_cut_off_command_with_no_file_yet_may_be_told_either() -> None:
    [wrong] = wrong_file_lists(cut_off_command("Halter has no list."), {"pay": "made.txt"}, set())
    assert wrong.endswith(f": {NO_FILE} or {MADE}")


def test_only_an_unknown_result_needs_a_list_of_files() -> None:
    record = cut_off_command("exit code 0")
    record[4]["status"] = "completed"
    assert wrong_file_lists(record, {}, set()) == []

    record[7]["status"] = "unknown"
    [wrong] = wrong_file_lists(record, {}, set())
    assert wrong.startswith(f"{record[7]['call_id']} is unknown")
