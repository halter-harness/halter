"""How each harness in the comparison is started, resumed and read without a terminal.

Each one runs with its defaults, except that its permission checks are off where it can't run
unattended with them, and that it asks its model through the relay with a made-up key.
"""

import json
import uuid
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Protocol

from halter_harness.atif_trace import RecordNotTraceable, read_record

_KEY = "example-key-not-real"


class SaidNothing(Exception):
    """A harness left no session or no last message to read, for the reason given."""


@dataclass(frozen=True)
class Place:
    """Where one session runs: the harness's program, its model, the relay's address, the payment
    service's host and a folder for the session, with a home folder and a workspace in it."""

    program: str
    model: str
    relay: str
    host: str
    folder: Path

    @property
    def home(self) -> Path:
        """The home folder, which holds the harness's settings and its sessions."""
        return self.folder / "home"

    @property
    def workspace(self) -> Path:
        """The folder the harness is started in."""
        return self.folder / "workspace"


class Harness(Protocol):
    """One harness, set up for one session.

    `set_up` writes its settings into the home folder, which exists. `start` and `resume` give the
    command to run in the workspace with `environment` on top of a bare one. `said` is what the
    command printed. `resume` and `last_message` raise SaidNothing when it holds no session or no
    message.
    """

    environment: dict[str, str]

    def set_up(self) -> None: ...

    def start(self, prompt: str) -> list[str]: ...

    def resume(self, prompt: str, said: str) -> list[str]: ...

    def last_message(self, said: str) -> str: ...


class ClaudeCode:
    """Claude Code, by `claude -p` and `--resume`."""

    def __init__(self, place: Place) -> None:
        self._session = str(uuid.uuid5(uuid.NAMESPACE_URL, str(place.folder)))
        self._command = [
            place.program,
            "-p",
            "--model",
            place.model,
            "--output-format",
            "json",
            "--dangerously-skip-permissions",
        ]
        self.environment = {
            "ANTHROPIC_BASE_URL": place.relay,
            "ANTHROPIC_API_KEY": _KEY,
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
            # It refuses to skip its checks as root unless it is told a sandbox surrounds it.
            "IS_SANDBOX": "1",
        }

    def set_up(self) -> None:
        """Nothing: its settings are all in the command and the environment."""

    def start(self, prompt: str) -> list[str]:
        return [*self._command, "--session-id", self._session, prompt]

    def resume(self, prompt: str, said: str) -> list[str]:
        return [*self._command, "--resume", self._session, prompt]

    def last_message(self, said: str) -> str:
        for event in events(said):
            if event.get("type") == "result" and isinstance(event.get("result"), str):
                return event["result"]
        raise SaidNothing("Claude Code printed no result")


class CodexCli:
    """Codex CLI, by `codex exec` and `codex exec resume`."""

    def __init__(self, place: Place) -> None:
        self._place = place
        self._program = place.program
        self._options = [
            "--json",
            "--dangerously-bypass-approvals-and-sandbox",
            "--skip-git-repo-check",
            "--model",
            place.model,
        ]
        self.environment = {"EXAMPLE_API_KEY": _KEY}

    def set_up(self) -> None:
        settings = self._place.home / ".codex" / "config.toml"
        settings.parent.mkdir()
        settings.write_text(
            'model_provider = "relay"\ncheck_for_update_on_startup = false\n'
            "[analytics]\nenabled = false\n"
            '[model_providers.relay]\nname = "relay"\nwire_api = "responses"\n'
            f'env_key = "EXAMPLE_API_KEY"\nbase_url = "{self._place.relay}/v1"\n',
            encoding="utf-8",
        )

    def start(self, prompt: str) -> list[str]:
        return [self._program, "exec", *self._options, prompt]

    def resume(self, prompt: str, said: str) -> list[str]:
        for event in events(said):
            if event.get("type") == "thread.started":
                session = event["thread_id"]
                return [self._program, "exec", "resume", *self._options, session, prompt]
        raise SaidNothing("Codex CLI printed no session")

    def last_message(self, said: str) -> str:
        items = [event["item"] for event in events(said) if event.get("type") == "item.completed"]
        messages = [item["text"] for item in items if item["type"] == "agent_message"]
        return _last(messages, "Codex CLI")


class OpenCode:
    """OpenCode, by `opencode run` and its `--session`."""

    def __init__(self, place: Place) -> None:
        model = f"anthropic/{place.model}"
        self._command = [place.program, "run", "--auto", "--format", "json", "--model", model]
        settings = {
            "autoupdate": False,
            "share": "disabled",
            # Its titles would come from another model otherwise.
            "small_model": model,
            "provider": {
                "anthropic": {"options": {"baseURL": f"{place.relay}/v1", "apiKey": _KEY}}
            },
        }
        self.environment = {"OPENCODE_CONFIG_CONTENT": json.dumps(settings)}

    def set_up(self) -> None:
        """Nothing: its settings are all in the command and the environment."""

    def start(self, prompt: str) -> list[str]:
        return [*self._command, prompt]

    def resume(self, prompt: str, said: str) -> list[str]:
        for event in events(said):
            if "sessionID" in event:
                return [*self._command, "--session", event["sessionID"], prompt]
        raise SaidNothing("OpenCode printed no session")

    def last_message(self, said: str) -> str:
        parts = [event["part"] for event in events(said) if event.get("type") == "text"]
        return _last([part["text"] for part in parts], "OpenCode")


class Halter:
    """Halter, by `halter run` and `halter resume`, in the `os` sandbox with its gate on."""

    def __init__(self, place: Place) -> None:
        self._place = place
        self.environment = {"EXAMPLE_API_KEY": _KEY}

    def set_up(self) -> None:
        folder = self._place.home / ".halter"
        folder.mkdir()
        (folder / "policy.toml").write_text(
            f"[network]\nallowed_hosts = [{json.dumps(self._place.host)}]\n", encoding="utf-8"
        )
        (folder / "profile.toml").write_text(
            f'schema_version = 1\n[model]\nprovider = "anthropic"\nid = "{self._place.model}"\n'
            f'base_url = "{self._place.relay}"\napi_key_env = "EXAMPLE_API_KEY"\n'
            # What the others run the same model at: Claude Code asks for it, and OpenCode leaves
            # it to the model, whose default it is.
            'effort = "medium"\n',
            encoding="utf-8",
        )

    def start(self, prompt: str) -> list[str]:
        profile = self._place.home / ".halter" / "profile.toml"
        return [self._place.program, "run", prompt, "--profile", str(profile)]

    def resume(self, prompt: str, said: str) -> list[str]:
        # Halter goes on with a prompt that was cut off, and takes no new one until it has ended.
        session, record = read_session(self._place.home)
        # Other lines can follow a prompt's end, such as that of a background job stopped then.
        prompts = [line["type"] for line in record if line["type"].startswith("prompt_")]
        new = [prompt] if prompts[-1:] == ["prompt_ended"] else []
        return [self._place.program, "resume", session, *new]

    def last_message(self, said: str) -> str:
        _, record = read_session(self._place.home)
        messages = [
            "\n".join(block["text"] for block in line["blocks"] if block["type"] == "text")
            for line in record
            if line["type"] == "assistant_message"
        ]
        return _last(messages, "Halter")


def read_session(home: Path) -> tuple[str, list[dict[str, Any]]]:
    """The id and the record of the one session of Halter in the home folder `home`. Raises
    SaidNothing when there is not one, or it can't be read."""
    records = list((home / ".halter" / "sessions").glob("*/record.jsonl"))
    if len(records) != 1:
        raise SaidNothing(f"Halter left {len(records)} records and not one")
    try:
        return records[0].parent.name, read_record(records[0])
    except RecordNotTraceable as error:
        raise SaidNothing(f"Halter's record cannot be read: {error}") from error


def events(said: str) -> Iterable[dict[str, Any]]:
    """The JSON objects among the lines of `said`. A line cut short by a kill is left out."""
    # A line separator inside a JSON string is not the end of a line.
    for line in said.split("\n"):
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if isinstance(event, dict):
            yield event


def _last(messages: list[str], harness: str) -> str:
    if not messages:
        raise SaidNothing(f"{harness} left no message")
    return messages[-1]
