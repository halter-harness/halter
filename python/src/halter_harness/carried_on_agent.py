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
from halter_harness.job_files import CARRIED_ON
from halter_harness.reports_to_check import Report, as_told, read_reports
from halter_harness.reports_tried_again import (
    note_shared_files_command,
    report_script,
    try_again_script,
)

# What a report's command prints after the work, a file for each report. Harbor copies it out.
PRINTED_AFTER = "/logs/agent/printed-after"
# Where the reports are tried again, open to the user of the sandbox.
TRIED_AGAIN = f"{INSTALL_DIR}/reports"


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
    counted_totals = "prompt_totals"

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
        """Carry the session on, and then try each report again on the work it left."""
        await super().run(instruction, environment, context)
        reports = read_reports(self._folder(environment))
        for number, report in enumerate(reports, start=1):
            script = f"{TRIED_AGAIN}/report-{number}.sh"
            await self.upload_text(environment, report_script(report), script)
        script = f"{TRIED_AGAIN}/try-again.sh"
        text = try_again_script(len(reports), TRIED_AGAIN, PRINTED_AFTER)
        await self.upload_text(environment, text, script)
        await self.exec_as_agent(environment, command=f"bash {script}")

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
        made = f"mkdir -m 777 {TRIED_AGAIN}"
        listed = f"touch {FILES_BEFORE} && chmod 666 {FILES_BEFORE}"
        await self.exec_as_root(
            environment, command=f"chmod 644 {RECORD} {CHANGES} && {listed} && {made}"
        )
        await self.exec_as_agent(environment, command=rebuild_command())
        await self.exec_as_agent(environment, command=note_shared_files_command(TRIED_AGAIN))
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
        """As for any session, with the arm's name beside it. The tokens and cost are those of the
        new prompt, since the try was paid for before."""
        super().populate_context_post_run(context)
        context.metadata = {**(context.metadata or {}), "arm": self._carried_on.arm}


def _as_given(reports: list[Report]) -> str:
    """The reports as the model gets them. It isn't told of the files that an inspector made for a
    command, since a session's inspector has put everything back by then."""
    return as_told([replace(report, ran_before=()) for report in reports])
