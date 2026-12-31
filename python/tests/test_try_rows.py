"""Turn made-up trials into the tries of a result's task rows."""

import json
from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path

import pytest
from made_up_experiment import REPO, record_lines, write_record

from halter_harness.job_folder import Tokens, Trial
from halter_harness.session_record import SessionRecord, read_record
from halter_harness.try_rows import TraceCommands, price_table, trace_commands, try_row

PRICES = {"input": 0.5, "output": 2.0, "cache_read": 0.05, "cache_write": 1.0}
MARKS = ("harborframework.com", "example/bench-a")


def trial(tmp_path: Path, **changes: object) -> Trial:
    made_up = Trial(
        job_name="job",
        trial_name="a1__baseline-0",
        task_name="a1",
        task_digest="sha256:" + "a" * 64,
        agent_name="halter-baseline",
        agent_version="0.1.0",
        model_name=None,
        reward=1,
        lost_class=None,
        exception_class=None,
        harbor_tokens=Tokens(uncached_input=700, cached_input=300, output=50),
        harbor_cost_usd=0.02,
        started_at=datetime(2027, 1, 10, 9, 0, tzinfo=UTC),
        finished_at=datetime(2027, 1, 10, 9, 12, 30, tzinfo=UTC),
        minutes=12.5,
        result_sha256="0" * 64,
        agent_dir=tmp_path / "agent",
    )
    return replace(made_up, **changes)  # type: ignore[arg-type]


def record(
    tmp_path: Path, command: str = "pytest -q", end: str | None = "completed"
) -> SessionRecord:
    read = read_record(write_record(tmp_path, record_lines("2" * 40, end, command)))
    assert isinstance(read, SessionRecord)
    return read


def test_a_profile_whose_prices_differ_between_calls_has_no_one_table() -> None:
    assert price_table({"price_usd_per_million_tokens": dict(PRICES)}) == PRICES
    long = {**PRICES, "over_tokens": 1000}
    peak = {"days": ["mon"], "from": "01:00", "to": "04:00", "factor": 2}
    for name, some in (("long_prompts", long), ("peak_hours", peak)):
        profile = {"price_usd_per_million_tokens": {**PRICES, name: [some]}}
        assert price_table(profile) is None


def test_a_halter_try_takes_tokens_from_its_record_and_prices_cache_writes(
    tmp_path: Path,
) -> None:
    row = try_row(trial(tmp_path), record(tmp_path), PRICES, MARKS)
    assert row == {
        "trial_name": "a1__baseline-0",
        "result_sha256": "0" * 64,
        "reward": 1,
        "end_reason": "completed",
        # Cache writes count as uncached input: 1,100 + 500.
        "tokens": {"uncached_input": 1600, "cached_input": 4000, "output": 200},
        # 1,100 x 0.5 + 500 x 1.0 + 4,000 x 0.05 + 200 x 2.0, per million.
        "cost_usd": pytest.approx(0.00165),
        "minutes": 12.5,
        "fetched_task_source": False,
        "refused_calls": 0,
        "guard_messages": 0,
    }


def test_a_halter_try_counts_the_messages_its_guards_wrote(tmp_path: Path) -> None:
    guarded = read_record(REPO / "crates/halter-core/tests/fixtures/guard_record.jsonl")
    assert isinstance(guarded, SessionRecord)
    assert try_row(trial(tmp_path), guarded, PRICES, MARKS)["guard_messages"] == 1


def test_a_halter_try_counts_the_calls_its_boundary_refused(tmp_path: Path) -> None:
    gated = read_record(REPO / "crates/halter-core/tests/fixtures/boundary_record.jsonl")
    assert isinstance(gated, SessionRecord)
    assert try_row(trial(tmp_path), gated, PRICES, MARKS)["refused_calls"] == 2


def test_a_reviewers_calls_add_their_recorded_cost_and_no_tokens(tmp_path: Path) -> None:
    gated = read_record(REPO / "crates/halter-core/tests/fixtures/boundary_record.jsonl")
    assert isinstance(gated, SessionRecord)
    unreviewed = replace(gated, reviewer_cost_usd=0.0)

    row = try_row(trial(tmp_path), gated, PRICES, MARKS)

    assert row["tokens"] == try_row(trial(tmp_path), unreviewed, PRICES, MARKS)["tokens"]
    assert row["tokens"]["output"] == gated.tokens.output
    assert row["cost_usd"] == pytest.approx(
        try_row(trial(tmp_path), unreviewed, PRICES, MARKS)["cost_usd"] + 0.0004
    )


def test_a_helpers_calls_add_their_recorded_cost_and_no_tokens(tmp_path: Path) -> None:
    helped = read_record(REPO / "crates/halter-core/tests/fixtures/helper_record.jsonl")
    assert isinstance(helped, SessionRecord)
    alone = replace(helped, helper_cost_usd=0.0)

    row = try_row(trial(tmp_path), helped, PRICES, MARKS)

    unhelped = try_row(trial(tmp_path), alone, PRICES, MARKS)
    assert row["tokens"] == unhelped["tokens"]
    assert row["cost_usd"] == pytest.approx(unhelped["cost_usd"] + 0.023)


def test_a_try_without_a_record_takes_harbors_counts_and_has_no_end_reason(
    tmp_path: Path,
) -> None:
    row = try_row(trial(tmp_path), None, PRICES, MARKS)
    assert row["tokens"] == {"uncached_input": 700, "cached_input": 300, "output": 50}
    # 700 x 0.5 + 300 x 0.05 + 50 x 2.0, per million.
    assert row["cost_usd"] == pytest.approx(0.000465)
    assert "end_reason" not in row
    assert "refused_calls" not in row


def test_a_try_with_no_counts_at_all_has_no_tokens_and_no_cost(tmp_path: Path) -> None:
    row = try_row(trial(tmp_path, harbor_tokens=None), None, PRICES, MARKS)
    assert "tokens" not in row
    assert "cost_usd" not in row


def test_a_lost_try_has_its_class_and_no_reward(tmp_path: Path) -> None:
    lost = trial(tmp_path, reward=None, lost_class="ApiOverloadedError", exception_class="X")
    row = try_row(lost, None, PRICES, MARKS)
    assert row["lost_class"] == "ApiOverloadedError"
    assert "reward" not in row
    assert "error_class" not in row


def test_a_graded_try_that_ended_in_an_error_keeps_its_class(tmp_path: Path) -> None:
    crashed = trial(tmp_path, reward=0, exception_class="NonZeroAgentExitCodeError")
    row = try_row(crashed, None, PRICES, MARKS)
    assert (row["reward"], row["error_class"]) == (0, "NonZeroAgentExitCodeError")


def test_a_record_with_no_ended_prompt_gives_no_end_reason(tmp_path: Path) -> None:
    row = try_row(trial(tmp_path), record(tmp_path, end=None), PRICES, MARKS)
    assert "end_reason" not in row


@pytest.mark.parametrize(
    ("command", "fetched"),
    [
        ("curl https://harborframework.com/tasks/a1.tar", True),
        ("git clone https://example.com/example/bench-a", True),
        ("git clone https://example.com/example/bench-b", False),
        ("pytest -q", False),
    ],
)
def test_a_command_naming_a_source_mark_fetched_the_tasks_source(
    tmp_path: Path, command: str, fetched: bool
) -> None:
    row = try_row(trial(tmp_path), record(tmp_path, command), PRICES, MARKS)
    assert row["fetched_task_source"] is fetched


def write_trace(agent_dir: Path, steps: object) -> None:
    agent_dir.mkdir(parents=True, exist_ok=True)
    (agent_dir / "trajectory.json").write_text(json.dumps({"steps": steps}))


def test_another_harness_is_read_for_fetches_from_its_trace(tmp_path: Path) -> None:
    write_trace(
        tmp_path / "agent",
        [
            {"step_id": 1},
            {"step_id": 2, "tool_calls": [{"arguments": {"cmd": "ls"}}]},
            {"step_id": 3, "tool_calls": [{"arguments": {"cmd": "wget harborframework.com/x"}}]},
        ],
    )
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is True


@pytest.mark.parametrize(
    "steps",
    [
        [{"tool_calls": [{"arguments": {"cmd": "ls"}}]}],
        [{"tool_calls": [{"name": "harborframework.com"}]}],
        [{"tool_calls": "harborframework.com"}],
        ["harborframework.com"],
        "harborframework.com",
    ],
)
def test_a_trace_without_a_fetching_call_fetched_nothing(tmp_path: Path, steps: object) -> None:
    write_trace(tmp_path / "agent", steps)
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is False


def test_a_missing_or_broken_trace_fetched_nothing(tmp_path: Path) -> None:
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is False
    (tmp_path / "agent").mkdir()
    (tmp_path / "agent" / "trajectory.json").write_text("{cut")
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is False
    (tmp_path / "agent" / "trajectory.json").write_text('["harborframework.com"]')
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is False


def test_a_trace_that_links_outside_the_trial_is_not_read(tmp_path: Path) -> None:
    outside = tmp_path / "elsewhere.json"
    write_trace(tmp_path / "a", [{"tool_calls": [{"arguments": {"cmd": "harborframework.com"}}]}])
    (tmp_path / "a" / "trajectory.json").rename(outside)
    (tmp_path / "agent").mkdir()
    (tmp_path / "agent" / "trajectory.json").symlink_to(outside)
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is False


def test_a_trace_holds_the_calls_of_its_sub_agents_and_of_the_files_it_goes_on_in(
    tmp_path: Path,
) -> None:
    def steps(command: str) -> list[object]:
        return [{"tool_calls": [{"arguments": command}]}]

    helper = {"steps": steps("helper"), "subagent_trajectories": [{"steps": steps("its own")}]}
    first = {
        "steps": steps("first"),
        "subagent_trajectories": [helper, "junk", {}],
        "continued_trajectory_ref": "next.json",
    }
    (tmp_path / "trajectory.json").write_text(json.dumps(first))
    assert trace_commands(tmp_path) == TraceCommands(('"first"', '"helper"', '"its own"'), False)
    second = {"steps": steps("second"), "continued_trajectory_ref": "trajectory.json"}
    (tmp_path / "next.json").write_text(json.dumps(second))
    assert trace_commands(tmp_path) == TraceCommands(
        ('"first"', '"helper"', '"its own"', '"second"'), True
    )


@pytest.mark.parametrize("text", ["{}", '{"steps": "none"}', "[]", "{cut"])
def test_a_trace_without_steps_is_not_one_without_calls(tmp_path: Path, text: str) -> None:
    (tmp_path / "trajectory.json").write_text(text)
    assert trace_commands(tmp_path) == TraceCommands((), False)
    (tmp_path / "trajectory.json").write_text('{"steps": []}')
    assert trace_commands(tmp_path) == TraceCommands((), True)


def test_a_fetch_counts_though_a_later_part_of_the_trace_is_missing(tmp_path: Path) -> None:
    trace = {
        "steps": [{"tool_calls": [{"arguments": "curl harborframework.com"}]}],
        "continued_trajectory_ref": "gone.json",
    }
    (tmp_path / "agent").mkdir()
    (tmp_path / "agent" / "trajectory.json").write_text(json.dumps(trace))
    assert try_row(trial(tmp_path), None, PRICES, MARKS)["fetched_task_source"] is True
