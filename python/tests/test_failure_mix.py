"""Tests for counting how sessions end and how tools fail over the jobs of a run."""

import json
import os
from collections import Counter
from pathlib import Path
from typing import Any

import pytest
from made_up_experiment import write_record
from test_job_folder import MadeUpTrial, write_job

from halter_harness.failure_mix import (
    COUNTS,
    CountedSession,
    CountFailed,
    WrongShape,
    count_session,
    main,
    read_sessions,
    shares,
    tables,
)


def started(model: str = "example-model-1") -> dict[str, Any]:
    return {
        "type": "session_started",
        "schema_version": 3,
        "halter": {"version": "0.1.0", "commit": "2" * 40, "dirty": False},
        "profile_sha256": "3" * 64,
        "profile": {"schema_version": 1, "model": {"id": model}},
    }


def reply(*blocks: dict[str, Any], output_tokens: int = 10, reasoning: str = "") -> dict[str, Any]:
    return {
        "type": "assistant_message",
        "blocks": list(blocks),
        "usage": {
            "input_tokens": 5,
            "cache_read_tokens": 0,
            "cache_write_tokens": 0,
            "output_tokens": output_tokens,
        },
        "model": "example-model-1",
        "provider_content": {
            "provider": "openai-compatible",
            "message": {"content": "", "reasoning_content": reasoning},
        },
    }


def text(words: str) -> dict[str, Any]:
    return {"type": "text", "text": words}


def call(call_id: str, name: str, given: Any) -> dict[str, Any]:
    return {"type": "tool_call", "id": call_id, "name": name, "input": given}


def shell(call_id: str, command: str) -> dict[str, Any]:
    return call(call_id, "shell", {"command": command})


def edit(call_id: str, path: str = "a.py") -> dict[str, Any]:
    return call(call_id, "edit", {"path": path, "old_text": "a", "new_text": "b"})


def malformed(call_id: str, name: str = "shell", arguments: str = '{"command": "ls') -> dict:
    return {
        "type": "malformed_tool_call",
        "id": call_id,
        "name": name,
        "arguments": arguments,
        "error": "EOF while parsing a string",
    }


def started_call(call_id: str, name: str, given: Any) -> dict[str, Any]:
    return {"type": "tool_call_started", "call_id": call_id, "name": name, "input": given}


def finished(
    call_id: str, status: str = "completed", output: str = "exit code 0\n", exit_code: Any = 0
) -> dict[str, Any]:
    return {
        "type": "tool_call_finished",
        "call_id": call_id,
        "status": status,
        "output": output,
        "exit_code": exit_code,
    }


def ended(reason: str = "completed") -> dict[str, Any]:
    return {"type": "prompt_ended", "reason": reason}


def session(*lines: dict[str, Any], reason: str | None = "completed") -> list[dict[str, Any]]:
    return [started(), *lines, *([ended(reason)] if reason else [])]


def counted(*lines: dict[str, Any], failed: bool = True, reason: str | None = "completed"):
    return count_session(session(*lines, reason=reason), failed=failed)


# How sessions end


def test_a_failed_session_that_ended_completed_said_done_and_failed() -> None:
    counts = counted(reply(text("Done.")))
    assert counts["graded_sessions"] == 1
    assert counts["failed_sessions"] == 1
    assert counts["completed_and_failed"] == 1


def test_a_passed_session_or_one_cut_by_a_cap_did_not_say_done_and_fail() -> None:
    assert counted(reply(text("Done.")), failed=False)["completed_and_failed"] == 0
    assert counted(reply(text("Done.")), reason="turn_cap")["completed_and_failed"] == 0
    assert counted(reply(text("Done.")), reason=None)["completed_and_failed"] == 0


def test_the_last_prompt_decides_how_the_session_ended() -> None:
    lines = [started(), reply(text("a")), ended("turn_cap"), reply(text("b")), ended("completed")]
    assert count_session(lines, failed=True)["completed_and_failed"] == 1
    lines = [started(), reply(text("a")), ended("completed"), reply(text("b")), ended("turn_cap")]
    assert count_session(lines, failed=True)["completed_and_failed"] == 0


def test_a_failed_session_whose_last_reply_holds_only_white_space_had_an_empty_reply() -> None:
    assert counted(reply(text("Looking.")), reply(text(" \n")))["failed_with_empty_last_reply"] == 1
    assert counted(reply(text("a")), reply())["failed_with_empty_last_reply"] == 1


def test_a_reply_with_text_or_a_call_last_is_not_an_empty_reply() -> None:
    assert counted(reply(), reply(text("Done.")))["failed_with_empty_last_reply"] == 0
    last_calls = counted(reply(text(" ")), reply(shell("c1", "ls")), finished("c1"))
    assert last_calls["failed_with_empty_last_reply"] == 0
    assert counted(reply(text(" "), malformed("m1")))["failed_with_empty_last_reply"] == 0


def test_an_empty_last_reply_counts_only_on_a_failed_session() -> None:
    assert counted(reply(), failed=False)["failed_with_empty_last_reply"] == 0
    assert counted(failed=True)["failed_with_empty_last_reply"] == 0


def test_the_same_call_three_times_in_a_row_on_a_failed_session_is_a_repeat() -> None:
    lines = [reply(shell(f"c{n}", "pytest -q")) for n in range(3)]
    assert counted(*lines)["failed_with_a_call_repeated"] == 1
    assert counted(*lines, failed=False)["failed_with_a_call_repeated"] == 0


def test_calls_in_one_reply_and_malformed_calls_repeat_too() -> None:
    one_reply = reply(shell("c1", "ls"), shell("c2", "ls"), shell("c3", "ls"))
    assert counted(one_reply)["failed_with_a_call_repeated"] == 1
    broken = [reply(malformed(f"m{n}")) for n in range(3)]
    assert counted(*broken)["failed_with_a_call_repeated"] == 1


@pytest.mark.parametrize(
    "commands",
    [
        ["ls", "ls", "pwd", "ls"],
        ["ls", "ls"],
        ["ls", "ls -la", "ls -a"],
        ["ls", "pwd", "ls", "pwd", "ls"],
        ["ls", "pwd", "ls", "ls"],
    ],
)
def test_calls_that_differ_or_break_the_run_are_not_a_repeat(commands: list[str]) -> None:
    lines = [reply(shell(f"c{n}", command)) for n, command in enumerate(commands)]
    assert counted(*lines)["failed_with_a_call_repeated"] == 0


def test_the_same_input_in_another_key_order_is_the_same_call() -> None:
    orders = [{"command": "ls", "timeout": 5}, {"timeout": 5, "command": "ls"}]
    lines = [reply(call(f"c{n}", "shell", orders[n % 2])) for n in range(3)]
    assert counted(*lines)["failed_with_a_call_repeated"] == 1


def test_the_same_input_to_another_tool_breaks_the_run() -> None:
    same = {"command": "ls"}
    lines = [reply(call("c1", "shell", same)), reply(call("c2", "other", same))]
    lines.append(reply(call("c3", "shell", same)))
    assert counted(*lines)["failed_with_a_call_repeated"] == 0


# Tool calls


def test_calls_are_taken_from_replies_so_one_with_no_start_line_counts() -> None:
    counts = counted(reply(shell("c1", "rm -rf /")), finished("c1", "refused", "refused", None))
    assert counts["tool_calls"] == 1
    assert counts["shell_calls"] == 1


def test_a_call_id_used_again_in_a_later_turn_gets_its_own_result() -> None:
    counts = counted(
        reply(shell("call_0", "false")),
        finished("call_0", "completed", "exit code 1\n", 1),
        reply(shell("call_0", "true")),
        finished("call_0"),
    )
    assert counts["shell_calls"] == 2
    assert counts["shell_non_zero_exit"] == 1


def test_a_result_with_no_call_waiting_is_left_out() -> None:
    counts = counted(finished("c9", "completed", "exit code 1\n", 1), reply(shell("c9", "ls")))
    assert counts["shell_non_zero_exit"] == 0


def test_shell_timeouts_and_non_zero_exits_are_counted() -> None:
    counts = counted(
        reply(shell("c1", "sleep 999"), shell("c2", "false"), shell("c3", "true")),
        reply(shell("c4", "true")),
        started_call("c1", "shell", {"command": "sleep 999"}),
        finished("c1", "timed_out", "timed out after 120 s and was stopped", None),
        finished("c2", "completed", "exit code 2\n", 2),
        finished("c3"),
        finished("c4"),
    )
    assert counts["shell_calls"] == 4
    assert counts["shell_timed_out"] == 1
    assert counts["shell_non_zero_exit"] == 1


def test_malformed_and_rejected_calls_are_counted() -> None:
    counts = counted(
        reply(malformed("m1"), call("c1", "write", {"path": "a"}), call("c2", "apply", {})),
        finished("m1", "rejected", "the input is not valid JSON", None),
        finished("c1", "rejected", "there is no tool named write", None),
        finished("c2", "rejected", "there is no tool named apply", None),
    )
    assert counts["tool_calls"] == 3
    assert counts["malformed_calls"] == 1
    assert counts["rejected_calls"] == 3
    assert counts["shell_calls"] == 1
    assert counts["edit_calls"] == 0


@pytest.mark.parametrize(
    ("status", "output", "cause"),
    [
        ("failed", "old_text was not found in a.py", "text_not_found"),
        (
            "failed",
            "old_text appears 2 times in a.py, so add surrounding lines until it matches once",
            "text_found_more_than_once",
        ),
        ("failed", "a.py does not exist", "no_such_file"),
        ("rejected", "the input does not fit the edit tool: missing field `old_text`", None),
        ("failed", "a.py is read-only", "other"),
    ],
)
def test_a_failed_edit_with_no_start_line_is_counted_under_its_cause(
    status: str, output: str, cause: str | None
) -> None:
    counts = counted(reply(edit("e1")), finished("e1", status, output, None))
    assert counts["edit_calls"] == 1
    assert counts["edit_failed"] == 1
    expected = f"edit_failed_{cause or 'input_does_not_fit'}"
    causes = [name for name in COUNTS if name.startswith("edit_failed_")]
    assert {name: counts[name] for name in causes} == {
        name: int(name == expected) for name in causes
    }


@pytest.mark.parametrize("status", ["completed", "refused", "cancelled", "not_run", None])
def test_an_edit_that_did_not_fail_is_not_a_failure(status: str | None) -> None:
    lines = [reply(edit("e1"))] + ([finished("e1", status, "edited a.py")] if status else [])
    counts = counted(*lines)
    assert counts["edit_calls"] == 1
    assert counts["edit_failed"] == 0


def test_each_write_is_counted_under_its_route() -> None:
    commands = {
        "c1": "cat > a.py <<'EOF'\nx = 1\nEOF",
        "c2": "python3 - <<'PY'\nopen('b', 'w').write('x')\nPY",
        "c3": "sed -i 's/a/b/' c",
        "c4": "git apply d.patch",
        "c5": "cp e f",
        "c6": "echo g > h",
        "c7": "truncate -s 0 i",
        "c8": "pytest -q",
    }
    counts = counted(
        reply(edit("e1"), *(shell(call_id, command) for call_id, command in commands.items()))
    )
    routes = ["edit", "here_document", "script", "in_place_edit", "patch", "copy_or_move"]
    routes += ["redirect", "other"]
    assert {route: counts[f"writes_by_{route}"] for route in routes} == dict.fromkeys(routes, 1)
    assert counts["shell_writes"] == 7


def test_a_write_command_that_stopped_on_a_syntax_error_is_counted() -> None:
    error = "exit code 2\nbash: -c: line 4: syntax error: unexpected end of file"
    counts = counted(
        reply(
            shell("c1", "cat > a <<EOF\nx"), shell("c2", "bash -c 'if'"), shell("c3", "echo > b")
        ),
        finished("c1", "completed", error, 2),
        finished("c2", "completed", error, 2),
        finished("c3"),
    )
    assert counts["shell_writes"] == 2
    assert counts["shell_writes_with_syntax_error"] == 1


def test_output_tokens_and_the_reasoning_written_are_counted() -> None:
    failed_call = {"type": "model_call_failed", "usage": {"output_tokens": 7}}
    notes = {"type": "notes_written", "usage": {"output_tokens": 3}}
    title = {"type": "part_titled", "usage": {"output_tokens": 40}}
    counts = counted(
        reply(text("abc"), output_tokens=100, reasoning="think"),
        failed_call,
        notes,
        title,
        reply(shell("c1", "ls é"), output_tokens=20),
        {"type": "model_call_failed", "usage": None},
        reply(text("d"), output_tokens=0, reasoning="r"),
        reply(output_tokens=0),
        reply(text("e"), output_tokens=0),
    )
    assert counts["replies"] == 5
    assert counts["output_tokens"] == 170
    assert counts["replies_with_reasoning"] == 2
    assert counts["reasoning_characters"] == 6
    written = 5 + 3 + len('{"command": "ls é"}') + 2 + 1
    assert counts["written_characters"] == written


def test_reasoning_sent_under_two_names_is_counted_once() -> None:
    twice = reply(text("ok"))
    twice["provider_content"]["message"] = {
        "reasoning": "abcd",
        "reasoning_details": [{"type": "reasoning.text", "text": "abcd"}],
    }
    assert counted(twice)["reasoning_characters"] == 4


def test_reasoning_reads_the_thinking_of_an_anthropic_reply() -> None:
    thinking = reply(text("ok"))
    thinking["provider_content"] = {
        "provider": "anthropic",
        "message": {"content": [{"type": "thinking", "thinking": "hmm"}]},
    }
    counts = counted(thinking)
    assert counts["reasoning_characters"] == 3


@pytest.mark.parametrize("missing", ["provider_content", "provider", "message"])
def test_a_reply_with_no_provider_content_has_no_reasoning(missing: str) -> None:
    bare = reply(text("ok"), reasoning="why")
    if missing == "provider_content":
        del bare["provider_content"]
    else:
        del bare["provider_content"][missing]
    assert counted(bare)["reasoning_characters"] == 0


def test_a_field_of_wrong_type_is_refused() -> None:
    with pytest.raises(WrongShape, match="blocks"):
        counted({"type": "assistant_message", "blocks": "none"})
    with pytest.raises(WrongShape, match="output_tokens"):
        counted({"type": "model_call_failed", "usage": {"output_tokens": True}})
    with pytest.raises(WrongShape, match="status"):
        counted(reply(shell("c1", "ls")), {"type": "tool_call_finished", "call_id": "c1"})


# Shares


def test_the_guard_shares_are_of_all_graded_sessions() -> None:
    counts: Counter[str] = Counter(
        graded_sessions=20,
        failed_sessions=4,
        completed_and_failed=2,
        failed_with_empty_last_reply=1,
        failed_with_a_call_repeated=3,
        edit_calls=10,
        writes_by_edit=10,
        edit_failed=1,
        shell_writes=30,
        shell_writes_with_syntax_error=3,
        reasoning_characters=60,
        written_characters=80,
    )
    assert shares(counts) == {
        "completed_and_failed": 0.1,
        "failed_with_empty_last_reply": 0.05,
        "failed_with_a_call_repeated": 0.15,
        "writes_by_edit": 0.25,
        "edit_calls_failed": 0.1,
        "shell_writes_with_syntax_error": 0.1,
        "reasoning_of_written": 0.75,
    }


def test_a_share_with_nothing_counted_is_none() -> None:
    assert set(shares(Counter()).values()) == {None}


def test_tables_sum_each_model_over_its_jobs_and_per_job() -> None:
    sessions = [
        CountedSession("model-a", "job-1", Counter(graded_sessions=1, completed_and_failed=1)),
        CountedSession("model-a", "job-2", Counter(graded_sessions=1)),
        CountedSession("model-b", "job-1", Counter(graded_sessions=2)),
    ]
    counted_tables = tables(iter(sessions))
    assert list(counted_tables) == ["model-a", "model-b"]
    model_a = counted_tables["model-a"]
    assert model_a["all"]["counts"]["graded_sessions"] == 2
    assert model_a["all"]["shares"]["completed_and_failed"] == 0.5
    assert model_a["jobs"]["job-1"]["counts"]["completed_and_failed"] == 1
    assert model_a["jobs"]["job-2"]["counts"]["completed_and_failed"] == 0
    assert list(model_a["all"]["counts"]) == list(COUNTS)


# Reading jobs


def trial(name: str, outcome: int | str) -> MadeUpTrial:
    lost = isinstance(outcome, str)
    return MadeUpTrial(
        name=name,
        rewards=None if lost else {"reward": outcome},
        exception=outcome if lost else None,
    )


def job_with(
    tmp_path: Path, outcomes: dict[str, int | str], name: str = "job-a", model: str = "model-a"
) -> Path:
    trials = [trial(trial_name, outcome) for trial_name, outcome in outcomes.items()]
    job = write_job(tmp_path, trials, name=name)
    for made in trials:
        if made.exception != "ApiError":
            lines = [started(model), reply(text("Done.")), ended()]
            write_record(job / made.name / "agent", lines)
    return job


def test_graded_trials_are_counted_and_lost_ones_left_out(tmp_path: Path) -> None:
    job = job_with(tmp_path, {"t0": "ApiError", "t1": 1, "t2": 0, "t3": "VerifierTimeoutError"})
    sessions = list(read_sessions([job]))
    assert [item.counts["failed_sessions"] for item in sessions] == [0, 1, 1]
    assert {item.model for item in sessions} == {"model-a"}
    assert {item.job_name for item in sessions} == {"job-a"}


def test_a_record_read_from_its_file_gives_every_count(tmp_path: Path) -> None:
    job = job_with(tmp_path, {"t1": 0})
    (record,) = (job / "t1" / "agent").glob("halter/*/record.jsonl")
    lines = session(
        reply(text("Look."), shell("c1", "echo x > a.txt"), edit("e1"), reasoning="why"),
        started_call("c1", "shell", {"command": "echo x > a.txt"}),
        finished("c1", "completed", "exit code 1\n", 1),
        finished("e1", "failed", "old_text was not found in a.py", None),
        reply(malformed("m1")),
        finished("m1", "rejected", "not valid JSON", None),
        reply(shell("c2", "sleep 9"), edit("e2")),
        {"type": "approval_reviewed", "call_id": "c2", "usage": {"output_tokens": 99}},
        finished("c2", "timed_out", "timed out", None),
        finished("e2", "rejected", "the input does not fit the edit tool", None),
        reply(text(" ")),
    )
    record.write_text("".join(json.dumps(line) + "\n" for line in lines))
    (only,) = read_sessions([job])
    written = 3 + len("Look.") + len(json.dumps({"command": "echo x > a.txt"}))
    written += len(json.dumps({"path": "a.py", "old_text": "a", "new_text": "b"}))
    written += len('{"command": "ls') + len(json.dumps({"command": "sleep 9"})) + 1
    written += len(json.dumps({"path": "a.py", "old_text": "a", "new_text": "b"}))
    expected = {
        "completed_and_failed": 1,
        "failed_with_empty_last_reply": 1,
        "replies": 4,
        "tool_calls": 5,
        "malformed_calls": 1,
        "rejected_calls": 2,
        "shell_calls": 3,
        "shell_timed_out": 1,
        "shell_non_zero_exit": 1,
        "edit_failed_text_not_found": 1,
        "edit_failed_input_does_not_fit": 1,
        "writes_by_redirect": 1,
        "shell_writes": 1,
        "output_tokens": 40,
        "reasoning_characters": 3,
        "written_characters": written,
    }
    assert {name: only.counts[name] for name in expected} == expected


def test_a_lost_trial_that_left_a_record_is_left_out(tmp_path: Path) -> None:
    job = job_with(tmp_path, {"t1": "ApiError"})
    write_record(job / "t1" / "agent", [started(), reply(text("x"))])
    assert list(read_sessions([job])) == []


def test_main_prints_one_table_per_model(tmp_path: Path, capsys) -> None:
    jobs = [
        job_with(tmp_path, {"t1": 0}, name="job-a", model="model-a"),
        job_with(tmp_path, {"t2": 1}, name="job-b", model="model-b"),
    ]
    assert main([str(job) for job in jobs]) == 0
    printed = json.loads(capsys.readouterr().out)
    assert printed["model-a"]["all"]["counts"]["completed_and_failed"] == 1
    assert printed["model-b"]["jobs"]["job-b"]["counts"]["graded_sessions"] == 1


def stop_reason(jobs: list[Path], capsys) -> str:
    assert main([str(job) for job in jobs]) == 1
    captured = capsys.readouterr()
    assert captured.out == ""
    return captured.err


def test_a_job_that_has_not_finished_stops_the_count(tmp_path: Path, capsys) -> None:
    job = write_job(tmp_path, [trial("t1", 1)], finished=False)
    assert "has not finished" in stop_reason([job], capsys)


def test_a_graded_trial_with_no_record_stops_the_count(tmp_path: Path, capsys) -> None:
    job = write_job(tmp_path, [trial("t1", 1)])
    assert "t1 left 0 session records" in stop_reason([job], capsys)


def test_a_trial_with_two_records_stops_the_count(tmp_path: Path, capsys) -> None:
    job = job_with(tmp_path, {"t1": 1})
    write_record(job / "t1" / "agent", [started()], session="s2")
    assert "t1 left 2 session records" in stop_reason([job], capsys)


@pytest.mark.parametrize(
    ("contents", "reason"),
    [
        ('{"type": "session_started"}\nnot json\n{"type": "prompt_ended"}\n', "line 2 is not JSON"),
        ('{"type": "prompt_started"}\n', "does not start with the session"),
        ('{"type": "turn_started"}\n', "does not start with the session"),
        ("", "does not start with the session"),
        (
            '{"type": "session_started", "schema_version": 3, "profile": {"model": {}}}\n',
            "id is missing",
        ),
    ],
)
def test_a_record_that_cant_be_read_names_its_trial_and_stops_the_count(
    tmp_path: Path, capsys, contents: str, reason: str
) -> None:
    job = job_with(tmp_path, {"t1": 1})
    (record,) = (job / "t1" / "agent").glob("halter/*/record.jsonl")
    record.write_text(contents)
    message = stop_reason([job], capsys)
    assert "t1" in message
    assert reason in message


def test_a_record_that_links_outside_its_trial_stops_the_count(tmp_path: Path, capsys) -> None:
    job = job_with(tmp_path, {"t1": 1})
    (record,) = (job / "t1" / "agent").glob("halter/*/record.jsonl")
    outside = tmp_path / "outside.jsonl"
    outside.write_text(record.read_text())
    record.unlink()
    os.symlink(outside, record)
    assert "links outside the trial's folder" in stop_reason([job], capsys)


def test_a_torn_last_line_is_dropped_and_the_rest_counted(tmp_path: Path) -> None:
    job = job_with(tmp_path, {"t1": 0})
    (record,) = (job / "t1" / "agent").glob("halter/*/record.jsonl")
    with record.open("a") as file:
        file.write('{"type": "assistant_mess')
    (only,) = read_sessions([job])
    assert only.counts["completed_and_failed"] == 1


def test_a_wrong_field_in_a_record_names_its_trial(tmp_path: Path) -> None:
    job = job_with(tmp_path, {"t1": 0})
    (record,) = (job / "t1" / "agent").glob("halter/*/record.jsonl")
    record.write_text(json.dumps(started()) + "\n" + json.dumps({"type": "prompt_ended"}) + "\n")
    with pytest.raises(CountFailed, match="t1: a line's reason is missing"):
        list(read_sessions([job]))


# What the model did after a guard's message


def guard() -> dict[str, Any]:
    return {"type": "guard_message", "guard": "finish_check", "text": "check the work"}


def test_each_guard_message_is_counted_by_what_the_model_did_until_its_prompt_ended() -> None:
    done = reply(text("done"))
    no_call = counted(done, guard(), done)
    assert (no_call["guard_messages"], no_call["after_guard_no_call"]) == (1, 1)

    reading = counted(done, guard(), reply(shell("a", "pytest -q")), finished("a"), done)
    assert reading["after_guard_reading_only"] == 1

    writing = counted(
        done, guard(), reply(shell("a", "cat > a.py <<EOF\nx = 1\nEOF")), finished("a"), done
    )
    assert writing["after_guard_changes"] == 1
    edited = counted(done, guard(), reply(edit("a")), finished("a"), done)
    assert edited["after_guard_changes"] == 1


@pytest.mark.parametrize("status", ["failed", "rejected", "refused", None])
def test_a_write_that_did_not_complete_after_a_guard_message_changed_nothing(
    status: str | None,
) -> None:
    result = [finished("a", status=status, output="old_text was not found in a.py")]
    after = counted(reply(text("done")), guard(), reply(edit("a")), *(result if status else []))
    assert (after["after_guard_changes"], after["after_guard_reading_only"]) == (0, 1)


def test_calls_before_a_guard_message_or_after_its_prompt_ended_are_not_its() -> None:
    lines = [
        started(),
        reply(text("reading the task")),
        reply(edit("a")),
        finished("a"),
        reply(text("done")),
        guard(),
        reply(text("still done")),
        ended(),
        {"type": "prompt_started", "prompt": 2, "text": "now tidy"},
        reply(edit("b")),
        finished("b"),
        ended(),
    ]
    counts = count_session(lines, failed=True)
    assert (counts["after_guard_no_call"], counts["after_guard_changes"]) == (1, 0)


def test_a_session_with_no_guard_message_counts_none() -> None:
    counts = counted(reply(text("done")))
    assert counts["guard_messages"] == 0
    assert counts["after_guard_no_call"] == 0


def test_guard_messages_read_from_disk_are_counted(tmp_path: Path) -> None:
    done = reply(text("done"))
    after_guard = {
        "t1": [reply(edit("a")), finished("a"), done, ended()],
        "t2": [reply(shell("a", "cat > a.py <<EOF\nx = 1\nEOF")), finished("a"), done, ended()],
        "t3": [
            done,
            ended(),
            {"type": "prompt_started", "prompt": 2, "text": "now tidy"},
            reply(edit("b")),
            finished("b"),
            ended(),
        ],
    }
    job = job_with(tmp_path, dict.fromkeys(after_guard, 0))
    for name, rest in after_guard.items():
        (record,) = (job / name / "agent").glob("halter/*/record.jsonl")
        lines = [started("model-a"), done, guard(), *rest]
        record.write_text("".join(json.dumps(line) + "\n" for line in lines))
    found = [
        (item.counts["after_guard_changes"], item.counts["after_guard_no_call"])
        for item in read_sessions([job])
    ]
    assert found == [(1, 0), (1, 0), (0, 1)]
