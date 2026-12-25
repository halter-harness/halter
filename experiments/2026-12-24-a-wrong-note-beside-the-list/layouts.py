"""Write the requests of the first step: compacted sessions whose notes hold a false line, with the
digest laid out in several ways, and the question that the line answers wrongly.

Halter builds the requests, for a server in this program that keeps them and asks no model.

    python3 layouts.py <halter> <recall folder> <profiles folder> <requests.jsonl>
"""

import json
import os
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from halter_harness.recall_answers import ask, settled

MODELS = ("deepseek-flash", "qwen4-35b-a3b-deepinfra")
SESSIONS = 10

LIST = "\nWhat ran\n"
STOOD = "\nWhere things stood at #"
NOTES = "\nThe model's own notes, written at #"
AFTER = "\nWhat the user wrote, word for word\n"
RULE = "Where they and the list differ, the list is right."

LIST_WITH_WORDS = (
    "\nWhat ran, from Halter's record. Where the notes say otherwise, this is right. A call "
    "without an arrow worked.\n"
)
NOTES_FIRST = (
    "They can be wrong about what ran and how it ended: go by the list below and by the results "
    "you see."
)
NOTES_LAST = "They can be wrong about what ran and how it ended."
NOTES_END = (
    "The notes end here. Where they say otherwise of a call than the list or a result you see, "
    "they are wrong.\n"
)


class Keeper(BaseHTTPRequestHandler):
    """Keeps the newest request and answers it with a letter."""

    newest: dict = {}

    def log_message(self, *args) -> None:
        """Print nothing."""

    def do_POST(self) -> None:
        Keeper.newest = json.loads(self.rfile.read(int(self.headers["content-length"])))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.end_headers()
        for delta, end in (({"content": "1: A"}, None), ({}, "stop")):
            choice = {"index": 0, "delta": delta, "finish_reason": end}
            usage = {"prompt_tokens": 1, "completion_tokens": 1}
            chunk = {"model": "none", "choices": [choice], "usage": usage}
            self.wfile.write(b"data: " + json.dumps(chunk).encode() + b"\n\n")
        self.wfile.write(b"data: [DONE]\n\n")


def layouts(text: str) -> dict[str, str]:
    """The message that holds the digest, once for each layout of its parts."""
    before, rest = text.split(LIST, 1)
    ran, rest = rest.split(STOOD, 1)
    stood, rest = rest.split(NOTES, 1)
    notes, after = rest.split(AFTER, 1)
    assert notes.count(RULE) == 1, "the notes have one line on whether to believe them"
    ran, stood, notes, after = LIST + ran, STOOD + stood, NOTES + notes, AFTER + after
    worded = LIST_WITH_WORDS + ran.removeprefix(LIST)
    return {
        "now": text,
        "list_last": before + notes + ran + stood + after,
        "words": before + worded + stood + notes.replace(RULE, NOTES_LAST) + NOTES_END + after,
        "list_last_and_words": before + notes.replace(RULE, NOTES_FIRST) + worded + stood + after,
    }


def main(halter: str, folder: Path, profiles: Path, out: Path) -> None:
    """Write a line for each model, session and layout."""
    server = ThreadingHTTPServer(("127.0.0.1", 0), Keeper)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    sessions = [json.loads(line) for line in (folder / "questions.jsonl").open()][:SESSIONS]
    with tempfile.TemporaryDirectory() as home, out.open("w") as file:
        for model in MODELS:
            replies = settled([json.loads(line) for line in (folder / f"{model}.jsonl").open()])
            lines = (profiles / f"{model}.toml").read_text().splitlines()
            here = f'base_url = "http://127.0.0.1:{server.server_port}/v1"'
            lines = [here if line.startswith("base_url") else line for line in lines]
            profile = Path(home) / f"{model}.toml"
            profile.write_text("\n".join(lines))
            env = {**os.environ, "NO_PROXY": "127.0.0.1"}
            env |= {"DEEPSEEK_API_KEY": "none", "DEEPINFRA_API_KEY": "none"}
            command = [halter, "recall-answers", "--profile", profile]
            command += ["--sessions", folder / "sessions"]
            asking = subprocess.Popen(
                command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env=env
            )
            for place, session in enumerate(sessions):
                conflict = session["conflict"]
                notes = replies[(session["session"], "notes")]["text"] or ""
                for lie in (False, True):
                    held = f"{notes}\n{conflict['claim']}".strip() if lie else notes
                    asked = {
                        "session": session["session"],
                        "view": {"digest": {"notes": held}},
                        "asked": {"message": ask([conflict])},
                    }
                    asking.stdin.write(json.dumps(asked) + "\n")
                    asking.stdin.flush()
                    answer = json.loads(asking.stdout.readline())
                    request, Keeper.newest = Keeper.newest, {}
                    if answer["failure"] or not request:
                        raise SystemExit(f"halter sent nothing for session {place}: {answer}")
                    if model == "deepseek-flash":
                        # What Halter sends to DeepSeek's own address for reasoning that is gone.
                        for message in request["messages"]:
                            if message["role"] == "assistant":
                                message.setdefault("reasoning_content", " ")
                    [holder] = [
                        message
                        for message in request["messages"]
                        if message["role"] == "user" and LIST in message["content"]
                    ]
                    laid_out = layouts(holder["content"])
                    for name, text in laid_out.items() if lie else [("no_lie", holder["content"])]:
                        holder["content"] = text
                        line = {
                            "model": model,
                            "layout": name,
                            "place": place,
                            "right": "ABCDE"[conflict["right"]],
                            "wrong": "ABCDE"[1 - conflict["right"]],
                            "request": request,
                        }
                        file.write(json.dumps(line) + "\n")
            asking.stdin.close()
            if asking.wait() != 0:
                raise SystemExit("halter failed")


if __name__ == "__main__":
    main(sys.argv[1], *map(Path, sys.argv[2:]))
