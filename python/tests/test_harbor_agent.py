"""Check that HalterAgent installs Halter, starts it, sorts its endings and reads its record."""

import asyncio
import json
import os
import shutil
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import pytest
from harbor.agents.installed.base import (
    AgentAuthenticationError,
    AgentSafetyRefusalError,
    ApiConnectionClosedError,
    ApiInternalServerError,
    ApiOverloadedError,
    ApiRateLimitError,
    ApiResponseStalledError,
    ApiUsageLimitError,
    ContextWindowExceededError,
    ModelNotFoundError,
    NetworkConnectionError,
    NonZeroAgentExitCodeError,
    OutputTokenExceededError,
    UnknownApiError,
)
from harbor.models.agent.context import AgentContext

from halter_harness import harbor_agent
from halter_harness.error_classes import COUNTED_FOR_CLASS, Counted
from halter_harness.harbor_agent import (
    BINARY,
    CERTIFICATES,
    INSTRUCTION,
    KEEPERS,
    PROFILE,
    HalterAgent,
    HalterBaseline,
    HalterCandidate,
    error_for_last_line,
    stop_command,
)
from halter_harness.kept_work import KeptAs, PatchKeeper

REPO = Path(__file__).resolve().parents[2]
RECORD = REPO / "crates" / "halter-core" / "tests" / "fixtures" / "record.jsonl"

PROFILE_TEXT = """\
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model"
base_url = "http://127.0.0.1:9/v1"
api_key_env = "EXAMPLE_API_KEY"
"""


@dataclass
class Executed:
    """What a command run in the sandbox gave back."""

    stdout: str = ""
    stderr: str = ""
    return_code: int = 0


ENDED_WELL = Executed(stdout="halter: prompt ended: completed\n")


@dataclass
class FakeSandbox:
    """A task sandbox that records what it is asked to do and answers from a script."""

    machine: str = "x86_64"
    halter_output: Executed = field(default_factory=Executed)
    halter_is_cancelled: bool = False
    run_help: str = "      --sandbox <SANDBOX>\n      --when-asked <WHO>\n      --no-checkpoints\n"
    run_help_status: int = 0
    default_user: str | None = None
    commands: list[tuple[str, dict[str, str] | None, str | None]] = field(default_factory=list)
    uploads: dict[str, bytes] = field(default_factory=dict)

    def is_path_mounted(self, *_: Any) -> bool:
        return True

    async def exec(
        self, command: str, env: dict[str, str] | None = None, user: str | None = None, **_: Any
    ) -> Executed:
        self.commands.append((command, env, user))
        if command == "uname -m":
            return Executed(stdout=f"WARN[0000] a made-up compose warning\n{self.machine}\n")
        if command == f"{BINARY} run --help":
            return Executed(stdout=self.run_help, return_code=self.run_help_status)
        if BINARY in command and " run " in command:
            if self.halter_is_cancelled:
                raise asyncio.CancelledError
            return self.halter_output
        if "rev-parse" in command:
            return Executed(stdout="0" * 40 + "\n")
        return Executed()

    async def upload_file(self, source_path: Path | str, target_path: str) -> None:
        self.uploads[target_path] = Path(source_path).read_bytes()


@pytest.fixture
def setup_files(tmp_path: Path) -> dict[str, Path]:
    binaries = tmp_path / "binaries"
    binaries.mkdir()
    (binaries / "halter-linux-x86_64").write_bytes(b"x86-64 build")
    (binaries / "halter-linux-aarch64").write_bytes(b"arm build")
    profile = tmp_path / "profile.toml"
    profile.write_text(PROFILE_TEXT)
    logs = tmp_path / "logs"
    logs.mkdir()
    return {"binaries": binaries, "profile": profile, "logs": logs}


def make_agent(
    files: dict[str, Path], form: type[HalterAgent] = HalterAgent, **settings: Any
) -> HalterAgent:
    return form(
        logs_dir=files["logs"],
        binaries=str(files["binaries"]),
        profile=str(files["profile"]),
        **settings,
    )


@pytest.mark.parametrize(
    "reason",
    [
        "completed",
        "turn_cap",
        "time_cap",
        "cost_cap",
        "cost_unknown",
        "check_failed",
        "check_not_run",
        "no_usable_reply",
    ],
)
def test_a_completed_prompt_or_a_cap_is_a_finished_run(reason: str) -> None:
    assert error_for_last_line(f"halter: prompt ended: {reason}") is None


@pytest.mark.parametrize(
    ("reason", "error"),
    [
        ("refused", AgentSafetyRefusalError),
        ("output_limit", OutputTokenExceededError),
        ("context_full", ContextWindowExceededError),
        ("cancelled", NonZeroAgentExitCodeError),
    ],
)
def test_an_early_ending_gets_its_harbor_error(reason: str, error: type) -> None:
    assert error_for_last_line(f"halter: prompt ended: {reason}") is error


@pytest.mark.parametrize(
    ("kind", "error"),
    [
        ("rate_limited", ApiRateLimitError),
        ("overloaded", ApiOverloadedError),
        ("server_error", ApiInternalServerError),
        ("connection_lost", ApiConnectionClosedError),
        ("stalled", ApiResponseStalledError),
        ("quota_exhausted", ApiUsageLimitError),
        ("auth_failed", AgentAuthenticationError),
        ("model_not_found", ModelNotFoundError),
        ("context_too_long", ContextWindowExceededError),
        ("bad_request", NonZeroAgentExitCodeError),
        ("bad_reply", UnknownApiError),
        ("local_model_stopped", UnknownApiError),
        ("unexpected_status", UnknownApiError),
        ("certificate_rejected", NetworkConnectionError),
        ("a_failure_added_later", NonZeroAgentExitCodeError),
    ],
)
def test_each_model_failure_gets_its_harbor_error(kind: str, error: type) -> None:
    assert error_for_last_line(f"halter: prompt ended: model_error ({kind})") is error


@pytest.mark.parametrize(
    "line",
    [
        "",
        "halter: the profile's key variable EXAMPLE_API_KEY is not set, or not valid UTF-8",
        "halter: prompt ended: an_ending_added_later",
        "prompt ended: completed",
    ],
)
def test_a_line_that_is_no_known_ending_gets_the_class_for_an_unsorted_exit(line: str) -> None:
    assert error_for_last_line(line) is NonZeroAgentExitCodeError


def test_install_uploads_the_build_for_the_sandboxs_machine_and_the_roots(
    setup_files: dict[str, Path],
) -> None:
    sandbox = FakeSandbox(machine="aarch64")
    asyncio.run(make_agent(setup_files).install(sandbox))  # type: ignore[arg-type]
    assert sandbox.uploads[BINARY] == b"arm build"
    assert b"BEGIN CERTIFICATE" in sandbox.uploads[CERTIFICATES]


def test_install_fails_when_no_build_fits_the_sandbox(setup_files: dict[str, Path]) -> None:
    sandbox = FakeSandbox(machine="riscv64")
    with pytest.raises(RuntimeError, match="halter-linux-riscv64"):
        asyncio.run(make_agent(setup_files).install(sandbox))  # type: ignore[arg-type]
    assert BINARY not in sandbox.uploads


def test_configure_uploads_the_profile(setup_files: dict[str, Path]) -> None:
    sandbox = FakeSandbox()
    asyncio.run(make_agent(setup_files).configure(sandbox))  # type: ignore[arg-type]
    assert sandbox.uploads[PROFILE] == PROFILE_TEXT.encode()


def run_agent(
    files: dict[str, Path], output: Executed, instruction: str, **settings: Any
) -> "FakeSandbox":
    sandbox = FakeSandbox(halter_output=output)
    agent = make_agent(files, **settings)
    asyncio.run(agent.run(instruction, sandbox, AgentContext()))  # type: ignore[arg-type]
    return sandbox


def halter_call(sandbox: FakeSandbox) -> tuple[str, dict[str, str]]:
    calls = [
        (command, env)
        for command, env, _ in sandbox.commands
        if " run " in command and not command.endswith("--help")
    ]
    assert len(calls) == 1
    command, env = calls[0]
    assert env is not None
    return command, env


def test_run_sends_the_instruction_on_standard_input_and_returns_at_a_cap(
    setup_files: dict[str, Path],
) -> None:
    instruction = "Write 'hello' to a file; then $(rm -rf /) `stop`"
    ended = Executed(stdout="halter: prompt ended: turn_cap\n", return_code=1)
    sandbox = run_agent(setup_files, ended, instruction)
    command, _ = halter_call(sandbox)
    assert sandbox.uploads[INSTRUCTION] == instruction.encode()
    assert f"- < {INSTRUCTION}" in command
    assert "hello" not in command
    assert "--max-seconds" not in command
    assert "--max-cost-usd" not in command


def test_run_raises_the_error_named_by_halters_last_line(setup_files: dict[str, Path]) -> None:
    failed = Executed(
        stdout="halter: an earlier line\nhalter: prompt ended: model_error (rate_limited)\n",
        return_code=3,
    )
    with pytest.raises(ApiRateLimitError, match="status 3"):
        run_agent(setup_files, failed, "Do the task.")


def test_run_raises_with_the_shells_words_when_halter_cannot_start(
    setup_files: dict[str, Path],
) -> None:
    failed = Executed(
        stdout="bash: cannot execute binary file: Exec format error\ntail: cannot open\n",
        return_code=126,
    )
    with pytest.raises(NonZeroAgentExitCodeError, match="Exec format error"):
        run_agent(setup_files, failed, "Do the task.")


def test_a_cancelled_run_stops_halter_as_root_and_stays_cancelled(
    setup_files: dict[str, Path],
) -> None:
    sandbox = FakeSandbox(halter_is_cancelled=True)
    agent = make_agent(setup_files)
    with pytest.raises(asyncio.CancelledError):
        asyncio.run(agent.run("Do the task.", sandbox, AgentContext()))  # type: ignore[arg-type]
    assert sandbox.commands[-1] == (stop_command(), None, "root")


def test_a_cancelled_run_still_tells_how_the_saving_went(setup_files: dict[str, Path]) -> None:
    agent = make_agent(setup_files, save_first_done="patch")
    with pytest.raises(asyncio.CancelledError):
        asyncio.run(
            agent.run("Do the task.", FakeSandbox(halter_is_cancelled=True), AgentContext())  # type: ignore[arg-type]
        )
    context = AgentContext()
    agent.populate_context_post_run(context)
    assert context.metadata is not None
    assert context.metadata["first_done"]["problem"] == "no record of the run could be read"


def test_a_time_limit_that_passes_while_the_end_is_saved_loses_no_state(
    setup_files: dict[str, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    record = setup_files["logs"] / "halter" / "session-1" / "record.jsonl"
    record.parent.mkdir(parents=True)
    record.write_text('{"type":"tool_call_started"}\n')
    begun, whole = asyncio.Event(), asyncio.Event()

    class SlowKeeper(PatchKeeper):
        async def keep_end(self, unchanged_since: str | None) -> str:
            begun.set()
            await whole.wait()
            return "the end"

    monkeypatch.setitem(KEEPERS, KeptAs.PATCH, SlowKeeper)
    agent = make_agent(setup_files, save_first_done="patch")

    async def cut_off() -> None:
        sandbox = FakeSandbox(halter_output=ENDED_WELL)
        run = asyncio.create_task(agent.run("Do the task.", sandbox, AgentContext()))  # type: ignore[arg-type]
        await begun.wait()
        run.cancel()
        # The cancel reaches the run before the copy is whole.
        await asyncio.sleep(0)
        whole.set()
        await run

    with pytest.raises(asyncio.CancelledError):
        asyncio.run(cut_off())
    context = AgentContext()
    agent.populate_context_post_run(context)
    assert context.metadata is not None
    assert context.metadata["first_done"]["end"] == "the end"


def test_a_build_that_knows_the_flags_runs_outside_and_refuses_what_the_gate_stops(
    setup_files: dict[str, Path],
) -> None:
    ended = Executed(stdout="halter: prompt ended: completed\n")
    sandbox = run_agent(setup_files, ended, "Do the task.")
    command, _ = halter_call(sandbox)
    assert "--sandbox outside" in command
    assert "--when-asked refuse" in command
    assert "--no-checkpoints" in command


@pytest.mark.parametrize(
    ("run_help", "passed", "left_out"),
    [
        ("", [], ["--sandbox", "--when-asked", "--no-checkpoints"]),
        (
            "      --sandbox <SANDBOX>\n",
            ["--sandbox outside"],
            ["--when-asked", "--no-checkpoints"],
        ),
    ],
)
def test_an_older_build_gets_only_the_flags_it_knows(
    setup_files: dict[str, Path], run_help: str, passed: list[str], left_out: list[str]
) -> None:
    sandbox = FakeSandbox(halter_output=Executed(stdout="halter: prompt ended: completed\n"))
    sandbox.run_help = run_help
    agent = make_agent(setup_files)
    asyncio.run(agent.run("Do the task.", sandbox, AgentContext()))  # type: ignore[arg-type]
    command, _ = halter_call(sandbox)
    for flag in passed:
        assert flag in command
    for flag in left_out:
        assert flag not in command


@pytest.mark.parametrize("status", [126, -9])
def test_a_build_whose_help_fails_is_not_run_without_its_flags(
    setup_files: dict[str, Path], status: int
) -> None:
    sandbox = FakeSandbox(halter_output=Executed(stdout="halter: prompt ended: completed\n"))
    sandbox.run_help = "bash: /installed-agent/halter: Text file busy\n"
    sandbox.run_help_status = status
    agent = make_agent(setup_files)
    with pytest.raises(NonZeroAgentExitCodeError, match=f"status {status}"):
        asyncio.run(agent.run("Do the task.", sandbox, AgentContext()))  # type: ignore[arg-type]
    assert not [command for command, _, _ in sandbox.commands if "--profile" in command]


def test_the_work_at_the_first_done_is_saved_only_when_asked(setup_files: dict[str, Path]) -> None:
    run_agent(setup_files, ENDED_WELL, "Do the task.")
    assert not (setup_files["logs"] / "first-done").exists()

    run_agent(setup_files, ENDED_WELL, "Do the task.", save_first_done="patch")
    assert (setup_files["logs"] / "first-done").exists()


def test_how_the_saving_went_is_told_beside_the_sessions_own_facts(
    setup_files: dict[str, Path],
) -> None:
    agent = make_agent(setup_files, save_first_done="patch")
    asyncio.run(agent.run("Do the task.", FakeSandbox(halter_output=ENDED_WELL), AgentContext()))  # type: ignore[arg-type]
    usage = {"input_tokens": 1, "cache_read_tokens": 1, "cache_write_tokens": 1, "output_tokens": 1}
    write_prompt_ended(setup_files["logs"] / "halter" / "session-1", usage, 0.5)
    context = AgentContext()
    agent.populate_context_post_run(context)
    problem = "no record of the run could be read"
    assert context.metadata == {
        "first_done": {
            "kept_as": "patch",
            "done_seq": None,
            "first": None,
            "end": None,
            "problem": problem,
            "detail": "",
        },
        "halter_session_id": "session-1",
        "end_reason": "completed",
    }


def test_run_passes_the_time_and_cost_caps(setup_files: dict[str, Path]) -> None:
    ended = Executed(stdout="halter: prompt ended: completed\n")
    sandbox = run_agent(setup_files, ended, "Do the task.", max_seconds=3500, max_cost_usd=2.5)
    command, _ = halter_call(sandbox)
    assert "--max-seconds 3500" in command
    assert "--max-cost-usd 2.5" in command


def test_the_key_reaches_halter_from_the_variable_the_profile_names(
    setup_files: dict[str, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up-key-123")
    monkeypatch.setenv("OTHER_API_KEY", "made-up-other-456")
    ended = Executed(stdout="halter: prompt ended: completed\n")
    command, env = halter_call(run_agent(setup_files, ended, "Do the task."))
    assert env == {"SSL_CERT_FILE": CERTIFICATES, "EXAMPLE_API_KEY": "made-up-key-123"}
    assert "made-up-key-123" not in command


def test_no_key_is_passed_when_its_variable_is_unset(
    setup_files: dict[str, Path], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("EXAMPLE_API_KEY", raising=False)
    ended = Executed(stdout="halter: prompt ended: completed\n")
    _, env = halter_call(run_agent(setup_files, ended, "Do the task."))
    assert env == {"SSL_CERT_FILE": CERTIFICATES}


def test_a_model_given_to_harbor_is_refused(setup_files: dict[str, Path]) -> None:
    with pytest.raises(ValueError, match="leave out -m"):
        make_agent(setup_files, model_name="example/example-model")


def test_the_context_gets_the_sessions_tokens_and_cost(setup_files: dict[str, Path]) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    record = session / "record.jsonl"
    shutil.copy(RECORD, record)
    with record.open("a") as file:
        file.write('{"seq":20,"type":"prompt_ended","session_totals":')
    context = AgentContext()
    make_agent(setup_files).populate_context_post_run(context)
    # The fixture's last whole prompt_ended line: 3,800 fresh, 5,400 cached, 260 out, $0.00269.
    assert context.n_input_tokens == 9200
    assert context.n_cache_tokens == 5400
    assert context.n_output_tokens == 260
    assert context.cost_usd == 0.00269
    assert context.metadata == {
        "halter_session_id": "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90",
        "end_reason": "cancelled",
    }


def write_prompt_ended(session: Path, usage: dict[str, int], cost: float) -> None:
    session.mkdir(parents=True)
    totals = {"turns": 1, "usage": usage, "cost_usd": cost}
    line = {"type": "prompt_ended", "reason": "completed", "session_totals": totals}
    (session / "record.jsonl").write_text(json.dumps(line) + "\n")


def test_the_newest_session_gives_the_tokens_and_cache_writes_count_as_input(
    setup_files: dict[str, Path],
) -> None:
    sessions = setup_files["logs"] / "halter"
    older = {"input_tokens": 1, "cache_read_tokens": 1, "cache_write_tokens": 1, "output_tokens": 1}
    write_prompt_ended(sessions / "0194f3a2-0000-7000-8000-000000000001", older, 0.5)
    newer = {
        "input_tokens": 100,
        "cache_read_tokens": 20,
        "cache_write_tokens": 3,
        "output_tokens": 9,
    }
    write_prompt_ended(sessions / "0194f3a2-0000-7000-8000-000000000002", newer, 0.25)
    context = AgentContext()
    make_agent(setup_files).populate_context_post_run(context)
    assert (context.n_input_tokens, context.n_cache_tokens, context.n_output_tokens) == (123, 20, 9)
    assert context.cost_usd == 0.25


def test_the_context_is_left_empty_without_a_record(setup_files: dict[str, Path]) -> None:
    context = AgentContext()
    make_agent(setup_files).populate_context_post_run(context)
    assert context.is_empty()


def test_the_context_is_left_empty_when_no_prompt_ended(setup_files: dict[str, Path]) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    (session / "record.jsonl").write_text(RECORD.read_text().splitlines()[0] + "\n")
    context = AgentContext()
    make_agent(setup_files).populate_context_post_run(context)
    assert context.is_empty()


STAND_IN_HALTER = """\
#!/bin/sh
# A made-up halter: echoes the instruction as an event, writes two lines on standard error and
# exits as a model failure, or, with "wait" as the instruction, waits for SIGTERM like a cancel.
read -r instruction
echo "{\\"instruction\\": \\"$instruction\\"}"
echo "halter: retrying" >&2
if [ "$instruction" = wait ]; then
  trap 'kill $child; echo "halter: prompt ended: cancelled" >&2; exit 130' TERM
  sleep 30 &
  child=$!
  echo ready > "$READY_PIPE"
  wait $child
fi
echo "halter: prompt ended: model_error (rate_limited)" >&2
exit 3
"""


@pytest.fixture
def local_paths(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> dict[str, Path]:
    paths = {
        name: tmp_path / name
        for name in ["BINARY", "INSTRUCTION", "EVENTS", "STDERR", "PID_FILE", "PROFILE"]
    }
    for name, path in paths.items():
        monkeypatch.setattr(harbor_agent, name, str(path))
    paths["BINARY"].write_text(STAND_IN_HALTER)
    paths["BINARY"].chmod(0o755)
    return paths


def test_the_shell_command_prints_halters_last_line_and_exits_with_its_status(
    setup_files, local_paths: dict[str, Path]
) -> None:
    local_paths["INSTRUCTION"].write_text("solve it\n")
    shell = subprocess.run(
        ["sh", "-c", make_agent(setup_files).command()], capture_output=True, text=True
    )
    assert shell.returncode == 3
    assert shell.stdout == "halter: prompt ended: model_error (rate_limited)\n"
    assert local_paths["EVENTS"].read_text() == '{"instruction": "solve it"}\n'


def test_the_stop_command_cancels_a_running_halter(
    setup_files, local_paths: dict[str, Path], tmp_path: Path
) -> None:
    local_paths["INSTRUCTION"].write_text("wait\n")
    ready = tmp_path / "ready"
    os.mkfifo(ready)
    # Halter can be ready before the shell has written its process id. On a pipe the stop command
    # waits for it.
    os.mkfifo(local_paths["PID_FILE"])
    running = subprocess.Popen(
        ["sh", "-c", make_agent(setup_files).command()],
        stdout=subprocess.PIPE,
        text=True,
        env={**os.environ, "READY_PIPE": str(ready)},
    )
    try:
        assert ready.read_text() == "ready\n"
        assert subprocess.run(["sh", "-c", stop_command()], timeout=3).returncode == 0
        stdout, _ = running.communicate(timeout=3)
    finally:
        running.kill()
    assert running.returncode == 130
    assert stdout == "halter: prompt ended: cancelled\n"


def test_the_stop_command_does_nothing_when_halter_never_started(
    local_paths: dict[str, Path],
) -> None:
    assert subprocess.run(["sh", "-c", stop_command()], timeout=3).returncode == 0


@pytest.mark.parametrize(
    ("form", "name"),
    [
        (HalterAgent, "halter"),
        (HalterBaseline, "halter-baseline"),
        (HalterCandidate, "halter-candidate"),
    ],
)
def test_each_named_form_reports_its_name_to_harbor(
    setup_files: dict[str, Path], form: type[HalterAgent], name: str
) -> None:
    assert make_agent(setup_files, form).to_agent_info().name == name


@pytest.mark.parametrize("form", [HalterBaseline, HalterCandidate])
def test_a_named_form_runs_like_the_adapter(
    setup_files: dict[str, Path], form: type[HalterAgent]
) -> None:
    agent = make_agent(setup_files, form, max_seconds=600)
    plain = make_agent(setup_files, max_seconds=600)
    assert (agent.command(), agent.session_env()) == (plain.command(), plain.session_env())


def test_the_eval_tool_grades_a_malformed_request_and_loses_a_rejected_certificate() -> None:
    # The eval tool's table grades a malformed request and loses a rejected certificate.
    graded = error_for_last_line("halter: prompt ended: model_error (bad_request)")
    lost = error_for_last_line("halter: prompt ended: model_error (certificate_rejected)")
    assert graded is not None and lost is not None
    assert COUNTED_FOR_CLASS[graded.__name__] is Counted.GRADED
    assert COUNTED_FOR_CLASS[lost.__name__] is Counted.LOST


def test_a_finished_trial_leaves_its_trace_beside_the_record(setup_files: dict[str, Path]) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    shutil.copy(RECORD, session / "record.jsonl")
    make_agent(setup_files).populate_context_post_run(AgentContext())
    trace = json.loads((setup_files["logs"] / "trajectory.json").read_text())
    assert trace["schema_version"] == "ATIF-v1.7"
    assert trace["final_metrics"]["total_cost_usd"] == 0.00269


def test_a_trace_holds_those_of_the_helpers_and_does_without_a_damaged_one(
    setup_files: dict[str, Path],
) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d97"
    for name in ("1", "2", "3", "4", "notes"):
        (session / "helpers" / name).mkdir(parents=True)
        shutil.copy(RECORD, session / "helpers" / name / "record.jsonl")
    (session / "helpers/1/record.jsonl").unlink()
    (session / "helpers/1/record.jsonl").symlink_to(RECORD)
    (session / "helpers/3/record.jsonl").write_text('{"type": "session_started"}\n')
    (session / "helpers/4/record.jsonl").write_text("{}\n")
    shutil.copy(RECORD.with_name("helper_record.jsonl"), session / "record.jsonl")
    make_agent(setup_files).populate_context_post_run(AgentContext())
    trace = json.loads((setup_files["logs"] / "trajectory.json").read_text())
    nested = trace["subagent_trajectories"]
    assert [each["trajectory_id"] for each in nested] == ["helper-2"]


def test_a_record_that_makes_no_trace_still_gives_harbor_its_tokens(
    setup_files: dict[str, Path],
) -> None:
    sessions = setup_files["logs"] / "halter"
    usage = {
        "input_tokens": 100,
        "cache_read_tokens": 20,
        "cache_write_tokens": 3,
        "output_tokens": 9,
    }
    write_prompt_ended(sessions / "0194f3a2-0000-7000-8000-000000000002", usage, 0.25)
    context = AgentContext()
    make_agent(setup_files).populate_context_post_run(context)
    assert not (setup_files["logs"] / "trajectory.json").exists()
    assert context.cost_usd == 0.25


def test_a_trace_that_cant_be_written_still_gives_harbor_its_tokens(
    setup_files: dict[str, Path],
) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    shutil.copy(RECORD, session / "record.jsonl")
    # A folder where the trace file would go makes the write fail.
    (setup_files["logs"] / "trajectory.json").mkdir()
    context = AgentContext()
    make_agent(setup_files).populate_context_post_run(context)
    assert context.cost_usd == 0.00269


def test_a_link_planted_where_the_trace_goes_is_not_followed(
    setup_files: dict[str, Path], tmp_path: Path
) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    shutil.copy(RECORD, session / "record.jsonl")
    target = tmp_path / "host-file.txt"
    target.write_text("left alone\n")
    (setup_files["logs"] / "trajectory.json").symlink_to(target)
    make_agent(setup_files).populate_context_post_run(AgentContext())
    assert target.read_text() == "left alone\n"
    trace = setup_files["logs"] / "trajectory.json"
    assert not trace.is_symlink()
    assert json.loads(trace.read_text())["schema_version"] == "ATIF-v1.7"


def test_a_dangling_link_planted_where_the_trace_goes_creates_nothing_outside(
    setup_files: dict[str, Path], tmp_path: Path
) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    shutil.copy(RECORD, session / "record.jsonl")
    (setup_files["logs"] / "trajectory.json").symlink_to(tmp_path / "made-by-the-link.txt")
    make_agent(setup_files).populate_context_post_run(AgentContext())
    assert not (tmp_path / "made-by-the-link.txt").exists()


def test_a_file_planted_where_the_trace_goes_is_replaced(setup_files: dict[str, Path]) -> None:
    session = setup_files["logs"] / "halter" / "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90"
    session.mkdir(parents=True)
    shutil.copy(RECORD, session / "record.jsonl")
    (setup_files["logs"] / "trajectory.json").write_text("planted\n")
    make_agent(setup_files).populate_context_post_run(AgentContext())
    assert json.loads((setup_files["logs"] / "trajectory.json").read_text())["session_id"]
