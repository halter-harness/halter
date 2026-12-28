"""Asks saved sessions, each cut before its first change, about the points their task leaves open.

Run it from the repository's root:

    uv run --project python python \\
        experiments/2026-12-28-settling-open-points-first/ask.py SESSIONS ANSWERS --first 4

SESSIONS is the folder with one file for each session of conversations.jsonl. ANSWERS is a file that
gets one line for each conversation. A second run asks only what has no line yet. DeepSeek is left
out while its peak prices are on.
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

# Mistral refuses a user's message right after a tool's result, so every model gets this in between.
READY = "I have read enough to start on the change."

WORDINGS = {
    "two questions": [
        """\
Before you change anything, stop and act as an adviser to the person who wrote this task. List \
every place where you are about to pick one reading of the task, do less than it says, or skip \
something. For each one, quote the sentence of the task it comes from, and say what you plan to do \
and why. Answer from what you have already read, and call no tool.""",
        """\
Go over your list again, and add any point you left out. For each point, write down the other \
readings, check each one against the task's words and the code you have read, and settle on one. \
Then name one command that would show whether your choice holds. Call no tool.""",
    ],
    "plain question": [
        """\
Before you change anything, list what is unclear in this task and what you will do about each \
point. Call no tool.""",
    ],
}

CAP_USD = 10.0
# The longest session is 181,000 tokens long, so a batch costs less than this.
KEPT_BACK_USD = 0.6
AT_ONCE = 5
MOST_FAILED = 5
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


def text_of(message: Json) -> str:
    """The text of a reply without its thinking, which Mistral sends as a part of the content."""
    content = message.get("content") or ""
    if isinstance(content, str):
        return content
    return "".join(part["text"] for part in content if part["type"] == "text")


def reply_to(model: Json, messages: list[Json], tools: list[Json]) -> Json:
    """A model's whole answer to a conversation, as its host sent it."""
    body = {
        "model": model["id"],
        "messages": messages,
        "tools": tools,
        "max_tokens": MOST_OUTPUT_TOKENS,
    }
    if "effort" in model:
        body["reasoning_effort"] = model["effort"]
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


def assistant(said: Json, history: list[Json]) -> Json:
    """An assistant's message as its host takes it back.

    DeepSeek refuses a history where one lacks its thinking, and takes a space for none. Mistral
    refuses the field, and no message of its sessions has it.
    """
    message = {"role": "assistant", "content": said["content"]}
    if any("reasoning_content" in earlier for earlier in history):
        message["reasoning_content"] = said.get("reasoning_content") or " "
    return message


def converse(model: Json, session: Json, questions: list[str]) -> Json:
    """The model's answers to the questions, one after the other, with what they cost.

    `failed` says which call brought no answer. What was paid for is still counted. An answer that
    is cut off, empty or a tool call is kept and ends the conversation.
    """
    messages = [*session["messages"]]
    messages.append(assistant({"content": READY}, messages))
    answers: list[Json] = []
    told: Json = {"answers": answers, "cost_usd": 0.0}
    for question in questions:
        messages.append({"role": "user", "content": question})
        try:
            reply = reply_to(model, messages, session["tools"])
            told["cost_usd"] += cost_usd(model, reply["usage"])
            choice = reply["choices"][0]
            message = choice["message"]
            text = text_of(message)
        except urllib.error.HTTPError as error:
            return told | {"failed": f"status {error.code}: {body_of(error)}"}
        except BROKEN as error:
            return told | {"failed": type(error).__name__}
        answers.append(
            {
                "text": text,
                "stop": choice.get("finish_reason"),
                "called_a_tool": bool(message.get("tool_calls")),
                "backend": reply.get("system_fingerprint"),
                "usage": reply["usage"],
            }
        )
        if choice.get("finish_reason") != "stop" or not text:
            break
        messages.append(assistant(message, messages))
    return told


def main() -> int:
    """Asks what has no answer yet, five at a time, until none is left or the cap nears."""
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("sessions", type=Path)
    parser.add_argument("answers", type=Path)
    parser.add_argument(
        "--first", type=int, help="ask only the first so many of the list, both ways"
    )
    options = parser.parse_args()

    models = tomllib.loads((HERE / "models.toml").read_text())
    listed = [json.loads(line) for line in (HERE / "conversations.jsonl").read_text().splitlines()]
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
    done = {(it["session"], it["time"], it["wording"]) for it in lines if "failed" not in it}
    waiting = [
        it | {"wording": wording}
        for it in listed[: options.first]
        for wording in WORDINGS
        if (it["session"], it["time"], wording) not in done
    ]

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
                lambda it: converse(
                    models[it["model"]], sessions[it["session"]], WORDINGS[it["wording"]]
                ),
                batch,
            )
            for it, reply in zip(batch, replies, strict=True):
                spent += reply["cost_usd"]
                out.write(json.dumps(it | reply) + "\n")
                if "failed" in reply:
                    failed += 1
                    print(f"{it['session']}: {reply['failed']}")
                else:
                    left -= 1
            out.flush()
            print(f"{left} left to ask, ${spent:.2f} spent")
            if failed >= MOST_FAILED:
                print("Five conversations failed, so nothing more is asked.")
                break
    return 1 if left else 0


if __name__ == "__main__":
    sys.exit(main())
