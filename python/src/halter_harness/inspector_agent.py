"""Harbor's way to inspect finished work: it rebuilds a try in the task's own sandbox and starts
`halter inspect` on it.

The task's grader then grades the rebuilt work as in any trial, so the trial also shows whether the
work still gets the grade it had. The grader takes the commits, and Halter refuses the inspector's
own Git commands that would write to the repository. One that a script of the project starts can
still do so. The session's record then says that the repository moved, and the trial is counted
apart.
"""

import shlex
from pathlib import Path
from typing import Any, override

from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext
from pydantic import Field

from halter_harness.harbor_agent import (
    INSTALL_DIR,
    HalterAgent,
    HalterAgentOptions,
)
from halter_harness.inspected_tries import CHANGES_FILE, RECORD_FILE, folder_of
from halter_harness.job_files import INSPECTOR
from halter_harness.reports_to_check import as_told, ran_before_file, read_reports

RECORD = f"{INSTALL_DIR}/{RECORD_FILE}"
CHANGES = f"{INSTALL_DIR}/{CHANGES_FILE}"
FILES_BEFORE = f"{INSTALL_DIR}/files-before.txt"
INSTRUCTIONS = f"{INSTALL_DIR}/inspector.md"
# A copy of the project as it was before the work, for one who checks reports.
BEFORE = f"{INSTALL_DIR}/before"


class InspectorAgentOptions(HalterAgentOptions):
    """The settings `InspectorAgent` takes besides those of `HalterAgent`."""

    tries: str = Field(description="The folder that halter-inspected-tries wrote.")
    number: int = Field(gt=0, description="Which try of each task to inspect, counted from 1.")
    arm: str = Field(description="The name of this inspector in the results.")
    instructions: str = Field(description="A file with the inspector's instructions.")
    chosen_instructions: str | None = Field(
        default=None, description="A file that is used in their place if it is there by then."
    )
    checks_reports: bool = Field(
        default=False, description="Whether it gets the reports that lie beside the try to check."
    )


class InspectorAgent(HalterAgent):
    """Inspects one finished try of the trial's task."""

    options_model = InspectorAgentOptions
    subcommand = "inspect"

    def __init__(self, logs_dir: Path, model_name: str | None = None, **kwargs: Any) -> None:
        """Check the settings."""
        super().__init__(logs_dir, model_name, **kwargs)
        if not isinstance(self.options, InspectorAgentOptions):
            raise TypeError("Harbor did not parse InspectorAgent's settings")
        self._inspected = self.options

    @staticmethod
    @override
    def name() -> str:
        return INSPECTOR

    @override
    async def bring_work(self, instruction: str, environment: BaseEnvironment) -> None:
        """Rebuild the try. Fails when its changes don't fit the files of the task's sandbox."""
        # Harbor's instruction is the task, and the inspector reads the task in the try's record.
        await super().bring_work(instruction, environment)
        options = self._inspected
        folder = folder_of(Path(options.tries), environment.environment_name, options.number)
        files = [
            (folder / RECORD_FILE, RECORD),
            (folder / CHANGES_FILE, CHANGES),
        ]
        for source, target in files:
            await environment.upload_file(source, target)
        told = self._instructions().read_text()
        if options.checks_reports:
            reports = read_reports(folder)
            told = f"{told.rstrip()}\n\n{as_told(reports)}"
            for number, report in enumerate(reports, start=1):
                if report.ran_before:
                    commands = "\n\n".join(report.ran_before) + "\n"
                    await self.upload_text(environment, commands, ran_before_file(number))
            await self.exec_as_root(environment, command=copy_command())
            await self.exec_as_agent(environment, command=trust_command())
        await self.upload_text(environment, told, INSTRUCTIONS)
        targets = shlex.join([target for _, target in files])
        listed = f"touch {FILES_BEFORE} && chmod 666 {FILES_BEFORE}"
        await self.exec_as_root(environment, command=f"chmod 644 {targets} && {listed}")
        await self.exec_as_agent(environment, command=rebuild_command())

    def _instructions(self) -> Path:
        chosen = self._inspected.chosen_instructions
        if chosen is not None and Path(chosen).is_file():
            return Path(chosen)
        return Path(self._inspected.instructions)

    @override
    def boundary_flags(self, run_help: str) -> list[str]:
        """As for any trial, but with checkpoints: they let Halter put back what the inspector
        changes, and without them it may not delete a folder."""
        flags = super().boundary_flags(run_help)
        return [flag for flag in flags if flag != "--no-checkpoints"]

    @override
    def work_arguments(self) -> list[str]:
        """The files that tell of the try."""
        told = [RECORD, "--changes", CHANGES, "--files-before", FILES_BEFORE]
        return [*told, "--instructions", INSTRUCTIONS]

    @override
    def save_trace(self, record: Path) -> None:
        """Save the inspector's own trace, if it left one. The session around it only starts it."""
        for trace in self.helper_traces(record.parent).values():
            try:
                self.write_trace(trace)
            except OSError as error:
                self.logger.warning("no trace for the inspector of %s: %s", record, error)

    @override
    def populate_context_post_run(self, context: AgentContext) -> None:
        """As for any session, with the arm's name beside it."""
        super().populate_context_post_run(context)
        context.metadata = {**(context.metadata or {}), "arm": self._inspected.arm}


def copy_command() -> str:
    """The shell command that copies the project as it is before the rebuild, with the files that
    Git ignores, since installed packages are often among them. It keeps the owners."""
    # The project's folder may be a link, and a copy of that would show the finished work.
    return f'mkdir {BEFORE} && cp -a "$PWD/." {BEFORE}'


def trust_command() -> str:
    """The shell command that lets Git work in the copy, which may be another user's."""
    return f"git config --global --add safe.directory {BEFORE}"


def rebuild_command() -> str:
    """The shell command that lists the project's files and then commits the try's changes, as the
    agent that made them had.

    The commit goes on a branch of its own. A patch doesn't say which branch the agent worked on,
    and an inspector would blame the work for a commit on `main`."""
    name = "-c user.name=Example -c user.email=example@example.com"
    return (
        'git config --global --add safe.directory "$PWD" && '
        f"find . -path ./.git -prune -o -type f -print | sed 's|^\\./||' > {FILES_BEFORE} && "
        # A copied image leaves the index with old file times, and `git apply` then takes each file
        # for changed.
        "{ git update-index -q --refresh || true; } && "
        # A hook of the project that fails would end the rebuild here.
        "git -c core.hooksPath=/dev/null switch --quiet --create the-task && "
        f"git apply --index --binary --whitespace=nowarn {CHANGES} && "
        f"git {name} commit --quiet --no-verify -m 'Do the task'"
    )
