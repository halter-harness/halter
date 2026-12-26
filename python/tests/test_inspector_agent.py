"""Check that InspectorAgent rebuilds a try in the task's sandbox and starts the inspector on it."""

import asyncio
import json
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

import pytest
from harbor.models.agent.context import AgentContext
from test_harbor_agent import ENDED_WELL, Executed, FakeSandbox, make_agent
from test_harbor_agent import RECORD as MADE_UP_RECORD
from test_harbor_agent import setup_files as setup_files

from halter_harness import inspector_agent
from halter_harness.harbor_agent import BINARY, INSTRUCTION
from halter_harness.inspected_tries import folder_of
from halter_harness.inspector_agent import (
    BEFORE,
    CHANGES,
    FILES_BEFORE,
    INSTRUCTIONS,
    RECORD,
    InspectorAgent,
    copy_command,
    rebuild_command,
    trust_command,
)
from halter_harness.reports_to_check import ran_before_file

SESSION = "0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d97"


@dataclass
class TaskSandbox(FakeSandbox):
    """The sandbox of the task `calendar-days`, whose Halter can inspect."""

    environment_name: str = "calendar-days"

    async def exec(self, command: str, **given: object) -> Executed:
        if command == f"{BINARY} inspect --help":
            self.commands.append((command, None, None))
            return Executed(stdout=self.run_help)
        if BINARY in command and " inspect " in command:
            self.commands.append((command, None, None))
            return ENDED_WELL
        return await super().exec(command, **given)  # type: ignore[arg-type]


@pytest.fixture
def agent(setup_files: dict[str, Path], tmp_path: Path) -> InspectorAgent:
    """An inspector of the second try of each task."""
    folder = folder_of(tmp_path / "tries", "calendar-days", 2)
    folder.mkdir(parents=True)
    (folder / "record.jsonl").write_text("the record\n")
    (folder / "changes.patch").write_text("the changes\n")
    (tmp_path / "words.md").write_text("Try each point.\n")
    made = make_agent(
        setup_files,
        InspectorAgent,
        tries=str(tmp_path / "tries"),
        number=2,
        arm="tries-the-points",
        instructions=str(tmp_path / "words.md"),
    )
    assert isinstance(made, InspectorAgent)
    return made


def test_the_try_is_brought_and_rebuilt_before_the_inspector_starts(
    agent: InspectorAgent,
) -> None:
    sandbox = TaskSandbox()
    asyncio.run(agent.run("Harbor's words", sandbox, AgentContext()))  # type: ignore[arg-type]
    assert sandbox.uploads[RECORD] == b"the record\n"
    assert sandbox.uploads[CHANGES] == b"the changes\n"
    assert sandbox.uploads[INSTRUCTIONS] == b"Try each point.\n"
    assert sandbox.uploads[INSTRUCTION] == b"Harbor's words"
    commands = [command for command, _, _ in sandbox.commands]
    [rebuilt] = [place for place, command in enumerate(commands) if "git apply" in command]
    [started] = [place for place, one in enumerate(commands) if f"{BINARY} inspect --prof" in one]
    assert rebuilt < started
    told = (
        f"{RECORD} --changes {CHANGES} --files-before {FILES_BEFORE} --instructions {INSTRUCTIONS}"
    )
    assert told in commands[started]
    # Without checkpoints, Halter could not put back what the inspector changes.
    assert "--sandbox outside" in commands[started]
    assert "--no-checkpoints" not in commands[started]
    assert "--when-asked refuse" in commands[started]


@pytest.mark.parametrize("is_chosen", [False, True])
def test_the_chosen_words_are_used_once_they_are_there(
    setup_files: dict[str, Path], agent: InspectorAgent, tmp_path: Path, is_chosen: bool
) -> None:
    chosen = tmp_path / "chosen.md"
    waiting = make_agent(
        setup_files,
        InspectorAgent,
        tries=str(tmp_path / "tries"),
        number=2,
        arm="reads",
        instructions=str(tmp_path / "words.md"),
        chosen_instructions=str(chosen),
    )
    if is_chosen:
        chosen.write_text("Look twice.\n")
    sandbox = TaskSandbox()
    asyncio.run(waiting.run("Harbor's words", sandbox, AgentContext()))  # type: ignore[arg-type]
    expected = b"Look twice.\n" if is_chosen else b"Try each point.\n"
    assert sandbox.uploads[INSTRUCTIONS] == expected


def test_one_who_checks_gets_the_reports_and_the_project_from_before_the_work(
    setup_files: dict[str, Path], agent: InspectorAgent, tmp_path: Path
) -> None:
    finding = {"problem": "SURE, HIGH. It never ends.", "words": "end", "command": "make"}
    judged = {"is_true": False, "is_the_failure": False}
    report = {"finding": {**finding, "printed": "..."}, **judged}
    by_files = {**report, "ran_before": ["mkdir /tmp/a", "touch /tmp/a/b"]}
    folder = folder_of(tmp_path / "tries", "calendar-days", 2)
    (folder / "reports.json").write_text(json.dumps([report, by_files]))
    checker = make_agent(
        setup_files,
        InspectorAgent,
        tries=str(tmp_path / "tries"),
        number=2,
        arm="checks",
        instructions=str(tmp_path / "words.md"),
        checks_reports=True,
    )
    sandbox = TaskSandbox()
    asyncio.run(checker.run("Harbor's words", sandbox, AgentContext()))  # type: ignore[arg-type]
    told = sandbox.uploads[INSTRUCTIONS].decode()
    assert told.startswith("Try each point.\n\nREPORT 1\nProblem: It never ends.\n")
    assert sandbox.uploads[ran_before_file(2)] == b"mkdir /tmp/a\n\ntouch /tmp/a/b\n"
    assert ran_before_file(2) in told
    assert ran_before_file(1) not in told
    # What the judge said would give the answer away.
    assert "true" not in told.lower()
    commands = [command for command, _, _ in sandbox.commands]
    [rebuilt] = [place for place, command in enumerate(commands) if "git apply" in command]
    [copied] = [place for place, command in enumerate(commands) if copy_command() in command]
    [trusted] = [place for place, command in enumerate(commands) if trust_command() in command]
    assert copied < rebuilt
    assert trusted < commands.index(
        next(one for one in commands if f"{BINARY} inspect --prof" in one)
    )


def test_an_inspector_gets_no_copy_of_the_project(agent: InspectorAgent) -> None:
    sandbox = TaskSandbox()
    asyncio.run(agent.run("Harbor's words", sandbox, AgentContext()))  # type: ignore[arg-type]
    assert not any(BEFORE in command for command, _, _ in sandbox.commands)


def test_the_trace_is_the_inspectors_own_and_the_arm_is_told(
    agent: InspectorAgent, setup_files: dict[str, Path]
) -> None:
    session = setup_files["logs"] / "halter" / SESSION
    (session / "helpers/1").mkdir(parents=True)
    shutil.copy(MADE_UP_RECORD, session / "helpers/1/record.jsonl")
    shutil.copy(MADE_UP_RECORD.with_name("helper_record.jsonl"), session / "record.jsonl")
    context = AgentContext()
    agent.populate_context_post_run(context)
    trace = json.loads((setup_files["logs"] / "trajectory.json").read_text())
    assert trace["final_metrics"]["total_cost_usd"] == 0.00269
    assert context.metadata is not None
    assert context.metadata["arm"] == "tries-the-points"
    assert context.metadata["halter_session_id"] == SESSION


def test_the_arm_is_told_also_when_halter_left_nothing(agent: InspectorAgent) -> None:
    context = AgentContext()
    agent.populate_context_post_run(context)
    assert context.metadata == {"arm": "tries-the-points"}


def test_a_trace_that_cant_be_written_costs_no_trial(
    agent: InspectorAgent, setup_files: dict[str, Path]
) -> None:
    session = setup_files["logs"] / "halter" / SESSION
    (session / "helpers/1").mkdir(parents=True)
    shutil.copy(MADE_UP_RECORD, session / "helpers/1/record.jsonl")
    shutil.copy(MADE_UP_RECORD, session / "record.jsonl")
    (setup_files["logs"] / "trajectory.json/in-the-way").mkdir(parents=True)
    context = AgentContext()
    agent.populate_context_post_run(context)
    assert context.cost_usd is not None


def git(folder: Path, *arguments: str) -> str:
    """What git prints for a command in `folder`."""
    return subprocess.run(
        ["git", "-c", "user.name=a", "-c", "user.email=a@example.com", *arguments],
        cwd=folder,
        check=True,
        capture_output=True,
        text=True,
    ).stdout


@pytest.fixture
def project(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    """A committed project, and the files the rebuild reads and writes, all in a folder of the
    test's own."""
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.setattr(inspector_agent, "CHANGES", str(tmp_path / "changes.patch"))
    monkeypatch.setattr(inspector_agent, "FILES_BEFORE", str(tmp_path / "files.txt"))
    project = tmp_path / "project"
    (project / "src").mkdir(parents=True)
    (project / "src/dates.py").write_text("def days():\n    return 0\n")
    (project / "logo.bin").write_bytes(bytes(range(256)))
    git(project, "init", "-q")
    git(project, "add", "-A")
    git(project, "commit", "-qm", "Start")
    (project / "ignored.txt").write_text("not in git\n")
    return project


def rebuild(project: Path) -> int:
    """The exit code of the rebuild in `project`."""
    return subprocess.run(["bash", "-c", rebuild_command()], cwd=project, check=False).returncode


def test_the_rebuild_commits_what_the_try_changed_and_lists_what_was_there(
    project: Path, tmp_path: Path
) -> None:
    """New files, deleted ones and binary ones too."""
    (project / "src/dates.py").write_text("def days():\n    return 1\n")
    (project / "new.bin").write_bytes(bytes(reversed(range(256))))
    (project / "logo.bin").unlink()
    git(project, "add", "src", "new.bin", "logo.bin")
    (tmp_path / "changes.patch").write_text(git(project, "diff", "--cached", "--binary"))
    git(project, "reset", "-q", "--hard")
    # A copied image has files of another time than its index says.
    (project / "src/dates.py").touch()
    # The project's own hook may need a program that isn't there.
    hook = project / ".git/hooks/post-checkout"
    hook.parent.mkdir(exist_ok=True)
    hook.write_text("#!/bin/sh\nexit 2\n")
    hook.chmod(0o755)

    assert rebuild(project) == 0

    assert (project / "src/dates.py").read_text() == "def days():\n    return 1\n"
    assert (project / "new.bin").read_bytes() == bytes(reversed(range(256)))
    assert not (project / "logo.bin").exists()
    assert git(project, "status", "--short") == "?? ignored.txt\n"
    assert git(project, "rev-list", "--count", "HEAD") == "2\n"
    assert git(project, "branch", "--show-current") == "the-task\n"
    listed = (tmp_path / "files.txt").read_text().splitlines()
    assert sorted(listed) == ["ignored.txt", "logo.bin", "src/dates.py"]


def test_the_copy_is_one_of_its_own_and_holds_what_git_ignores(
    project: Path, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(inspector_agent, "BEFORE", str(tmp_path / "before"))
    link = tmp_path / "link"
    link.symlink_to(project)
    subprocess.run(["bash", "-c", f"cd {link} && {copy_command()}"], check=True)
    (project / "src/dates.py").write_text("the work\n")
    assert "return 0" in (tmp_path / "before/src/dates.py").read_text()
    assert (tmp_path / "before/ignored.txt").read_text() == "not in git\n"
    assert git(tmp_path / "before", "rev-list", "--count", "HEAD") == "1\n"


def test_changes_that_do_not_fit_fail_the_rebuild(project: Path, tmp_path: Path) -> None:
    """The inspector would else see work that nobody did."""
    (tmp_path / "changes.patch").write_text(
        "diff --git a/gone.py b/gone.py\n--- a/gone.py\n+++ b/gone.py\n@@ -1 +1 @@\n-a\n+b\n"
    )
    assert rebuild(project) != 0
    assert git(project, "rev-list", "--count", "HEAD") == "1\n"
