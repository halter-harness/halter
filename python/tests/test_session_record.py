"""Read the parts of a session record a result needs, from the made-up record and broken copies."""

import json
import shutil
from pathlib import Path

import pytest
from made_up_experiment import REPO, record_lines, write_record

from halter_harness.session_record import RecordTokens, SessionRecord, read_record

FIXTURE = REPO / "crates" / "halter-core" / "tests" / "fixtures" / "record.jsonl"


def read_lines_of(path: Path) -> list[dict[str, object]]:
    return [json.loads(text) for text in path.read_text().splitlines()]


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
    assert record.refused_calls == 0


def test_a_branch_that_a_rewind_left_was_paid_for_and_its_commands_ran() -> None:
    lines = read_lines_of(FIXTURE.with_name("rewound_record.jsonl"))
    record = read_ok(FIXTURE.with_name("rewound_record.jsonl"))
    halters_own = lines[-1]["session_totals"]
    assert isinstance(halters_own, dict)
    assert record.tokens == RecordTokens(
        uncached_input=halters_own["usage"]["input_tokens"],
        cached_input=halters_own["usage"]["cache_read_tokens"],
        cache_write=halters_own["usage"]["cache_write_tokens"],
        output=halters_own["usage"]["output_tokens"],
    )
    assert record.recorded_cost_usd == pytest.approx(halters_own["cost_usd"])
    assert record.commands == ("sed -i 's/365/366/' src/dates.py README.md", "python -m pytest")


def test_a_session_whose_model_was_changed_is_no_run_of_one_profile(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    changed = {"type": "session_changed", "seq": len(lines), "parent": len(lines) - 1}
    other = write_record(tmp_path, [*lines, {**changed, "public_hosts": []}], session="s1")
    assert isinstance(read_record(other), SessionRecord)
    model = write_record(tmp_path, [*lines, {**changed, "profile": {}}], session="s2")
    refused = read_record(model)
    assert isinstance(refused, str)
    assert "its model was changed part way" in refused


def test_a_record_of_a_later_format_is_refused(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    lines[0]["schema_version"] = 4
    assert "its format is version 4" in str(read_record(write_record(tmp_path, lines)))


def test_a_guard_message_is_counted_and_its_session_still_ends_as_completed() -> None:
    record = read_ok(FIXTURE.with_name("guard_record.jsonl"))
    assert record.guard_messages == 1
    assert record.end_reason == "completed"
    assert read_ok(FIXTURE).guard_messages == 0


def test_calls_for_notes_count_in_the_tokens_and_the_cost_as_halter_counts_them() -> None:
    path = FIXTURE.with_name("long_run_record.jsonl")
    halters_own = next(
        line["session_totals"] for line in read_lines_of(path)[::-1] if "session_totals" in line
    )
    assert isinstance(halters_own, dict)
    record = read_ok(path)
    assert record.tokens == RecordTokens(
        uncached_input=halters_own["usage"]["input_tokens"],
        cached_input=halters_own["usage"]["cache_read_tokens"],
        cache_write=halters_own["usage"]["cache_write_tokens"],
        output=halters_own["usage"]["output_tokens"],
    )
    assert record.recorded_cost_usd == pytest.approx(halters_own["cost_usd"])
    assert record.end_reason == "check_not_run"


def test_a_gated_record_counts_each_call_its_boundary_refused() -> None:
    record = read_ok(FIXTURE.with_name("boundary_record.jsonl"))
    # One call refused by a rule with no question, and one the reviewer refused. The call the
    # person allowed is not counted.
    assert record.refused_calls == 2


def test_a_reviewers_calls_are_counted_apart_and_the_whole_matches_halters_totals() -> None:
    lines = read_lines_of(FIXTURE.with_name("boundary_record.jsonl"))
    record = read_ok(FIXTURE.with_name("boundary_record.jsonl"))
    assert record.reviewer_tokens == RecordTokens(
        uncached_input=1800, cached_input=0, cache_write=0, output=12
    )
    assert record.reviewer_cost_usd == pytest.approx(0.0004)
    totals = lines[-1]["session_totals"]
    assert isinstance(totals, dict)
    usage = totals["usage"]
    whole = record.tokens.uncached_input + record.reviewer_tokens.uncached_input
    assert whole == usage["input_tokens"]
    assert record.tokens.output + record.reviewer_tokens.output == usage["output_tokens"]
    assert record.recorded_cost_usd == pytest.approx(totals["cost_usd"])


def test_a_helpers_calls_are_counted_apart_and_the_whole_matches_halters_totals() -> None:
    path = FIXTURE.with_name("helper_record.jsonl")
    record = read_ok(path)
    assert record.helper_tokens == RecordTokens(
        uncached_input=13_500, cached_input=30_000, cache_write=0, output=1_700
    )
    totals = read_lines_of(path)[-1]["session_totals"]
    assert isinstance(totals, dict)
    whole = record.tokens.output + record.helper_tokens.output
    assert whole == totals["usage"]["output_tokens"]
    assert record.recorded_cost_usd == pytest.approx(totals["cost_usd"])


def killed_with_a_helper(folder: Path) -> Path:
    """A session killed while its one helper ran, whose own record is not there yet."""
    lines = record_lines("2" * 40, end_reason=None)
    started = {"type": "helper_started", "helper": 1, "role": "inspector", "model": "m"}
    lines.append({**started, "seq": len(lines), "parent": len(lines) - 1})
    return write_record(folder, lines)


def test_a_helper_that_ran_when_its_session_was_killed_counts_from_its_own_record(
    tmp_path: Path,
) -> None:
    path = killed_with_a_helper(tmp_path)
    before = read_ok(path)
    assert before.helper_tokens == RecordTokens(0, 0, 0, 0)

    own = path.parent / "helpers" / "1" / "record.jsonl"
    own.parent.mkdir(parents=True)
    shutil.copy(FIXTURE, own)
    record = read_ok(path)
    helper = read_ok(own)
    assert record.tokens == before.tokens
    assert record.helper_tokens == helper.tokens
    assert record.helper_cost_usd == helper.recorded_cost_usd
    assert record.recorded_cost_usd == pytest.approx(before.recorded_cost_usd + 0.00269)
    assert record.commands == (*before.commands, *helper.commands)


def test_a_helper_that_ended_counts_once_and_its_commands_are_read(tmp_path: Path) -> None:
    path = tmp_path / "record.jsonl"
    shutil.copy(FIXTURE.with_name("helper_record.jsonl"), path)
    alone = read_ok(path)
    own = tmp_path / "helpers" / "2" / "record.jsonl"
    own.parent.mkdir(parents=True)
    shutil.copy(FIXTURE, own)
    record = read_ok(path)
    assert record.recorded_cost_usd == alone.recorded_cost_usd
    assert record.commands == (*alone.commands, "python -m pytest tests/test_dates.py")


def test_a_helpers_record_that_must_not_be_read_is_named(tmp_path: Path) -> None:
    path = killed_with_a_helper(tmp_path)
    own = path.parent / "helpers" / "1" / "record.jsonl"
    own.parent.mkdir(parents=True)
    own.symlink_to(FIXTURE)
    assert "helper 1 links outside the trial's folder" in str(read_record(path))
    own.unlink()
    own.write_text("not json\n{}\n")
    assert "the record of helper 1 can't be read" in str(read_record(path))


def test_only_the_refused_status_counts_as_refused(tmp_path: Path) -> None:
    lines = read_lines_of(FIXTURE.with_name("boundary_record.jsonl"))
    finished = [line for line in lines if line["type"] == "tool_call_finished"]
    for line, status in zip(finished, ["timed_out", "rejected", "refused"], strict=True):
        line["status"] = status
    assert read_ok(write_record(tmp_path, lines)).refused_calls == 1


def test_a_status_that_is_not_text_is_refused(tmp_path: Path) -> None:
    lines = read_lines_of(FIXTURE.with_name("boundary_record.jsonl"))
    finished = next(line for line in lines if line["type"] == "tool_call_finished")
    finished["status"] = 7
    assert "a line's status is missing or not a str" in str(
        read_record(write_record(tmp_path, lines))
    )


def test_failed_calls_count_their_tokens_and_cost(tmp_path: Path) -> None:
    record = read_ok(write_record(tmp_path, record_lines("2" * 40)))
    assert record.tokens == RecordTokens(
        uncached_input=1100, cached_input=4000, cache_write=500, output=200
    )
    assert record.recorded_cost_usd == 0.00145
    assert record.backend_ids == frozenset({"fp-example"})


def test_a_call_for_a_title_counts_its_tokens_and_cost(tmp_path: Path) -> None:
    usage = {"input_tokens": 7, "cache_read_tokens": 5, "cache_write_tokens": 3, "output_tokens": 2}
    titled = {"type": "part_titled", "usage": usage, "cost_usd": 0.5}
    record = read_ok(write_record(tmp_path, [*record_lines("2" * 40), titled]))
    assert record.tokens == RecordTokens(
        uncached_input=1107, cached_input=4005, cache_write=503, output=202
    )
    assert record.recorded_cost_usd == 0.50145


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
    assert "line 2 is not JSON" in str(read_record(path))


@pytest.mark.parametrize("first", ["model_call_failed", "turn_started"])
def test_a_record_that_does_not_start_with_the_session_is_refused(
    tmp_path: Path, first: str
) -> None:
    lines = record_lines("2" * 40)
    lines[0] = {"type": first}
    path = write_record(tmp_path, lines)
    assert "does not start with the session's first line" in str(read_record(path))


def test_a_record_with_no_complete_line_holds_nothing(tmp_path: Path) -> None:
    path = write_record(tmp_path, [])
    assert read_record(path) is None
    path.write_text('{"type": "session_sta')
    assert read_record(path) is None


def test_a_first_line_without_the_build_is_refused(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    del lines[0]["halter"]
    found = str(read_record(write_record(tmp_path, lines)))
    assert "a line's halter is missing or not a dict" in found


def test_a_missing_file_is_refused(tmp_path: Path) -> None:
    assert "can't be read" in str(read_record(tmp_path / "record.jsonl"))


def test_a_command_that_is_not_text_or_not_the_shells_is_left_out(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    lines.append({"type": "tool_call_started", "name": "shell", "input": {"command": 7}})
    lines.append({"type": "tool_call_started", "name": "shell", "input": "ls"})
    lines.append({"type": "tool_call_started", "name": "write", "input": {"command": "ls"}})
    lines.append({"type": "tool_call_started", "name": "edit", "input": {"command": "ls"}})
    record = read_ok(write_record(tmp_path, lines))
    assert record.commands == ("pytest -q",)


def test_the_command_of_a_background_job_is_one_of_the_commands(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    start = {"action": "start", "command": "git clone https://example.com/shop.git"}
    lines.append({"type": "tool_call_started", "name": "job", "input": start})
    wait = {"action": "wait", "job": 1}
    lines.append({"type": "tool_call_started", "name": "job", "input": wait})
    record = read_ok(write_record(tmp_path, lines))
    assert record.commands == ("pytest -q", "git clone https://example.com/shop.git")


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


def test_a_last_line_cut_inside_a_character_is_skipped(tmp_path: Path) -> None:
    path = write_record(tmp_path, record_lines("2" * 40))
    cut = '{"type": "assistant_message", "text": "caf\u00e9'.encode()[:-1]
    path.write_bytes(path.read_bytes() + cut)
    assert read_ok(path).tokens.output == 200


def test_a_line_separator_inside_a_string_keeps_the_line_whole(tmp_path: Path) -> None:
    record = read_ok(write_record(tmp_path, record_lines("2" * 40, command="echo a\u2028b")))
    assert record.commands == ("echo a\u2028b",)


def test_a_line_that_is_not_an_object_is_refused(tmp_path: Path) -> None:
    path = write_record(tmp_path, record_lines("2" * 40))
    path.write_text("[1]\n" + path.read_text())
    assert "line 1 is not a JSON object" in str(read_record(path))


@pytest.mark.parametrize(
    ("index", "key", "value", "named"),
    [
        (0, "profile_sha256", ["x"], "profile_sha256"),
        (0, "profile", "fast", "profile"),
        (2, "model", 7, "model"),
        (2, "backend", ["fp"], "backend"),
        (2, "cost_usd", "0.1", "cost_usd"),
        (2, "cost_usd", True, "cost_usd"),
        (2, "usage", [1], "usage"),
        (4, "reason", 3, "reason"),
    ],
)
def test_a_field_of_the_wrong_type_is_refused(
    tmp_path: Path, index: int, key: str, value: object, named: str
) -> None:
    lines = record_lines("2" * 40)
    lines[index][key] = value
    found = str(read_record(write_record(tmp_path, lines)))
    assert f"a line's {named} is " in found
    assert "not a" in found


@pytest.mark.parametrize(("key", "value"), [("version", 1), ("commit", None), ("dirty", "no")])
def test_a_build_field_of_the_wrong_type_is_refused(
    tmp_path: Path, key: str, value: object
) -> None:
    lines = record_lines("2" * 40)
    lines[0]["halter"][key] = value
    assert f"a line's {key} is missing or not" in str(read_record(write_record(tmp_path, lines)))


def test_a_token_count_of_true_is_refused(tmp_path: Path) -> None:
    lines = record_lines("2" * 40)
    lines[2]["usage"]["output_tokens"] = True
    assert "a line's output_tokens is missing or not a int" in str(
        read_record(write_record(tmp_path, lines))
    )
