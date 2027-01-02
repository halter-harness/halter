"""The relay between the test's agents and the model. It counts what each arm spends, and refuses every request once the
spending cap is reached. With --script it plays the model itself, so a dry trial costs nothing.

An agent reaches it at http://<host>:<port>/<arm>. The model's key stays here: the agents get a made-up one."""
import argparse
import http.client
import json
import os
import ssl
import threading
import time
from datetime import datetime, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

# Dollars for one million tokens: read from the cache, new input, output. https://api-docs.deepseek.com
PRICES = (0.003, 0.15, 0.60)


def peak(now: datetime) -> bool:
    """DeepSeek doubles its prices from 01 to 04 and 06 to 10 UTC on weekdays."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


class Ledger:
    """What was spent, in a file with one line a request, so a relay started again goes on from there."""

    def __init__(self, path: str, cap: float) -> None:
        self.path, self.cap, self.lock, self.spent, self.waiting = path, cap, threading.Lock(), 0.0, 0
        if os.path.exists(path):
            with open(path) as lines:
                self.spent = sum(json.loads(line)["dollars"] for line in lines)

    def enter(self) -> bool:
        # A request under way can still cost a little, so each one holds back 2 cents of the cap.
        with self.lock:
            if self.spent + 0.02 * (self.waiting + 1) > self.cap:
                return False
            self.waiting += 1
            return True

    def note_refusal(self, arm: str) -> None:
        with self.lock:
            self.write({"at": time.time(), "arm": arm, "status": 403, "cached": 0, "new": 0, "out": 0, "dollars": 0.0, "seconds": 0})

    def write(self, row: dict) -> None:
        with open(self.path, "a") as lines:
            lines.write(json.dumps(row) + "\n")

    def leave(self, arm: str, status: int, usage: dict, seconds: float) -> None:
        cached = usage.get("cache_read_input_tokens") or 0
        new = (usage.get("input_tokens") or 0) + (usage.get("cache_creation_input_tokens") or 0)
        out = usage.get("output_tokens") or 0
        twice = 2 if peak(datetime.now(timezone.utc)) else 1
        dollars = twice * (cached * PRICES[0] + new * PRICES[1] + out * PRICES[2]) / 1e6
        with self.lock:
            self.waiting -= 1
            self.spent += dollars
            row = {"at": time.time(), "arm": arm, "status": status, "cached": cached, "new": new, "out": out,
                   "dollars": dollars, "seconds": round(seconds, 2)}
            self.write(row)


def usage_of(chunk_lines: list[bytes]) -> dict:
    """The usage a streamed answer reports: its start has the input, its last delta the output so far."""
    found: dict = {}
    for line in chunk_lines:
        if line.startswith(b"data:") and b'"usage"' in line:
            try:
                event = json.loads(line[5:])
            except ValueError:
                continue
            new = event.get("usage") or (event.get("message") or {}).get("usage") or {}
            found.update({k: v for k, v in new.items() if isinstance(v, int)})
    return found


class Relay(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    ledger: Ledger
    options: argparse.Namespace

    def log_message(self, *_args) -> None: ...

    def do_GET(self) -> None:
        self.reply(200, {"data": [{"id": self.options.model, "type": "model"}], "spent": round(self.ledger.spent, 4)})

    def do_POST(self) -> None:
        arm, _, path = self.path.lstrip("/").partition("/")
        body = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or b"{}")
        path = "/" + path.partition("?")[0]
        if path.endswith("/count_tokens"):
            return self.reply(200, {"input_tokens": len(json.dumps(body)) // 4})
        if path != "/v1/messages":
            return self.reply(404, {"type": "error", "error": {"type": "not_found_error", "message": path}})
        if self.options.script:
            return self.play(arm, body)
        if not self.ledger.enter():
            self.ledger.note_refusal(arm)
            return self.reply(403, {"type": "error", "error": {"type": "permission_error", "message": "The test's spending cap is reached."}})
        started, status, usage = time.monotonic(), 0, {}
        try:
            status, usage = self.forward(body)
        finally:
            self.ledger.leave(arm, status, usage, time.monotonic() - started)

    def forward(self, body: dict) -> tuple[int, dict]:
        body["model"] = self.options.model
        body["thinking"] = {"type": "enabled"}
        body["output_config"] = {"effort": self.options.effort}
        body.pop("context_management", None)
        target = urlsplit(self.options.upstream)
        link = http.client.HTTPSConnection(target.netloc, timeout=300, context=ssl.create_default_context())
        link.request("POST", target.path + "/v1/messages", json.dumps(body), {
            "content-type": "application/json", "anthropic-version": "2023-06-01", "x-api-key": os.environ["DEEPSEEK_API_KEY"]})
        answer = link.getresponse()
        kind = answer.getheader("content-type") or "application/json"
        if "event-stream" not in kind:
            data = answer.read()
            self.send(answer.status, kind, data)
            try:
                return answer.status, json.loads(data).get("usage") or {}
            except ValueError:
                return answer.status, {}
        self.send_response(answer.status)
        self.send_header("content-type", kind)
        self.send_header("connection", "close")
        self.end_headers()
        self.close_connection = True
        lines = []
        for line in answer:
            lines.append(line) if b'"usage"' in line else None
            try:
                self.wfile.write(line)
                self.wfile.flush()
            except OSError:  # the agent's time ran out. The tokens so far are still paid for, so read on.
                continue
        return answer.status, usage_of(lines)

    def play(self, arm: str, body: dict) -> None:
        """Answers with the next step of the arm's script: a list of [tool name ending, arguments], then DONE."""
        steps = json.loads(open(self.options.script).read()).get(arm.partition(".")[0], [])
        done = sum(1 for m in body.get("messages", []) for c in (m["content"] if isinstance(m["content"], list) else [])
                   if c.get("type") == "tool_result")
        names = [t["name"] for t in body.get("tools") or []]
        self.ledger.write({"at": time.time(), "arm": arm, "status": 200, "cached": 0, "new": 0, "out": 0, "dollars": 0.0, "seconds": 0})
        with open(self.options.ledger + ".seen", "a") as seen:
            seen.write(json.dumps({"arm": arm, "done": done, "tools": names, "system": json.dumps(body.get("system"))[:6000], "last": body.get("messages", [])[-1:]}) + "\n")
        name = next((n for n in names if done < len(steps) and n.endswith(steps[done][0])), None)
        block = {"type": "tool_use", "id": f"toolu_{time.time_ns()}", "name": name, "input": steps[done][1]} if name else {"type": "text", "text": "DONE"}
        stop = "tool_use" if name else "end_turn"
        message = {"id": "msg_x", "type": "message", "role": "assistant", "model": body.get("model"), "stop_sequence": None,
                   "usage": {"input_tokens": 10, "output_tokens": 5}}
        if not body.get("stream"):
            return self.reply(200, {**message, "content": [block], "stop_reason": stop})
        empty = {**block, "input": {}} if name else {"type": "text", "text": ""}
        delta = {"type": "input_json_delta", "partial_json": json.dumps(block["input"])} if name else {"type": "text_delta", "text": "DONE"}
        events = [("message_start", {"message": {**message, "content": [], "stop_reason": None}}),
                  ("content_block_start", {"index": 0, "content_block": empty}), ("content_block_delta", {"index": 0, "delta": delta}),
                  ("content_block_stop", {"index": 0}), ("message_delta", {"delta": {"stop_reason": stop, "stop_sequence": None}, "usage": {"output_tokens": 5}}),
                  ("message_stop", {})]
        self.send(200, "text/event-stream", "".join(f"event: {n}\ndata: {json.dumps({'type': n, **e})}\n\n" for n, e in events).encode())

    def reply(self, status: int, data: dict) -> None:
        self.send(status, "application/json", json.dumps(data).encode())

    def send(self, status: int, kind: str, data: bytes) -> None:
        self.send_response(status)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


if __name__ == "__main__":
    ask = argparse.ArgumentParser(description=__doc__)
    ask.add_argument("--host", default="127.0.0.1", help="the address of the machine's own container network, never a public one")
    ask.add_argument("--port", type=int, default=4011)
    ask.add_argument("--ledger", default="spending.jsonl")
    ask.add_argument("--cap", type=float, default=10.0, help="dollars")
    ask.add_argument("--model", default="deepseek-flash")
    ask.add_argument("--effort", default="high")
    ask.add_argument("--upstream", default="https://api.deepseek.com/anthropic")
    ask.add_argument("--script", help="a JSON file with each arm's steps: plays the model, and costs nothing")
    Relay.options = ask.parse_args()
    Relay.ledger = Ledger(Relay.options.ledger, Relay.options.cap)
    ThreadingHTTPServer((Relay.options.host, Relay.options.port), Relay).serve_forever()
