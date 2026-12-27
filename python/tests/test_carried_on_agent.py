"""Check that CarriedOnAgent rebuilds a try, gives its session the next message and tries the
reports on the work it leaves."""

import asyncio
import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

import pytest
from harbor.models.agent.context import AgentContext
from test_harbor_agent import ENDED_WELL, Executed, FakeSandbox, make_agent
from test_harbor_agent import setup_files as setup_files

from halter_harness.carried_on_agent import PRINTED_AFTER, TRIED_AGAIN, CarriedOnAgent
from halter_harness.harbor_agent import BINARY, INSTRUCTION, PROFILE, SESSIONS
from halter_harness.inspected_tries import folder_of
from halter_harness.inspector_agent import CHANGES, FILES_BEFORE, RECORD, rebuild_command
from halter_harness.reports_to_check import read_reports
from halter_harness.reports_tried_again import (
    note_shared_files_command,
    report_script,
    try_again_script,
)

TRY_AGAIN = f"bash {TRIED_AGAIN}/try-again.sh"
SESSION = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d97"
FINDING = {"problem": "SURE. Late", "words": "in time", "command": "cat days", "printed": "3"}
REPORT = {
    "finding": FINDING,
    "is_true": True,
    "is_the_failure": False,
    "ran_before": ["echo 3 > days"],
}


@dataclass
class TaskSandbox(FakeSandbox):
    """The sandbox of the task `calendar-days`, whose Halter can resume."""

    environment_name: str = "calendar-days"
    resumed: Executed = field(default_factory=lambda: ENDED_WELL)

    async def exec(
        self, command: str, env: dict[str, str] | None = None, user: str | None = None, **_: Any
    ) -> Executed:
        if command == f"{BINARY} resume --help":
            self.commands.append((command, None, None))
            return Executed(stdout="      --when-asked <WHO>\n      --no-checkpoints\n")
        if BINARY in command and " resume " in command:
            self.commands.append((command, None, None))
            return self.resumed
        return await super().exec(command, env, user)


def agent(files: dict[str, Path], tmp_path: Path, *, gives_reports: bool) -> CarriedOnAgent:
    """An agent that carries on the second try of each task."""
    folder = folder_of(tmp_path / "tries", "calendar-days", 2)
    folder.mkdir(parents=True)
    (folder / "record.jsonl").write_text(json.dumps({"session_id": SESSION}) + "\nmore\n")
    (folder / "changes.patch").write_text("the changes\n")
    (folder / "reports.json").write_text(json.dumps([REPORT]))
    (tmp_path / "message.md").write_text("Look again.\n")
    made = make_agent(
        files,
        CarriedOnAgent,
        tries=str(tmp_path / "tries"),
        number=2,
        arm="with-reports",
        instructions=str(tmp_path / "message.md"),
        gives_reports=gives_reports,
        max_cost_usd=4.0,
    )
    assert isinstance(made, CarriedOnAgent)
    return made


def ran(made: CarriedOnAgent, sandbox: TaskSandbox) -> list[str]:
    """What the agent ran in the sandbox."""
    asyncio.run(made.run("Harbor's words", sandbox, AgentContext()))  # type: ignore[arg-type]
    return [command for command, _, _ in sandbox.commands]


def test_the_session_goes_on_in_the_rebuilt_try(
    setup_files: dict[str, Path], tmp_path: Path
) -> None:
    sandbox = TaskSandbox()
    commands = ran(agent(setup_files, tmp_path, gives_reports=False), sandbox)
    assert sandbox.uploads[RECORD].startswith(b'{"session_id"')
    assert sandbox.uploads[CHANGES] == b"the changes\n"
    folder = f"{SESSIONS}/{SESSION}"
    [resumed] = [n for n, command in enumerate(commands) if f"{BINARY} resume --output" in command]
    place = {
        name: next(n for n, c in enumerate(commands) if name in c)
        for name in (
            f"touch {FILES_BEFORE}",
            rebuild_command(),
            f"cp {RECORD} {folder}/record.jsonl",
        )
    }
    assert list(place.values()) == sorted(place.values())
    assert max(place.values()) < resumed
    assert PROFILE not in commands[resumed]
    assert "--when-asked refuse --no-checkpoints" in commands[resumed]
    assert "--max-cost-usd 4.0" in commands[resumed]
    assert f"{SESSION} - < {INSTRUCTION}" in commands[resumed]


@pytest.mark.parametrize("gives_reports", [True, False])
def test_the_message_holds_the_reports_only_where_they_are_given(
    setup_files: dict[str, Path], tmp_path: Path, gives_reports: bool
) -> None:
    sandbox = TaskSandbox()
    ran(agent(setup_files, tmp_path, gives_reports=gives_reports), sandbox)
    message = sandbox.uploads[INSTRUCTION].decode()
    told = "\nREPORT 1\nProblem: Late\nWords it says are broken: in time\n"
    told += "Command: cat days\nPrinted: 3\n"
    assert message == "Look again.\n" + (told if gives_reports else "")


def test_each_report_is_tried_again_after_the_session(
    setup_files: dict[str, Path], tmp_path: Path
) -> None:
    sandbox = TaskSandbox()
    commands = ran(agent(setup_files, tmp_path, gives_reports=False), sandbox)
    assert sandbox.uploads[f"{TRIED_AGAIN}/report-1.sh"].decode() == report_script(
        read_reports(tmp_path / "tries/calendar-days/2")[0]
    )
    script = sandbox.uploads[f"{TRIED_AGAIN}/try-again.sh"].decode()
    assert script == try_again_script(1, TRIED_AGAIN, PRINTED_AFTER)
    assert commands[-1].endswith(TRY_AGAIN)
    noted = [n for n, c in enumerate(commands) if note_shared_files_command(TRIED_AGAIN) in c]
    assert noted
    assert noted[0] < next(n for n, c in enumerate(commands) if " resume --output" in c)


def test_a_session_that_broke_off_raises_and_no_report_is_tried(
    setup_files: dict[str, Path], tmp_path: Path
) -> None:
    sandbox = TaskSandbox(resumed=Executed(stdout="halter: prompt ended: cancelled\n"))
    with pytest.raises(Exception, match="cancelled"):
        ran(agent(setup_files, tmp_path, gives_reports=False), sandbox)
    assert not any(TRY_AGAIN in command for command, _, _ in sandbox.commands)


def test_the_results_can_tell_the_arm(setup_files: dict[str, Path], tmp_path: Path) -> None:
    context: Any = AgentContext()
    agent(setup_files, tmp_path, gives_reports=False).populate_context_post_run(context)
    assert context.metadata["arm"] == "with-reports"


def test_harbor_is_given_the_cost_of_the_new_prompt_alone(
    setup_files: dict[str, Path], tmp_path: Path
) -> None:
    made = agent(setup_files, tmp_path, gives_reports=False)
    session = made.logs_dir / "halter/s1"
    session.mkdir(parents=True)
    usage = {"input_tokens": 1, "output_tokens": 2, "cache_read_tokens": 3, "cache_write_tokens": 4}
    line = {
        "type": "prompt_ended",
        "reason": "completed",
        "prompt_totals": {"cost_usd": 0.25, "usage": usage},
        "session_totals": {"cost_usd": 1.0, "usage": usage},
    }
    (session / "record.jsonl").write_text(json.dumps(line) + "\n")
    context: Any = AgentContext()
    made.populate_context_post_run(context)
    assert context.cost_usd == 0.25
