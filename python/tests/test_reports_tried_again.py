"""Check that trying reports again says what still shows and leaves the finished work as it was."""

import subprocess
import sys
from pathlib import Path

import pytest

from halter_harness import reports_tried_again
from halter_harness.reports_to_check import Report
from halter_harness.reports_tried_again import (
    is_half_put_back,
    note_shared_files_command,
    report_script,
    still_shown,
    try_again_script,
)

pytestmark = pytest.mark.skipif(
    sys.platform != "linux", reason="it runs in a task's Linux sandbox, and a Mac has no `timeout`"
)


def report(command: str, printed: str = "3", *before: str) -> Report:
    """A made-up report whose command printed `printed`, after the commands `before`."""
    finding = {"problem": "Late", "words": "in time", "command": command, "printed": printed}
    return Report(finding, is_true=True, is_the_failure=False, ran_before=before)


class Sandbox:
    """A project with its shared temporary folder, on this machine."""

    def __init__(self, folder: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        self.project, self.shared = folder / "project", folder / "shared"
        self.work, self.printed = folder / "work", folder / "printed"
        for made in (self.project / ".git", self.shared, self.work):
            made.mkdir(parents=True)
        (self.project / "days").write_text("3\n")
        (self.project / ".git/HEAD").write_text("main\n")
        (self.shared / "from-the-image").touch()
        monkeypatch.setattr(reports_tried_again, "_SHARED_FOLDER", str(self.shared))
        self.run(note_shared_files_command(str(self.work)))

    def run(self, command: str, project: Path | None = None) -> int:
        """Run a command in the project and give its exit code."""
        where = project or self.project
        return subprocess.run(["bash", "-c", command], cwd=where, check=False).returncode

    def tries(self, *reports: Report, project: Path | None = None) -> list[bool | None]:
        """Try the reports again, and give which of them still show."""
        for number, one in enumerate(reports, start=1):
            (self.work / f"report-{number}.sh").write_text(report_script(one))
        script = try_again_script(len(reports), str(self.work), str(self.printed))
        (self.work / "try-again.sh").write_text(script)
        self.run(f"bash {self.work}/try-again.sh", project)
        return still_shown(reports, self.printed)

    def files(self) -> dict[str, str]:
        """What the project holds."""
        files = (path for path in self.project.rglob("*") if path.is_file())
        return {str(path.relative_to(self.project)): path.read_text() for path in files}


@pytest.fixture
def sandbox(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Sandbox:
    """A sandbox with finished work in it."""
    return Sandbox(tmp_path, monkeypatch)


WORK = {"days": "3\n", ".git/HEAD": "main\n"}


def test_no_report_sees_what_another_left_and_the_work_stays_as_it_was(sandbox: Sandbox) -> None:
    breaks = report(f"cat days; rm -r .git days; touch new {sandbox.shared}/new")
    lists = report(f"ls -A . {sandbox.shared}", ".: .git days")
    assert sandbox.tries(breaks, lists) == [True, True]
    assert "new" not in (sandbox.printed / "2.txt").read_text()
    assert "from-the-image" in (sandbox.printed / "2.txt").read_text()
    assert sandbox.files() == WORK
    assert not is_half_put_back(sandbox.printed)


def test_what_the_session_left_in_the_shared_folder_is_gone(sandbox: Sandbox) -> None:
    (sandbox.shared / "of the session").mkdir()
    assert sandbox.tries(report(f"mkdir '{sandbox.shared}/of the session' && echo 3")) == [True]


def test_a_project_behind_a_link_is_put_back(sandbox: Sandbox, tmp_path: Path) -> None:
    (tmp_path / "link").symlink_to(sandbox.project)
    sandbox.tries(report("touch new"), project=tmp_path / "link")
    assert sandbox.files() == WORK


def test_each_command_begins_in_the_project_and_only_the_last_is_quoted(sandbox: Sandbox) -> None:
    before = ("mkdir -p in && cd in && export DAY=3", "echo 3; exit 1", "echo 4 > days")
    assert sandbox.tries(report('echo "$DAY$(cat days)"', "3", *before)) == [False]
    assert (sandbox.printed / "1.txt").read_text() == "4\n"


@pytest.mark.parametrize("start", ["sleep 60", "setsid sleep 60"])
def test_nothing_that_a_command_started_goes_on_after_it(sandbox: Sandbox, start: str) -> None:
    mine = sandbox.printed / "pid"
    assert sandbox.tries(report(f"{start} & echo $! > {mine}; echo 3")) == [True]
    state = subprocess.run(
        ["ps", "-o", "stat=", "-p", mine.read_text().strip()], capture_output=True, text=True
    ).stdout
    # One that is dead and not yet waited for shows as Z.
    assert state.strip()[:1] in ("", "Z")


@pytest.mark.parametrize(
    ("command", "quoted", "shown"),
    [
        ("exit 1", "exit code 1\n(no output)", True),
        ("exit 1", "exit code 2", False),
        ("echo 3; exit 1", "exit code 1 after 8m 2s\n3", True),
        ("exit 1", "exit code 1 after 2h", True),
        ("exit 1", "exit code 2 after 12s", False),
        ("echo done", "done after 12s", False),
        ("printf 'total   3\\ndays'", " total 3 days\n", True),
        ("echo 3 >&2", "3", True),
        ("cat", "(no output)", True),
        ("exit 124", "exit code 124", True),
    ],
)
def test_a_quote_is_looked_for_as_halter_did(
    sandbox: Sandbox, command: str, quoted: str, shown: bool
) -> None:
    assert sandbox.tries(report(command, quoted)) == [shown]


def test_a_command_that_is_stopped_says_nothing_unless_it_printed_the_quote(
    sandbox: Sandbox, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # A stand-in that stops a report's command at once and notes the limit of what reads it.
    (tmp_path / "bin").mkdir()
    stand_in = tmp_path / "bin/timeout"
    stand_in.write_text(
        '#!/bin/bash\n[ "$3" = 180 ] && echo 3 && exit 124\n'
        f'echo $1 > {tmp_path}/reads-for; shift; exec "$@"\n'
    )
    stand_in.chmod(0o755)
    monkeypatch.setenv("PATH", f"{tmp_path}/bin", prepend=":")
    assert sandbox.tries(report("echo 4", "3"), report("echo 4", "4")) == [True, None]
    # What reads the output outlasts the command.
    assert int((tmp_path / "reads-for").read_text()) > 180


@pytest.mark.parametrize(
    ("command", "quoted"),
    [
        ("kill -9 $$", "stopped by signal SIGKILL"),
        ("cat", "timed out after 120 s and was stopped"),
        ("grep late $HALTER_OUTPUTS/1.txt", "late"),
    ],
)
def test_what_only_halter_can_print_is_not_judged(
    sandbox: Sandbox, command: str, quoted: str
) -> None:
    assert sandbox.tries(report(command, quoted)) == [None]


def test_output_without_end_is_cut_off(sandbox: Sandbox, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(reports_tried_again, "_MOST_PRINTED_BYTES", 1000)
    assert sandbox.tries(report("yes 3", "3"), report("yes 3", "4")) == [True, None]
    assert (sandbox.printed / "1.txt").stat().st_size == 1000


def test_no_report_is_tried_once_the_time_is_up(
    sandbox: Sandbox, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(reports_tried_again, "_ALL_REPORTS_SECONDS", 0)
    assert sandbox.tries(report("echo 3")) == [None]
    assert not is_half_put_back(sandbox.printed)


def test_a_project_that_cannot_be_put_back_is_told_of(sandbox: Sandbox) -> None:
    # The kept copy goes, so nothing can be put back.
    sandbox.tries(report(f"rm -r {sandbox.work}/finished"))
    assert is_half_put_back(sandbox.printed)
