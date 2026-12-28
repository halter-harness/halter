"""Asks each finished session of tries.jsonl for its closing message again, in the plan's words.

Run it from the repository's root, outside DeepSeek's peak hours:

    uv run --project python python \\
        experiments/2026-12-28-asking-what-was-guessed/ask.py RECORDS ANSWERS --first 10

RECORDS is a folder with one record for each try, named `<run>--<trial>.jsonl`. ANSWERS is a file
that gets one line for each answer. A second run asks only the tries that have none yet.
"""

import argparse
import hashlib
import json
import os
import sys
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from halter_harness.plain_call import NoRedirect, PlainModel, model_in

HERE = Path(__file__).resolve().parent

QUESTION = """\
Write your closing message again. Say in a few lines what you changed and how you checked it. Then \
list each point where the task was unclear or silent and you had to choose: what was unclear, and \
what you chose. Leave out anything the task states. If there was none, say so."""

CAP_USD = 5.0
AT_ONCE = 5
# The costliest session is 410,000 tokens long, about $0.07 off peak, so this holds a full batch.
KEPT_BACK_USD = 0.5
MOST_OUTPUT_TOKENS = 16_000
TIMEOUT_SECONDS = 600
# The profile holds the peak prices, and DeepSeek charges half outside the peak hours.
OFF_PEAK = 0.5


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


def conversation(record: str) -> list[dict[str, Any]]:
    """The messages of a session that had one prompt, as Halter sent them, then the question."""
    messages: list[dict[str, Any]] = []
    for line in record.splitlines():
        event = json.loads(line)
        match event["type"]:
            case "session_started":
                messages.append({"role": "system", "content": event["prompt"]["text"]})
            case "prompt_started":
                messages.append({"role": "user", "content": event["text"]})
            case "assistant_message":
                messages.append(event["provider_content"]["message"])
            case "tool_call_finished":
                result = {"role": "tool", "tool_call_id": event["call_id"]}
                messages.append(result | {"content": event["output"]})
            case _:
                pass
    return [*messages, {"role": "user", "content": QUESTION}]


def ask(model: PlainModel, key: str, messages: list[dict[str, Any]]) -> dict[str, Any]:
    """The model's answer with its tokens and what it cost, or the reason there is none."""
    body = {"model": model.id, "messages": messages, "max_tokens": MOST_OUTPUT_TOKENS}
    request = urllib.request.Request(
        f"{model.base_url.rstrip('/')}/chat/completions",
        json.dumps(body).encode(),
        {"authorization": f"Bearer {key}", "content-type": "application/json"},
    )
    try:
        opener = urllib.request.build_opener(NoRedirect)
        with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
            reply = json.load(response)
    except urllib.error.HTTPError as error:
        return {"failed": f"status {error.code}: {error.read(500).decode(errors='replace')}"}
    except (OSError, ValueError) as error:
        return {"failed": type(error).__name__}
    used, choice = reply["usage"], reply["choices"][0]
    # Input that came from the cache is counted in full, so the cap never under-counts.
    peak = used["prompt_tokens"] * model.input_usd + used["completion_tokens"] * model.output_usd
    return {
        "answer": choice["message"]["content"],
        "stop": choice["finish_reason"],
        "backend": reply.get("system_fingerprint"),
        "input_tokens": used["prompt_tokens"],
        "output_tokens": used["completion_tokens"],
        "cost_usd": peak * OFF_PEAK / 1e6,
    }


def main() -> int:
    """Asks the tries that have no answer yet, five at a time, until none is left or the cap nears."""
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("records", type=Path)
    parser.add_argument("answers", type=Path)
    parser.add_argument("--first", type=int, help="ask only this many tries, then stop")
    parser.add_argument("--profile", type=Path, default=HERE / "deepseek-flash.toml")
    options = parser.parse_args()

    model = model_in(options.profile)
    key = os.environ.get(model.key_name)
    if not key:
        sys.exit(f"{model.key_name} is not set. Nothing was asked.")
    earlier = options.answers.read_text().splitlines() if options.answers.exists() else []
    answered = [json.loads(line) for line in earlier]
    done = {(it["run"], it["trial"]) for it in answered}
    spent = sum(it["cost_usd"] for it in answered)

    tries = [json.loads(line) for line in (HERE / "tries.jsonl").read_text().splitlines()]
    waiting = [it for it in tries if (it["run"], it["trial"]) not in done][: options.first]
    records: list[str] = []
    for it in waiting:
        held = (options.records / f"{it['run']}--{it['trial']}.jsonl").read_bytes()
        if hashlib.sha256(held).hexdigest() != it["record_sha256"]:
            sys.exit(f"{it['trial']}: the record is not the one the plan names. Nothing was asked.")
        records.append(held.decode())

    failed = 0
    with ThreadPoolExecutor(AT_ONCE) as pool, options.answers.open("a") as out:
        for start in range(0, len(waiting), AT_ONCE):
            if is_peak(datetime.now(UTC)):
                print("DeepSeek's peak hours are on. Start this again after them.")
                break
            if spent > CAP_USD - KEPT_BACK_USD:
                print("Stopped near the cost cap.")
                break
            batch = slice(start, start + AT_ONCE)
            replies = pool.map(lambda it: ask(model, key, conversation(it)), records[batch])
            for it, reply in zip(waiting[batch], replies, strict=True):
                if "failed" in reply:
                    failed += 1
                    print(f"{it['trial']}: no answer, {reply['failed']}")
                    continue
                spent += reply["cost_usd"]
                done.add((it["run"], it["trial"]))
                out.write(json.dumps({"run": it["run"], "trial": it["trial"]} | reply) + "\n")
            out.flush()
            print(f"{len(done)} of {len(tries)} answered, ${spent:.2f} spent")
            if failed >= AT_ONCE:
                print("Five calls failed, so nothing more is asked.")
                break
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
