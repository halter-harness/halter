"""Harbor's way to run Halter: install it in a task's sandbox, start it and read back its record."""

import asyncio
import json
import shlex
import tomllib
from collections.abc import Callable
from dataclasses import asdict
from pathlib import Path
from typing import Any, override

import certifi
from harbor.agents.installed.base import (
    AgentAuthenticationError,
    AgentSafetyRefusalError,
    ApiConnectionClosedError,
    ApiInternalServerError,
    ApiOverloadedError,
    ApiRateLimitError,
    ApiResponseStalledError,
    ApiUsageLimitError,
    BaseInstalledAgent,
    ContextWindowExceededError,
    ModelNotFoundError,
    NetworkConnectionError,
    NonZeroAgentExitCodeError,
    OutputTokenExceededError,
    UnknownApiError,
)
from harbor.agents.options import InstalledAgentOptions
from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext
from pydantic import Field, ValidationError

from halter_harness.atif_trace import (
    TRACE_FILENAME,
    RecordNotTraceable,
    read_record,
    trace_from_record,
)
from halter_harness.first_done import SAVED, FirstDoneSaver, Saved
from halter_harness.kept_work import ContainerKeeper, KeptAs, PatchKeeper, WorkKeeper
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason, write_new_file

INSTALL_DIR = "/installed-agent"
BINARY = f"{INSTALL_DIR}/halter"
CERTIFICATES = f"{INSTALL_DIR}/ca-certificates.pem"
PROFILE = f"{INSTALL_DIR}/profile.toml"
INSTRUCTION = f"{INSTALL_DIR}/instruction.md"

# Harbor copies everything under /logs/agent back to the trial's logs folder on the host.
SESSIONS = "/logs/agent/halter"
EVENTS = "/logs/agent/halter-events.jsonl"
STDERR = "/logs/agent/halter-stderr.txt"

# Where the running halter's process id is kept, so a timed-out run can be stopped.
PID_FILE = "/tmp/halter.pid"

# How many fifths of a second a stopped halter gets to close its record before it is killed.
STOP_WAIT_STEPS = 50

KEEPERS: dict[KeptAs, Callable[[BaseEnvironment, Path], WorkKeeper]] = {
    KeptAs.PATCH: PatchKeeper,
    KeptAs.CONTAINER: ContainerKeeper,
}

LAST_LINE_START = "halter: prompt ended: "

# Each way a prompt can end, by the name Halter's last line uses, and the Harbor error it becomes.
# None means the run worked and the verifier grades the workspace: a cap is a limit the run was
# given, not a failure.
ERROR_FOR_REASON: dict[str, type[NonZeroAgentExitCodeError] | None] = {
    "completed": None,
    "turn_cap": None,
    "time_cap": None,
    "cost_cap": None,
    # A cost cap that could not be kept because the server reported no tokens for a reply.
    "cost_unknown": None,
    # The user's check did not pass. The verifier says whether the work is right all the same.
    "check_failed": None,
    "check_not_run": None,
    # The model gave an empty reply or typed a tool call as text, also after Halter told it so.
    "no_usable_reply": None,
    "refused": AgentSafetyRefusalError,
    "output_limit": OutputTokenExceededError,
    "context_full": ContextWindowExceededError,
    "cancelled": NonZeroAgentExitCodeError,
}

# The same for `model_error`, by the kind of failure in brackets.
ERROR_FOR_MODEL_FAILURE: dict[str, type[NonZeroAgentExitCodeError]] = {
    "rate_limited": ApiRateLimitError,
    "overloaded": ApiOverloadedError,
    "server_error": ApiInternalServerError,
    "connection_lost": ApiConnectionClosedError,
    "stalled": ApiResponseStalledError,
    "quota_exhausted": ApiUsageLimitError,
    "auth_failed": AgentAuthenticationError,
    "model_not_found": ModelNotFoundError,
    "context_too_long": ContextWindowExceededError,
    # Halter builds its own requests, so a request the provider refuses as malformed is the
    # harness's fault, and its try is graded like a crash.
    "bad_request": NonZeroAgentExitCodeError,
    "bad_reply": UnknownApiError,
    # The machine could not run its own model, which says nothing about the harness.
    "local_model_stopped": UnknownApiError,
    # A status with no case of its own, such as a redirect or a conflict, comes from the
    # server or a proxy on the way, so the try is lost.
    "unexpected_status": UnknownApiError,
    # A rejected certificate means the sandbox's network is set up wrong, so the try says
    # nothing about the harness: it is lost and tried again.
    "certificate_rejected": NetworkConnectionError,
}


# What stops a record from becoming a trace. A record from another Halter version can lack a field
# the exporter reads, which shows as a KeyError or TypeError.
NOT_TRACED = (OSError, RecordNotTraceable, KeyError, TypeError, ValidationError)


class HalterAgentOptions(InstalledAgentOptions):
    """The settings `HalterAgent` takes, given to Harbor as `--ak name=value`."""

    binaries: str = Field(
        description=(
            "Folder on this machine holding static Linux builds of halter, named "
            "halter-linux-<machine> after `uname -m`, such as halter-linux-x86_64."
        ),
    )
    profile: str = Field(description="Halter profile file on this machine.")
    max_seconds: int | None = Field(
        default=None,
        gt=0,
        description=(
            "Seconds the prompt may run. Set it a little under the task's agent timeout, so "
            "Halter ends the prompt and closes its record before Harbor stops it."
        ),
    )
    max_cost_usd: float | None = Field(
        default=None,
        gt=0,
        description="Most the session may spend, in US dollars. Needs prices in the profile.",
    )
    save_first_done: KeptAs | None = Field(
        default=None,
        description=(
            "Also keep the work as it stood when the model first said it was done, so the try can "
            "be graded there and at its end: `patch` for a DeepSWE task, `container` for one whose "
            "grader looks at the whole container. Needs auto_mounting in the job's environment, "
            "and `container` needs Docker."
        ),
    )


class HalterAgent(BaseInstalledAgent):
    """Runs one Halter session per trial, on the model the profile names.

    The model comes from the profile, so Harbor's `-m` is refused rather than ignored. The key is
    read from the variable the profile's `api_key_env` names, on this machine or from `--ae`, and
    reaches Halter only through its environment. A prompt that ends at a cap counts as a finished
    run; every other ending raises the Harbor error that sorts it, named in
    `ERROR_FOR_REASON` and `ERROR_FOR_MODEL_FAILURE`.
    """

    options_model = HalterAgentOptions
    # Halter's own command that does the work.
    subcommand = "run"
    # Which totals of the record's last `prompt_ended` line are the trial's.
    counted_totals = "session_totals"

    def __init__(self, logs_dir: Path, model_name: str | None = None, **kwargs: Any) -> None:
        """Check the settings, and refuse a model given to Harbor instead of the profile."""
        if model_name:
            raise ValueError("HalterAgent takes its model from the profile, so leave out -m")
        super().__init__(logs_dir, **kwargs)
        if not isinstance(self.options, HalterAgentOptions):
            raise TypeError("Harbor did not parse HalterAgent's settings")
        self._settings = self.options
        self._boundary_flags: list[str] = []
        self._first_done: Saved | None = None

    @staticmethod
    @override
    def name() -> str:
        return "halter"

    @override
    def get_version_command(self) -> str | None:
        return f"{BINARY} --version"

    @override
    def parse_version(self, stdout: str) -> str:
        return stdout.strip().removeprefix("halter ").strip()

    @override
    async def install(self, environment: BaseEnvironment) -> None:
        """Upload the build for the sandbox's machine type and a set of root certificates."""
        machine = await environment.exec(command="uname -m")
        # Docker mixes its own warnings into the output, and `uname -m` prints last.
        lines = (machine.stdout or "").strip().splitlines()
        binary = Path(self._settings.binaries) / f"halter-linux-{lines[-1] if lines else ''}"
        if not binary.is_file():
            raise RuntimeError(f"no Halter build at {binary} for this sandbox")
        await environment.upload_file(binary, BINARY)
        # Mozilla's roots, because a task's image may have no certificate store at all.
        await environment.upload_file(certifi.where(), CERTIFICATES)
        await self.exec_as_root(
            environment, command=f"chmod 755 {BINARY} && chmod 644 {CERTIFICATES}"
        )

    @override
    async def configure(self, environment: BaseEnvironment) -> None:
        """Upload the profile, which names no key, only the variable that holds it."""
        await environment.upload_file(self._settings.profile, PROFILE)
        await self.exec_as_root(environment, command=f"chmod 644 {PROFILE}")

    @override
    async def run(
        self,
        instruction: str,
        environment: BaseEnvironment,
        context: AgentContext,
    ) -> None:
        """Run the prompt to its end and raise the Harbor error for an ending that failed."""
        await self.bring_work(self.render_instruction(instruction), environment)
        run_help = await environment.exec(command=f"{BINARY} {self.subcommand} --help")
        if run_help.return_code != 0:
            # Without the help text the flags can't be chosen, and running without them would
            # leave the trial waiting for an answer nobody gives.
            raise NonZeroAgentExitCodeError(
                f"halter {self.subcommand} --help exited with status {run_help.return_code}: "
                f"{self._truncate_output(run_help.stdout)}"
            )
        self._boundary_flags = self.boundary_flags(run_help.stdout or "")
        saver = None
        if self._settings.save_first_done:
            keeper = KEEPERS[self._settings.save_first_done](environment, self.logs_dir)
            saver = FirstDoneSaver(environment, self.logs_dir, PID_FILE, keeper)
            await saver.prepare()
        run = environment.exec(command=self.command(), env=self.session_env())
        try:
            result = await (saver.beside(run) if saver else run)
        except asyncio.CancelledError:
            # Harbor cancels run() when the task's agent timeout passes. That stops only the exec
            # client on the host, so halter would go on working while the verifier grades.
            await environment.exec(command=stop_command(), user="root")
            if saver:
                await self._save_end(saver)
            raise
        if saver:
            await self._save_end(saver)
        lines = (result.stdout or "").strip().splitlines()
        last_line = lines[-1] if lines else ""
        error = error_for_last_line(last_line)
        if error is not None:
            # Docker sends the shell's standard error to standard output, so the lines before
            # the last say what went wrong when halter could not start.
            raise error(
                f"halter exited with status {result.return_code}: {last_line}\n"
                f"output: {self._truncate_output(result.stdout)}"
            )

    async def _save_end(self, saver: FirstDoneSaver) -> None:
        """Save the work as the run left it, also when the time limit passes meanwhile."""
        saving = asyncio.ensure_future(saver.save_end())
        try:
            self._first_done = await asyncio.shield(saving)
        except asyncio.CancelledError:
            self._first_done = await saving
            raise

    async def bring_work(self, instruction: str, environment: BaseEnvironment) -> None:
        """Put into the sandbox what Halter is to work on."""
        await self.upload_text(environment, instruction, INSTRUCTION)

    async def upload_text(self, environment: BaseEnvironment, text: str, target: str) -> None:
        """Write a file in the sandbox that Halter's user can read."""
        await self._upload_config_text(
            environment, content=text, remote_path=target, filename=Path(target).name
        )

    def boundary_flags(self, run_help: str) -> list[str]:
        """The flags of the benchmark setting that this build knows, by the command's help."""
        return boundary_flags(run_help)

    def profile_flags(self) -> list[str]:
        """How Halter's command is told the profile."""
        return ["--profile", PROFILE]

    def work_arguments(self) -> list[str]:
        """What Halter's command is given besides its flags: here, to read standard input."""
        return ["-"]

    def command(self) -> str:
        """The shell command that runs Halter and prints its last line on standard error.

        Halter runs in the background so its process id can be written down for
        `stop_command`. A background job ignores SIGINT, so the stop uses SIGTERM, which Halter
        also takes as a cancel.
        """
        flags = [
            self.subcommand,
            *self.profile_flags(),
            "--output",
            "json",
            "--session-dir",
            SESSIONS,
        ]
        if self._settings.max_seconds is not None:
            flags += ["--max-seconds", str(self._settings.max_seconds)]
        if self._settings.max_cost_usd is not None:
            flags += ["--max-cost-usd", str(self._settings.max_cost_usd)]
        flags += self._boundary_flags
        # The instruction comes on standard input, so its text never meets the shell.
        halter = shlex.join([BINARY, *flags, *self.work_arguments()])
        return (
            f"{halter} < {INSTRUCTION} > {EVENTS} 2> {STDERR} & echo $! > {PID_FILE}; "
            f"wait $!; status=$?; tail -n 1 {STDERR}; exit $status"
        )

    def session_env(self) -> dict[str, str]:
        """The variables Halter needs: where its certificates are, and the key if one is set."""
        env = {"SSL_CERT_FILE": CERTIFICATES}
        profile = tomllib.loads(Path(self._settings.profile).read_text())
        key_variable = profile.get("model", {}).get("api_key_env")
        if isinstance(key_variable, str):
            key = self._get_env(key_variable)
            if key is not None:
                env[key_variable] = key
        return env

    @override
    def populate_context_post_run(self, context: AgentContext) -> None:
        """Save the session's trace, and give Harbor its tokens, cost and saved first "done".

        The trace goes to `trajectory.json` in the agent's logs folder, where Harbor and
        Phoenix look for it. The tokens and cost come from the record's last `prompt_ended`
        line, and the context is left as it is when the record has no such line, as when
        Harbor stopped Halter before the prompt ended.

        How the saving at the first "done" went is told in either case. Harbor writes it to the
        trial's `result.json`, outside the logs, so the model's commands can't change it.
        """
        if self._first_done is not None:
            context.metadata = {SAVED: asdict(self._first_done)}
        records = sorted((self.logs_dir / "halter").glob("*/record.jsonl"))
        if not records:
            self.logger.warning("Halter left no record in %s", self.logs_dir)
            return
        self.save_trace(records[-1])
        # Session ids are UUIDv7, which sort by time, so the last folder is the newest session.
        ended = last_prompt_ended(records[-1])
        if ended is None:
            self.logger.warning("Halter's record %s has no prompt_ended line", records[-1])
            return
        totals = ended[self.counted_totals]
        usage = totals["usage"]
        context.n_input_tokens = (
            usage["input_tokens"] + usage["cache_read_tokens"] + usage["cache_write_tokens"]
        )
        context.n_cache_tokens = usage["cache_read_tokens"]
        context.n_output_tokens = usage["output_tokens"]
        context.cost_usd = totals["cost_usd"]
        context.metadata = {
            **(context.metadata or {}),
            "halter_session_id": records[-1].parent.name,
            "end_reason": ended["reason"],
        }

    def save_trace(self, record: Path) -> None:
        """Write the record's ATIF trace beside the logs, or warn when it can't be made.

        A missing trace costs only the viewer, so it never fails a trial that ran.
        """
        try:
            self.write_trace(
                trace_from_record(read_record(record), self.helper_traces(record.parent))
            )
        # The trial's tokens and cost must still reach Harbor.
        except NOT_TRACED as error:
            self.logger.warning("no trace for Halter's record %s: %s", record, error)

    def write_trace(self, trace: dict[str, Any]) -> None:
        """Write a trace where Harbor looks for it."""
        text = json.dumps(trace, indent=2) + "\n"
        write_new_file(self.logs_dir / TRACE_FILENAME, text.encode())

    def helper_traces(self, session: Path) -> dict[int, dict[str, Any]]:
        """The traces of the helpers in a session's folder, by the helpers' numbers.

        One that can't be made is left out with a warning, so the session keeps its own trace.
        The task's commands can write in the folder, so a record that links out of it goes too.
        """
        traces = {}
        for path in sorted((session / "helpers").glob("*/record.jsonl")):
            reason = unreadable_reason(path, session, MOST_RECORD_BYTES)
            if reason is not None:
                self.logger.warning("no trace for the helper's record %s: it %s", path, reason)
                continue
            try:
                traces[int(path.parent.name)] = trace_from_record(read_record(path))
            except (*NOT_TRACED, ValueError) as error:
                self.logger.warning("no trace for the helper's record %s: %s", path, error)
        return traces


class HalterBaseline(HalterAgent):
    """`HalterAgent` under the name of a comparison's baseline arm.

    Harbor keeps an agent's name with every trial and groups its summary by it, and the eval
    tool reads a trial's arm from it. Two arms with the same settings, as when a build runs
    against itself, also need two names for Harbor's resume to tell their trials apart.
    """

    @staticmethod
    @override
    def name() -> str:
        return "halter-baseline"


class HalterCandidate(HalterAgent):
    """`HalterAgent` under the name of a comparison's candidate arm, as for the baseline."""

    @staticmethod
    @override
    def name() -> str:
        return "halter-candidate"


def boundary_flags(run_help: str) -> list[str]:
    """The benchmark setting's flags, for those this build of Halter knows.

    Each task runs in its own container, which is the boundary, so Halter adds no sandbox. Nobody is
    there to answer the gate's questions, so the answer is no and the run goes on. The container is
    thrown away after the trial, so nothing would ever be rewound from a checkpoint. A build from
    before a flag existed is run as it was, so older builds in a comparison stay as measured.
    """
    flags: list[str] = []
    if "--sandbox" in run_help:
        flags += ["--sandbox", "outside"]
    if "--when-asked" in run_help:
        flags += ["--when-asked", "refuse"]
    if "--no-checkpoints" in run_help:
        flags.append("--no-checkpoints")
    return flags


def stop_command() -> str:
    """The shell command that asks a running halter to cancel, and kills it if it does not end.

    A cancelled halter writes its `prompt_ended` line, so the record keeps its totals.
    """
    return (
        f"pid=$(cat {PID_FILE}) || exit 0; kill -TERM $pid 2>/dev/null || exit 0; n=0; "
        f"while [ $n -lt {STOP_WAIT_STEPS} ] && kill -0 $pid 2>/dev/null; "
        "do sleep 0.2; n=$((n + 1)); done; kill -KILL $pid 2>/dev/null; exit 0"
    )


def error_for_last_line(line: str) -> type[NonZeroAgentExitCodeError] | None:
    """The Harbor error for Halter's last line on standard error, or None for a finished run.

    A line that is not a prompt's ending, such as a profile Halter could not read, and an ending
    this adapter does not know both give Harbor's class for an exit it cannot sort.
    """
    if not line.startswith(LAST_LINE_START):
        return NonZeroAgentExitCodeError
    reason, _, bracket = line.removeprefix(LAST_LINE_START).partition(" (")
    if reason == "model_error":
        return ERROR_FOR_MODEL_FAILURE.get(bracket.removesuffix(")"), NonZeroAgentExitCodeError)
    return ERROR_FOR_REASON.get(reason, NonZeroAgentExitCodeError)


def last_prompt_ended(record: Path) -> dict[str, Any] | None:
    """The last `prompt_ended` line of a record, skipping a last line that was cut short."""
    for text in reversed(record.read_text().splitlines()):
        try:
            line = json.loads(text)
        except json.JSONDecodeError:
            continue
        if isinstance(line, dict) and line.get("type") == "prompt_ended":
            return line
    return None
