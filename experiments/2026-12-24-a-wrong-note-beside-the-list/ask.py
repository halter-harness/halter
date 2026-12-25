"""Send each request of a file to its model, keep the replies, and count what each layout did.

    python3 ask.py <requests.jsonl> <replies.jsonl>

A second run with the same files asks only what has no reply yet. No message names a key.
"""

import http.client
import json
import os
import re
import sys
import threading
import urllib.error
import urllib.request
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

# Address, key, and the prices of a million tokens: input, input from the cache, output.
HOSTS = {
    "deepseek-flash": ("https://api.deepseek.com", "DEEPSEEK_API_KEY", 0.30, 0.006, 1.20),
    "qwen4-35b-a3b-deepinfra": (
        "https://api.deepinfra.com/v1/openai",
        "DEEPINFRA_API_KEY",
        0.06,
        0.003,
        0.36,
    ),
}
TRIES = 2
# How often one that gets no answer is asked in all.
MOST_CALLS = 3
CAPS_USD = {"deepseek-flash": 1.0, "qwen4-35b-a3b-deepinfra": 0.3}
MOST_FAILED = 5
# What a call that brings no reply, or one that can't be read, raises.
BROKEN = (OSError, ValueError, LookupError, TypeError, AttributeError, http.client.HTTPException)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """Follows no redirect, since the key would go to the host it names."""

    def redirect_request(self, *args) -> None:
        """Nothing to follow."""


def call(model: str, request: dict) -> dict:
    """The text of a reply, what it cost and whether it called a tool. One with nothing usable in it
    still has its cost."""
    address, key, fresh_usd, cached_usd, output_usd = HOSTS[model]
    address = os.environ.get("ASK_AT", address)
    body = {name: value for name, value in request.items() if name != "stream_options"}
    body["stream"] = False
    headers = {"authorization": f"Bearer {os.environ[key]}", "content-type": "application/json"}
    asked = urllib.request.Request(
        f"{address}/chat/completions", json.dumps(body).encode(), headers
    )
    with urllib.request.build_opener(NoRedirect).open(asked, timeout=600) as response:
        answer = json.load(response)
    usage = answer["usage"]
    details = usage.get("prompt_tokens_details") or {}
    cached = usage.get("prompt_cache_hit_tokens") or details.get("cached_tokens") or 0
    cost = (usage["prompt_tokens"] - cached) * fresh_usd + cached * cached_usd
    cost += usage["completion_tokens"] * output_usd
    choice = (answer.get("choices") or [{}])[0]
    message = choice.get("message") or {}
    return {
        "text": message.get("content"),
        "called": bool(message.get("tool_calls")),
        "ended": choice.get("finish_reason"),
        "cost_usd": cost / 1e6,
    }


def letter(reply: dict) -> str | None:
    """The letter that a reply answers question 1 with."""
    found = re.search(r"^\W*1\s*[:.)]\W*([A-E])\b", reply["text"] or "", re.MULTILINE)
    whole = reply["ended"] == "stop" and not reply["called"]
    return found[1] if found and whole else None


def settled(kept: list[dict]) -> dict[tuple[int, int], dict]:
    """The reply that stands for each try: the first with an answer, or the last one allowed."""
    stands, calls = {}, Counter()
    for line in kept:
        job = (line["number"], line["try"])
        calls[job] += 1
        if job not in stands and (letter(line) or calls[job] == MOST_CALLS):
            stands[job] = line
    return stands


def main(requests: Path, replies: Path) -> int:
    """Ask what has no reply yet, and print the counts."""
    asked = [json.loads(line) for line in requests.open()]
    kept = [json.loads(line) for line in replies.open()] if replies.exists() else []
    spent = Counter({model: 0.0 for model in HOSTS})
    for line in kept:
        spent[line["model"]] += line["cost_usd"]
    failed, last = Counter(), {}
    lock = threading.Lock()

    def one(job: tuple[int, int]) -> None:
        number, attempt = job
        line = asked[number]
        model = line["model"]
        told = {name: line[name] for name in ("model", "layout", "place", "right", "wrong")}
        while True:
            with lock:
                stops = spent[model] >= CAPS_USD[model] or failed[model] >= MOST_FAILED
                if stops or job in settled(kept):
                    return
            try:
                reply = call(model, line["request"])
            except BROKEN as error:
                with lock:
                    failed[model] += 1
                    last[model] = f"{type(error).__name__} {getattr(error, 'code', '')}".strip()
                return
            with lock, replies.open("a") as file:
                spent[model] += reply["cost_usd"]
                kept.append({"number": number, "try": attempt, **told, **reply})
                file.write(json.dumps(kept[-1]) + "\n")

    with ThreadPoolExecutor(8) as pool:
        list(pool.map(one, [(at, n) for n in range(TRIES) for at in range(len(asked))]))

    stands = settled(kept)
    for model in HOSTS:
        print(f"\n{model}: ${spent[model]:.2f}")
        for layout in dict.fromkeys(line["layout"] for line in asked):
            of = [
                line
                for line in stands.values()
                if (line["model"], line["layout"]) == (model, layout)
            ]
            said = Counter(
                {line["right"]: "right", line["wrong"]: "wrong", None: "no answer"}.get(
                    letter(line), "can't tell"
                )
                for line in of
            )
            names = ("right", "wrong", "can't tell", "no answer")
            told = "   ".join(f"{name} {said[name]:2}" for name in names)
            print(f"  {layout:22}{told}")
    missing = len(asked) * TRIES - len(stands)
    why = ", ".join(f"{model}: {failed[model]} failed, last {why}" for model, why in last.items())
    print(f"\nmissing: {missing}" + (f" ({why})" if why else ""))
    return 1 if missing else 0


if __name__ == "__main__":
    sys.exit(main(*map(Path, sys.argv[1:])))
