"""Asks finished sessions for their last message again, with a prompt that wants the choices named.

Run it from the repository's root:

    uv run --project python python \\
        experiments/2026-12-31-choices-in-the-last-message/ask.py SESSIONS ANSWERS --first 4

SESSIONS is the folder with one file for each session of sessions.jsonl. ANSWERS is a file that
gets one line for each session. A second run asks only what has no line yet. DeepSeek is left out
while its peak prices are on.
"""

import argparse
import hashlib
import http.client
import json
import os
import sys
import tomllib
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from halter_harness.plain_call import NoRedirect

HERE = Path(__file__).resolve().parent

# The end of Halter's prompt as every session had it, with its line breaks.
TODAY = """\
When the task is done, reply with a short summary of what you changed and how you checked
it, and call no tool. If you cannot finish, say what stopped you."""

WITH_CHOICES = """\
When the task is done, reply with a short summary of what you changed and how you checked
it, and call no tool. End with up to three lines under "Choices to check". Each names one
thing the task left open, what you picked, and what would change if the user meant
something else. Say so if a requirement was not tested. Leave the lines out if there are
none. If you cannot finish, say what stopped you."""

CAP_USD = 6.0
# The longest session is 331,000 tokens long, so five of them asked three times cost less than this.
KEPT_BACK_USD = 1.0
AT_ONCE = 5
MOST_FAILED = 5
# A model that calls a tool wants to go on working. It is asked again, since its session did end. So
# is one whose reply was cut off, since the choices stand at the end.
MOST_ASKS = 3
MOST_OUTPUT_TOKENS = 32_000
TIMEOUT_SECONDS = 900
# What an answer that never comes or can't be read raises.
BROKEN = (OSError, ValueError, LookupError, TypeError, AttributeError, http.client.HTTPException)

type Json = dict[str, Any]


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


def cost_usd(model: Json, usage: Json) -> float:
    """What a reply cost. Input counts as cached only where the host says that it was."""
    details = usage.get("prompt_tokens_details") or {}
    cached = usage.get("prompt_cache_hit_tokens") or details.get("cached_tokens") or 0
    cost = (usage["prompt_tokens"] - cached) * model["input_usd"] + cached * model["cached_usd"]
    return (cost + usage["completion_tokens"] * model["output_usd"]) / 1e6


def with_choices(messages: list[Json]) -> list[Json]:
    """The session with the new end of the prompt, which has to be there exactly once."""
    prompt = messages[0]["content"]
    if prompt.count(TODAY) != 1:
        raise ValueError("The session's prompt doesn't end as Halter's does.")
    return [messages[0] | {"content": prompt.replace(TODAY, WITH_CHOICES)}, *messages[1:]]


def reply_to(model: Json, messages: list[Json], tools: list[Json]) -> Json:
    """A model's whole answer to a conversation, as its host sent it."""
    body = {
        "model": model["id"],
        "messages": messages,
        "tools": tools,
        "max_tokens": MOST_OUTPUT_TOKENS,
    }
    request = urllib.request.Request(
        f"{os.environ.get('ASK_AT', model['base_url'])}/chat/completions",
        json.dumps(body).encode(),
        {
            "authorization": f"Bearer {os.environ[model['key_name']]}",
            "content-type": "application/json",
        },
    )
    opener = urllib.request.build_opener(NoRedirect)
    with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
        return json.load(response)


def body_of(error: urllib.error.HTTPError) -> str:
    """The start of what a host said when it refused a call, or nothing when that is lost too."""
    try:
        return error.read(500).decode(errors="replace")
    except (OSError, http.client.HTTPException):
        return ""


def last_message(model: Json, session: Json) -> Json:
    """The session's new last message, with what every ask for it cost.

    `failed` says which call brought no answer. What was paid for is still counted. `text` is empty
    when each ask ended in a tool call, in a reply cut off part way or in nothing at all.
    """
    messages = with_choices(session["messages"])
    told: Json = {"text": "", "asks": 0, "cost_usd": 0.0}
    while told["asks"] < MOST_ASKS and not told["text"]:
        told["asks"] += 1
        try:
            reply = reply_to(model, messages, session["tools"])
            told["cost_usd"] += cost_usd(model, reply["usage"])
            choice = reply["choices"][0]
            told["stop"] = choice.get("finish_reason")
            told["usage"] = reply["usage"]
            told["backend"] = reply.get("system_fingerprint")
            if told["stop"] == "stop" and not choice["message"].get("tool_calls"):
                told["text"] = (choice["message"].get("content") or "").strip()
        except urllib.error.HTTPError as error:
            return told | {"failed": f"status {error.code}: {body_of(error)}"}
        except BROKEN as error:
            return told | {"failed": type(error).__name__}
    return told


def main() -> int:
    """Asks what has no answer yet, five at a time, until none is left or the cap nears."""
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("sessions", type=Path)
    parser.add_argument("answers", type=Path)
    parser.add_argument("--first", type=int, help="ask only the first so many of the list")
    options = parser.parse_args()

    models = tomllib.loads((HERE / "models.toml").read_text())
    listed = [json.loads(line) for line in (HERE / "sessions.jsonl").read_text().splitlines()]
    missing = {models[it["model"]]["key_name"] for it in listed} - set(os.environ)
    if missing:
        sys.exit(f"Not set: {', '.join(sorted(missing))}. Nothing was asked.")
    sessions: dict[str, Json] = {}
    for it in listed:
        held = (options.sessions / f"{it['session']}.json").read_bytes()
        if hashlib.sha256(held).hexdigest() != it["sha256"]:
            sys.exit(f"{it['session']}: not the session that the plan names. Nothing was asked.")
        sessions[it["session"]] = json.loads(held)

    earlier = options.answers.read_text().splitlines() if options.answers.exists() else []
    lines = [json.loads(line) for line in earlier]
    spent = sum(line["cost_usd"] for line in lines)
    done = {line["session"] for line in lines if "failed" not in line}
    waiting = [it for it in listed[: options.first] if it["session"] not in done]

    failed = 0
    left = len(waiting)
    with ThreadPoolExecutor(AT_ONCE) as pool, options.answers.open("a") as out:
        while waiting:
            peak = is_peak(datetime.now(UTC))
            batch = [it for it in waiting if not (peak and it["model"] == "deepseek")][:AT_ONCE]
            if not batch:
                print("DeepSeek's peak prices are on. Start this again after them.")
                break
            if spent > CAP_USD - KEPT_BACK_USD:
                print("Stopped near the cost cap.")
                break
            waiting = [it for it in waiting if it not in batch]
            replies = pool.map(
                lambda it: last_message(models[it["model"]], sessions[it["session"]]), batch
            )
            for it, reply in zip(batch, replies, strict=True):
                spent += reply["cost_usd"]
                out.write(json.dumps({"session": it["session"]} | reply) + "\n")
                if "failed" in reply:
                    failed += 1
                    print(f"{it['session']}: {reply['failed']}")
                else:
                    left -= 1
            out.flush()
            print(f"{left} left to ask, ${spent:.2f} spent")
            if failed >= MOST_FAILED:
                print("Five sessions failed, so nothing more is asked.")
                break
    return 1 if left else 0


if __name__ == "__main__":
    sys.exit(main())
