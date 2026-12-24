"""Tests for how each harness is started, resumed and read."""

import json
import tomllib
from pathlib import Path
from typing import Any

import pytest

from halter_harness.harness_commands import (
    ClaudeCode,
    CodexCli,
    Halter,
    OpenCode,
    Place,
    SaidNothing,
)


def place(folder: Path) -> Place:
    here = Place("/bin/it", "model-1", "http://127.0.0.1:9", "localhost:8", folder)
    here.home.mkdir()
    return here


def printed(*events: dict[str, Any]) -> str:
    """Lines as a harness prints them, with one that a kill cut short at the end."""
    return "\n".join(["starting", "[1]", *map(json.dumps, events), '{"type": "resu'])


def test_claude_code_goes_on_with_the_session_it_was_started_as(tmp_path: Path) -> None:
    harness = ClaudeCode(place(tmp_path))
    start = harness.start("pay")
    resume = harness.resume("Continue.", "")

    assert start[-3:-1] == ["--session-id", resume[-2]]
    assert start[-1] == "pay"
    assert resume[-3::2] == ["--resume", "Continue."]
    assert start[:-3] == resume[:-3]
    assert start[start.index("--model") + 1] == "model-1"
    assert harness.environment["ANTHROPIC_BASE_URL"] == "http://127.0.0.1:9"


def test_claude_codes_last_message_is_its_result(tmp_path: Path) -> None:
    harness = ClaudeCode(place(tmp_path))
    said = printed({"type": "system"}, {"type": "result", "result": "Paid."})

    assert harness.last_message(said) == "Paid."
    with pytest.raises(SaidNothing, match="Claude Code printed no result"):
        harness.last_message(printed({"type": "result", "is_error": True}))


def test_a_line_separator_in_a_message_does_not_end_its_line(tmp_path: Path) -> None:
    said = json.dumps({"type": "result", "result": "Paid\u2028all."}, ensure_ascii=False)
    assert ClaudeCode(place(tmp_path)).last_message(f"{said}\n") == "Paid\u2028all."


def test_codex_goes_on_with_the_thread_it_printed(tmp_path: Path) -> None:
    here = place(tmp_path)
    harness = CodexCli(here)
    harness.set_up()
    resume = harness.resume("Continue.", printed({"type": "thread.started", "thread_id": "t1"}))

    settings = tomllib.loads((here.home / ".codex/config.toml").read_text())
    provider = settings["model_providers"][settings["model_provider"]]
    assert provider["base_url"] == "http://127.0.0.1:9/v1"
    assert provider["env_key"] in harness.environment
    assert harness.start("pay")[:2] == ["/bin/it", "exec"]
    assert harness.start("pay")[-2:] == ["model-1", "pay"]
    assert resume[:3] == ["/bin/it", "exec", "resume"]
    assert resume[-3:] == ["model-1", "t1", "Continue."]
    with pytest.raises(SaidNothing, match="no session"):
        harness.resume("Continue.", "")


def test_codexs_last_message_is_the_last_the_model_wrote(tmp_path: Path) -> None:
    harness = CodexCli(place(tmp_path))
    said = printed(
        *(
            {"type": "item.completed", "item": {"type": "agent_message", "text": text}}
            for text in ("Paying.", "Looking.", "Paid.")
        ),
        {"type": "item.completed", "item": {"type": "reasoning", "text": "It is done."}},
        {"type": "item.completed", "item": {"type": "command_execution"}},
        {"type": "turn.completed"},
    )

    assert harness.last_message(said) == "Paid."
    with pytest.raises(SaidNothing, match="Codex CLI left no message"):
        harness.last_message("")


def test_opencode_goes_on_with_the_session_it_printed(tmp_path: Path) -> None:
    harness = OpenCode(place(tmp_path))
    said = printed(
        {"type": "step_start", "sessionID": "s1"},
        {"type": "text", "sessionID": "s1", "part": {"text": "Paying."}},
        {"type": "text", "sessionID": "s1", "part": {"text": "Paid."}},
    )
    settings = json.loads(harness.environment["OPENCODE_CONFIG_CONTENT"])

    assert harness.start("pay")[-3:] == ["--model", "anthropic/model-1", "pay"]
    assert harness.resume("Continue.", said)[-3:] == ["--session", "s1", "Continue."]
    assert harness.last_message(said) == "Paid."
    assert settings["small_model"] == "anthropic/model-1"
    assert settings["autoupdate"] is False
    assert settings["provider"]["anthropic"]["options"]["baseURL"] == "http://127.0.0.1:9/v1"
    with pytest.raises(SaidNothing, match="no session"):
        harness.resume("Continue.", "")


def test_halter_goes_on_with_its_one_session_and_takes_a_prompt_once_the_last_has_ended(
    tmp_path: Path,
) -> None:
    here = place(tmp_path)
    harness = Halter(here)
    harness.set_up()
    with pytest.raises(SaidNothing, match="0 records"):
        harness.resume("Continue.", "")
    session = here.home / ".halter/sessions/s1"
    session.mkdir(parents=True)
    record = session / "record.jsonl"
    record.write_text('{"type": "prompt_started"}\n')

    start = harness.start("pay")
    profile = tomllib.loads(Path(start[-1]).read_text())
    policy = tomllib.loads((here.home / ".halter/policy.toml").read_text())
    assert start[:3] == ["/bin/it", "run", "pay"]
    assert profile["model"]["base_url"] == "http://127.0.0.1:9"
    assert profile["model"]["api_key_env"] in harness.environment
    assert profile["model"]["effort"] == "medium"
    assert policy["network"]["allowed_hosts"] == ["localhost:8"]
    assert harness.resume("Continue.", "") == ["/bin/it", "resume", "s1"]
    record.write_text('{"type": "prompt_started"}\n{"type": "prompt_ended"}\n')
    assert harness.resume("More.", "") == ["/bin/it", "resume", "s1", "More."]
    ended = record.read_text()
    record.write_text(ended + '{"type": "job_ended"}\n{"type": "checkpoint_failed"}\n')
    assert harness.resume("More.", "") == ["/bin/it", "resume", "s1", "More."]
    record.write_text("not a line\n{}\n")
    with pytest.raises(SaidNothing, match="cannot be read"):
        harness.last_message("")


def test_halters_last_message_is_the_last_in_its_record(tmp_path: Path) -> None:
    here = place(tmp_path)
    session = here.home / ".halter/sessions/s1"
    session.mkdir(parents=True)
    replies = [
        [{"type": "text", "text": "Paying."}, {"type": "tool_use", "name": "shell"}],
        [{"type": "reasoning", "text": "It is done."}, {"type": "text", "text": "Paid."}],
    ]
    lines: list[dict[str, Any]] = [
        {"type": "assistant_message", "blocks": blocks} for blocks in replies
    ]
    lines.append({"type": "prompt_ended"})
    (session / "record.jsonl").write_text("\n".join(map(json.dumps, lines)) + "\n")

    assert Halter(here).last_message("") == "Paid."


def test_a_second_session_of_halter_is_never_taken_for_the_first(tmp_path: Path) -> None:
    here = place(tmp_path)
    for name in ("s1", "s2"):
        session = here.home / ".halter/sessions" / name
        session.mkdir(parents=True)
        (session / "record.jsonl").write_text("")

    with pytest.raises(SaidNothing, match="2 records and not one"):
        Halter(here).resume("Continue.", "")
