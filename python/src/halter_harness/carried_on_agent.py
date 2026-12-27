"""Harbor's way to carry on a finished session with one more message, in its task's sandbox.

It shows what a model does when its work comes back to it, with an inspector's reports or without.
"""

import json
import shlex
from dataclasses import replace
from pathlib import Path
from typing import Any, override

from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext
from pydantic import Field

from halter_harness.harbor_agent import INSTALL_DIR, SESSIONS, HalterAgent, HalterAgentOptions
from halter_harness.inspected_tries import CHANGES_FILE, RECORD_FILE, folder_of
from halter_harness.inspector_agent import CHANGES, FILES_BEFORE, RECORD, rebuild_command
from halter_harness.reports_to_check import Report, as_told, read_reports

CARRIED_ON = "halter-carried-on"
# What a report's command prints after the work, a file for each report. Harbor copies it out.
PRINTED_AFTER = "/logs/agent/printed-after"
# The finished work, kept while the reports' commands run.
_KEPT = f"{INSTALL_DIR}/finished"
# How long the commands of one report may take.
_COMMAND_SECONDS = 60
# After this long no further report's commands are started, so that the task's own time limit never
# comes in the middle of putting the project back.
_ALL_COMMANDS_SECONDS = 900


class CarriedOnAgentOptions(HalterAgentOptions):
    """The settings `CarriedOnAgent` takes besides those of `HalterAgent`."""

    tries: str = Field(description="The folder on this machine that holds the chosen tries.")
    number: int = Field(ge=1, description="Which try of the trial's task is carried on.")
    arm: str = Field(description="The name that the results are counted under.")
    instructions: str = Field(description="The file with the next message to the model.")
    gives_reports: bool = Field(
        description="Whether the reports that lie beside the try stand below the message."
    )


class CarriedOnAgent(HalterAgent):
    """Carries on the session of one finished try of the trial's task."""

    options_model = CarriedOnAgentOptions
    subcommand = "resume"

    def __init__(self, logs_dir: Path, model_name: str | None = None, **kwargs: Any) -> None:
        """Check the settings."""
        super().__init__(logs_dir, model_name, **kwargs)
        if not isinstance(self.options, CarriedOnAgentOptions):
            raise TypeError("Harbor did not parse CarriedOnAgent's settings")
        self._carried_on = self.options
        self._session = ""

    @staticmethod
    @override
    def name() -> str:
        return CARRIED_ON

    @override
    async def run(
        self, instruction: str, environment: BaseEnvironment, context: AgentContext
    ) -> None:
        """Carry the session on, and then run each report's command on the work it left."""
        await super().run(instruction, environment, context)
        reports = read_reports(self._folder(environment))
        for number, report in enumerate(reports, start=1):
            script = f"{INSTALL_DIR}/report-{number}.sh"
            commands = "\n".join([*report.ran_before, report.finding["command"]])
            await self.upload_text(environment, commands + "\n", script)
        await self.exec_as_root(environment, command=f"mkdir -m 777 {_KEPT}")
        await self.exec_as_agent(environment, command=symptoms_command(len(reports)))

    def _folder(self, environment: BaseEnvironment) -> Path:
        options = self._carried_on
        return folder_of(Path(options.tries), environment.environment_name, options.number)

    @override
    async def bring_work(self, instruction: str, environment: BaseEnvironment) -> None:
        """Rebuild the try and put its session where Halter looks for it. Fails when its changes
        don't fit the files of the task's sandbox."""
        folder = self._folder(environment)
        # Harbor's instruction is the task, and the session holds it already.
        message = Path(self._carried_on.instructions).read_text().rstrip() + "\n"
        if self._carried_on.gives_reports:
            message += f"\n{_as_given(read_reports(folder))}"
        await super().bring_work(message, environment)
        with (folder / RECORD_FILE).open() as record:
            self._session = json.loads(record.readline())["session_id"]
        for source, target in ((RECORD_FILE, RECORD), (CHANGES_FILE, CHANGES)):
            await environment.upload_file(folder / source, target)
        listed = f"touch {FILES_BEFORE} && chmod 666 {FILES_BEFORE}"
        await self.exec_as_root(environment, command=f"chmod 644 {RECORD} {CHANGES} && {listed}")
        await self.exec_as_agent(environment, command=rebuild_command())
        session = shlex.quote(f"{SESSIONS}/{self._session}")
        await self.exec_as_agent(
            environment, command=f"mkdir -p {session} && cp {RECORD} {session}/{RECORD_FILE}"
        )

    @override
    def profile_flags(self) -> list[str]:
        """None: a session keeps the profile it began with."""
        return []

    @override
    def work_arguments(self) -> list[str]:
        """The session, and that its next message comes on standard input."""
        return [self._session, "-"]

    @override
    def populate_context_post_run(self, context: AgentContext) -> None:
        """As for any session, with the arm's name beside it."""
        super().populate_context_post_run(context)
        context.metadata = {**(context.metadata or {}), "arm": self._carried_on.arm}


def _as_given(reports: list[Report]) -> str:
    """The reports as the model gets them. It isn't told of the files that an inspector made for a
    command, since a session's inspector has put everything back by then."""
    return as_told([replace(report, ran_before=()) for report in reports])


def symptoms_command(reports: int) -> str:
    """The shell command that runs each report's commands on the finished work and keeps what they
    print. The project is put back after each, so none sees what another one left, and the tests
    that grade the work see none of it. When they take too long, the last ones are left out."""
    put_back = f'find "$PWD" -mindepth 1 -delete && cp -a {_KEPT}/. "$PWD"'
    return (
        f'mkdir -p {PRINTED_AFTER} && cp -a "$PWD/." {_KEPT} && '
        f"SECONDS=0 && for n in $(seq {reports}); do "
        f"[ $SECONDS -lt {_ALL_COMMANDS_SECONDS} ] || break; "
        f"timeout -k 5 {_COMMAND_SECONDS} bash {INSTALL_DIR}/report-$n.sh "
        f"> {PRINTED_AFTER}/$n.txt 2>&1 < /dev/null; "
        f"{put_back} || exit 1; done"
    )
