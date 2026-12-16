"""Read the parts of a session record a result needs, from the made-up record and broken copies."""

import json
from pathlib import Path

from made_up_experiment import REPO, record_lines, write_record

from halter_harness.session_record import RecordTokens, SessionRecord, read_record

FIXTURE = REPO / "crates" / "halter-core" / "tests" / "fixtures" / "record.jsonl"


def read_ok(path: Path) -> SessionRecord:
    record = read_record(path)
    assert isinstance(record, SessionRecord), record
    return record


def test_the_made_up_record_gives_its_build_tokens_and_last_end_reason() -> None:
    record = read_ok(FIXTURE)
    assert (record.version, record.commit, record.dirty) == ("0.1.0", "2" * 40, False)
    assert record.profile_sha256 == "3" * 64
    assert record.profile["model"]["effort"] == "high"
    # Three replies; the failed call before the first spent nothing.
    assert record.tokens == RecordTokens(
        uncached_input=3800, cached_input=5400, cache_write=0, output=260
    )
    assert record.recorded_cost_usd == 0.00269
    # The session's second prompt was cancelled after the first completed.
    assert record.end_reason == "cancelled"
    assert record.models == frozenset({"example-model-1"})
    assert record.backend_ids == frozenset()
    # The edit tool's call is not a command.
    assert record.commands == ("python -m pytest tests/test_dates.py",)


def test_failed_calls_count_their_tokens_and_cost(tmp_path: Path) -> None:
    record = read_ok(write_record(tmp_path, record_lines("2" * 40)))
    assert record.tokens == RecordTokens(
        uncached_input=1100, cached_input=4000, cache_write=500, output=200
    )
    assert record.recorded_cost_usd == 0.00145
    assert record.backend_ids == frozenset({"fp-example"})


def test_a_session_killed_before_any_prompt_ended_has_no_end_reason(tmp_path: Path) -> None:
    record = read_ok(write_record(tmp_path, record_lines("2" * 40, end_reason=None)))
    assert record.end_reason is None


def test_a_last_line_cut_short_by_a_kill_is_skipped(tmp_path: Path) -> None:
    path = write_record(tmp_path, record_lines("2" * 40))
    path.write_text(path.read_text() + '{"type": "assistant_mess')
    assert read_ok(path).tokens.output == 200


def test_a_broken_line_before_the_last_is_refused(tmp_path: Path) -> None:
    path = write_record(tmp_path, record_lines("2" * 40))
    lines = path.read_text().splitlines()
    path.write_text("\n".join([lines[0], "{not json", *lines[1:]]) + "\n")
    assert "line 1 is not JSON" in str(read_record(path))


def test_a_record_that_does_not_start_with_the_session_is_refused(tmp_path: Path) -> None:
    path = write_record(tmp_path, record_lines("2" * 40)[1:])
    assert "does not start with the session's first line" in str(read_record(path))


def test_an_empty_record_is_refused(tmp_path: Path) -> None:
    path = write_record(tmp_path, [])
    assert "does not start with the session's first line" in str(read_record(path))


def test_a_first_line_without_the_build_is_refused(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    del lines[0]["halter"]
    assert "lacks a field the eval tool reads" in str(read_record(write_record(tmp_path, lines)))


def test_a_missing_file_is_refused(tmp_path: Path) -> None:
    assert "can't be read" in str(read_record(tmp_path / "record.jsonl"))


def test_a_command_that_is_not_text_or_not_the_shells_is_left_out(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    lines.append({"type": "tool_call_started", "name": "shell", "input": {"command": 7}})
    lines.append({"type": "tool_call_started", "name": "shell", "input": "ls"})
    lines.append({"type": "tool_call_started", "name": "write", "input": {"command": "ls"}})
    record = read_ok(write_record(tmp_path, lines))
    assert record.commands == ("pytest -q",)


def test_a_usage_of_null_adds_nothing(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    lines.append({"type": "model_call_stopped", "usage": None, "cost_usd": None})
    lines.append(
        {
            "type": "model_call_stopped",
            "usage": {
                "input_tokens": 1,
                "cache_read_tokens": 2,
                "cache_write_tokens": 3,
                "output_tokens": 4,
            },
            "cost_usd": 0.5,
        }
    )
    record = read_ok(write_record(tmp_path, lines))
    assert record.tokens == RecordTokens(1101, 4002, 503, 204)
    assert record.recorded_cost_usd == 0.50145
    assert json.dumps(record.profile)
