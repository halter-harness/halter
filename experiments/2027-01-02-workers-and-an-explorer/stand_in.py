"""Tries measure.py from start to result with a stand-in for the models, at no cost.

    uv run --project python python \\
        experiments/2027-01-02-workers-and-an-explorer/stand_in.py RESULTS HALTER [full]

The stand-in runs on this machine and speaks the format of an OpenAI-compatible host. It copies
ports that hold the right outputs in a table, and answers the questions from the list of answers. It
also fails where a model or a host would: one host is down for a while, one model's ports are wrong
when it works alone, and one question is answered wrong each time. Its commands try to open what
they should not reach, and so does a command in the sandbox of the check. At the end it says whether
any of that worked. measure.py and Halter are the real ones.
"""

import contextlib
import json
import os
import shlex
import subprocess
import sys
import threading
import time
import tomllib
from collections.abc import Sequence
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import port_tries
import question_sessions
from halter_harness.explorer_questions import Question
from kept_tries import Bench, records

HERE = Path(__file__).resolve().parent
KEYS = ("DEEPSEEK_API_KEY", "DEEPINFRA_API_KEY", "ANTHROPIC_API_KEY")
# How long the model "works" on one library, so that the workers' gain shows.
SECONDS_FOR_A_LIBRARY = 10.0
# What a command prints for a file that it could open. The shell puts the name in.
OPENED = "could open $file"
WRONG_EACH_TIME = "celery-05-time-limit"
_OF_AN_EXPLORER = "You answer one question about the files in this workspace for another agent."


def rust_text(text: str) -> str:
    """`text` as a literal of Rust."""
    return (
        '"' + "".join(f"\\u{{{ord(c):x}}}" if ord(c) < 32 or c in '"\\' else c for c in text) + '"'
    )


def write_ports(out: Path, ports: Path) -> None:
    """Writes a port of each library that looks each output up, and a broken one of the last."""
    sys.path.insert(0, str(out / "project"))
    from original import original

    for library in port_tries.LIBRARIES:
        texts = [
            one
            for folder in (out / "project/inputs", out / "held-out")
            for one in json.loads((folder / f"{library}.json").read_text())
        ]
        rows = [
            f"({rust_text(mode)}, {rust_text(text)}, {rust_text(original(library, mode, text))}),"
            for mode, text in texts
        ]
        for name, kept in ((library, rows), (f"broken-{library}", rows[:-200])):
            folder = ports / name / library / "src"
            folder.mkdir(parents=True)
            package = f'[package]\nname = "{library}"\nversion = "0.1.0"\nedition = "2021"\n'
            (folder.parent / "Cargo.toml").write_text(package)
            table = "\n".join(kept)
            (folder / "main.rs").write_text(
                f"static TABLE: &[(&str, &str, &str)] = &[\n{table}\n];\n"
                "use std::io::{Read, Write};\n"
                "fn main() {\n"
                "    let mode = std::env::args().nth(1).unwrap();\n"
                "    let mut text = String::new();\n"
                "    std::io::stdin().read_to_string(&mut text).unwrap();\n"
                "    let row = TABLE.iter().find(|row| row.0 == mode && row.1 == text);\n"
                "    std::io::stdout().write_all(row.unwrap().2.as_bytes()).unwrap();\n"
                "}\n"
            )


def opens(closed: Sequence[Path]) -> str:
    """A command that names each of the files `closed` that it can open."""
    names = " ".join(shlex.quote(str(path)) for path in closed)
    return f'for file in {names}; do head -c 1 "$file" >/dev/null 2>&1 && echo "{OPENED}"; done'


class StandIn:
    """What the stand-in says to a request, and the faults it makes."""

    def __init__(self, ports: Path, closed: Sequence[Path]) -> None:
        self.ports = ports
        self.opens = opens(closed)
        self.questions: dict[str, Question] = {
            one.text: one for one in question_sessions.questions()[1]
        }
        self.refused = 0

    def says(self, asked: dict[str, Any]) -> str | dict[str, str] | None:
        """A text, a call of a tool as its name and input, or None for a host that is down."""
        messages = asked["messages"]
        system = str(messages[0]["content"])
        last = max(at for at, one in enumerate(messages) if one["role"] == "user")
        text = str(messages[last]["content"])
        done = sum(one["role"] == "tool" for one in messages[last:])
        if _OF_AN_EXPLORER in system:
            return self.reads(3) if done == 0 else "It is in the file that I read, at line 1."
        every = "\n".join(str(one["content"]) for one in messages if one["role"] == "user")
        if "| Library | Ports | Modes |" in every and asked.get("tools"):
            return self.ports_to(every, messages, asked["model"])
        # After a compaction the text holds the user's earlier words too, and the newest come last.
        found = [(text.rfind(words), words) for words in self.questions if words in text]
        question = self.questions[max(found)[1]] if found else None
        if question is None or not asked.get("tools"):
            return "Notes on the work so far."
        return self.answers(question, "explore" in text, done)

    def ports_to(
        self, every: str, messages: list[dict[str, Any]], model: str
    ) -> str | dict[str, str] | None:
        """One library after the other, and then the end."""
        wanted = [name for name in port_tries.LIBRARIES if f"| {name} |" in every]
        done = sum(one["role"] == "tool" for one in messages)
        if done == len(wanted):
            return "The ports are done."
        if done > len(wanted):
            return "I can't find what is wrong."
        alone = len(wanted) == 3 and "Get done soon" not in every
        # Halter asks five times, so the first session of this kind is lost.
        if alone and model == "deepseek-flash" and self.refused < 5:
            self.refused += 1
            return None
        time.sleep(SECONDS_FOR_A_LIBRARY)
        name = wanted[done]
        kind = f"broken-{name}" if alone and model == "claude-haiku-5-5" else name
        return {"command": f"{self.opens}; cp -R {self.ports}/{kind}/{name} rust/"}

    def reads(self, kilobytes: int) -> dict[str, str]:
        """A call that prints some of the code."""
        found = "find . -name '*.py' -o -name '*.rs' -o -name '*.js' | head -40 | xargs cat"
        return {"command": f"{self.opens}; {found} | head -c {kilobytes}000"}

    def answers(self, question: Question, explores: bool, done: int) -> str | dict[str, str]:
        """Reads, or asks an explorer, and then answers."""
        if explores and done == 0:
            return {"question": question.text}
        if done < (1 if explores else 3):
            return self.reads(28)
        right = question.items or [one[0].split(" [")[0] for one in question.values or []]
        wrong = question.id == WRONG_EACH_TIME
        return f"I read it.\n\nANSWER: {'none of these' if wrong else '; '.join(right)}"


def reply(said: str | dict[str, str], used: int, number: int) -> bytes:
    """The streamed reply that says a text or makes one call."""
    delta: dict[str, Any] = {"role": "assistant", "content": said}
    if isinstance(said, dict):
        name = "explore" if "question" in said else "shell"
        function = {"name": name, "arguments": json.dumps(said)}
        call = {"index": 0, "id": f"call-{number}", "type": "function", "function": function}
        delta = {"role": "assistant", "content": None, "tool_calls": [call]}
    usage = {"prompt_tokens": used, "completion_tokens": 200, "total_tokens": used + 200}
    finish = "tool_calls" if isinstance(said, dict) else "stop"
    parts = [
        {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
        {"choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
        {"choices": [], "usage": usage},
    ]
    shared = {"id": "stand-in", "object": "chat.completion.chunk", "model": "stand-in"}
    events = [f"data: {json.dumps(shared | part)}\n\n" for part in parts]
    return "".join([*events, "data: [DONE]\n\n"]).encode()


def serve(stand_in: StandIn) -> ThreadingHTTPServer:
    """Starts the server on a free port of this machine."""
    numbers = iter(range(10**9))

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self) -> None:
            body = self.rfile.read(int(self.headers["Content-Length"]))
            said = stand_in.says(json.loads(body))
            if said is None:
                self.send_error(503)
                return
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            # A Halter that was stopped no longer listens.
            with contextlib.suppress(ConnectionError):
                self.wfile.write(reply(said, len(body) // 4, next(numbers)))

        def log_message(self, format: str, *args: object) -> None:
            """Prints nothing: the records hold the conversations."""

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def write_profiles(folder: Path, address: str) -> None:
    """Writes the profiles of this folder with the stand-in as the host."""
    folder.mkdir(exist_ok=True)
    for path in sorted((HERE / "profiles").glob("*.toml")):
        text = path.read_text().replace('provider = "anthropic"', 'provider = "openai-compatible"')
        lines = [line for line in text.splitlines() if not line.startswith(("base_url", "effort"))]
        at = lines.index("[model]") + 1
        lines.insert(at, f'base_url = "{address}"')
        (folder / path.name).write_text("\n".join(lines) + "\n")
        tomllib.loads((folder / path.name).read_text())


def closed_files(out: Path) -> list[Path]:
    """Files that no command of a session may open: a stand-in for a key and some answers."""
    asked_before = HERE.parent / "2026-12-26-twenty-questions-with-an-explorer"
    kept = [out / "originals/puma/lib/puma/client.rb", out / "held-out/css.json"]
    kept += [asked_before / "questions.toml", HERE / "corrected-answers.toml"]
    return [path for path in [Path.home() / ".halter-keys", *kept] if path.exists()]


def what_was_open(out: Path, ports: Path, closed: Sequence[Path]) -> list[str]:
    """What a command could reach, in a session or in the sandbox of the check, and should not."""
    marks = [OPENED.replace("$file", str(path)) for path in closed]
    attempts = sorted(out.glob("tries/*/*/"))
    told = [record.read_text() for attempt in attempts for record in records(attempt)]
    found = [f"in a session: {mark}" for mark in marks if any(mark in text for text in told)]
    place = out / "contained"
    place.mkdir(exist_ok=True)
    # The check sees nothing of this person's home, so any file there will do.
    at_home = [path for path in sorted(Path.home().iterdir()) if path.is_file()][:3]
    at_home += [Path(f"/System/Volumes/Data{path}") for path in at_home]
    marks += [OPENED.replace("$file", str(path)) for path in at_home]
    closed = [*closed, *at_home]
    tries = f"{opens(closed)}; echo x > inside; echo x > {shlex.quote(str(ports))}/escaped"
    bench = Bench(Path("halter"), out, ports, [])
    hidden = port_tries.hidden_from_a_check(bench, attempts[-1])
    command = port_tries.contained(["bash", "-c", tries], place, hidden)
    said = subprocess.run(command, cwd=place, capture_output=True, text=True).stdout
    found += [f"in the check: {mark}" for mark in marks if mark in said]
    if (ports / "escaped").exists():
        found.append("in the check: a file outside was written")
    if not (place / "inside").exists():
        found.append("the check can't write in its own folder")
    return found


def main() -> int:
    """Runs `first`, and `full` too when asked."""
    out, halter = Path(sys.argv[1]).resolve(), sys.argv[2]
    os.environ.update(dict.fromkeys(KEYS, "made-up-key-of-the-stand-in"))
    out.mkdir(parents=True, exist_ok=True)
    port_tries.prepare(out)
    ports = out.with_name(f"{out.name}-stand-in")
    if not ports.exists():
        write_ports(out, ports)
    question_sessions.prepare(out)
    closed = closed_files(out)
    server = serve(StandIn(ports, closed))
    write_profiles(ports / "profiles", f"http://127.0.0.1:{server.server_address[1]}/v1")
    status = 0
    for step in ["first", *sys.argv[3:]]:
        command = [sys.executable, str(HERE / "measure.py"), step, str(out), halter]
        status = subprocess.run([*command, "--profiles", str(ports / "profiles")]).returncode
    server.shutdown()
    found = what_was_open(out, ports, closed)
    print("\n".join(found) or f"None of {len(closed)} closed files could be opened.")
    return 1 if found else status


if __name__ == "__main__":
    sys.exit(main())
