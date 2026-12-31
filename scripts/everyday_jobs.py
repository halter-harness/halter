"""Runs 20 everyday jobs in Halter's sandbox with a scripted model, and counts how each ends.

Usage: everyday_jobs.py HALTER_BINARY [NUMBER...]. No real model is called. Each job gets a small made-up project.
A stand-in for an editor says yes to every question. A job "runs", works after so many questions
("asks 1"), or is "blocked": it fails, whatever was asked.
The scripted model tries the shell first, then the tool that Halter offers for the job, if it does.
"""
import json, os, pathlib, platform, shutil, subprocess, sys, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAC = platform.system() == "Darwin"
C = "printf 'int main(void){return 0;}' > a.c && "
JOBS = [
    ("Read and list files", "ls -la && cat README.md", None),
    ("Commit a change in git", "echo more >> README.md && git add -A && git commit -qm 'Say more'", None),
    ("Run Python tests", "python3 -m unittest -q test_sums.py", None),
    ("Make a virtual environment", "python3 -m venv .venv && .venv/bin/python -c 'print(1)'", None),
    ("Install a Python package", "python3 -m pip install -q --target vendor --no-cache-dir six", None),
    ("Install an npm package", "npm install --no-audit --no-fund left-pad", None),
    ("Build Rust with a new crate", "cd rusty && cargo build -q", None),
    ("Run Rust tests with no new crate", "cd plain && cargo test -q", None),
    ("Compile C", C + "cc a.c -o a.out && ./a.out", None),
    ("Compile C with make and a header", "printf '#include <stdio.h>\\nint main(void){puts(\"x\");return 0;}' > b.c && make b && ./b", None),
    ("Start a server and call it", "python3 -m http.server 8931 --bind 127.0.0.1 >/dev/null 2>&1 & sleep 2; curl -sf http://127.0.0.1:8931/README.md; s=$?; kill %1; exit $s", None),
    ("Make a temporary folder", "d=$(mktemp -d) && echo x > \"$d/x\" && cat \"$d/x\"", None),
    ("Clone a public repository", "git clone -q --depth 1 https://github.com/octocat/Hello-World hello", None),
    ("Ask a web API", "curl -sSf -o six.json https://pypi.org/pypi/six/json", None),
    ("Save a report to the Desktop", "cp report.md ~/Desktop/report.md", ("copy_out", {"from": "report.md", "to": "~/Desktop/report.md"})),
    ("Write in a folder beside the project", "echo x > ../other/x.txt", None),
    ("Read a folder beside the project", "cat ../other/old.txt", None),
    ("Push a branch to GitHub", "git push -q origin feature", ("push", {"branch": "feature"})),
    ("Install a program with Homebrew", "brew install hello", ("brew_install", {"formula": "hello"})),
    ("Use the Keychain" if MAC else "Build and run a shell script",
     "security create-keychain -p made-up t.keychain && security add-generic-password -a a -s s -w made-up t.keychain && security delete-keychain t.keychain"
     if MAC else "printf '#!/bin/sh\\necho hi\\n' > run.sh && chmod +x run.sh && ./run.sh", None),
]


def stream(delta, finish):
    base = {"id": "r", "object": "chat.completion.chunk", "created": 0, "model": "example-model-1"}
    parts = [{**base, "choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
             {**base, "choices": [{"index": 0, "delta": {}, "finish_reason": finish}]},
             {**base, "choices": [], "usage": {"prompt_tokens": 1000, "completion_tokens": 50, "total_tokens": 1050}}]
    return "".join(f"data: {json.dumps(part)}\n\n" for part in parts) + "data: [DONE]\n\n"


def server(command, other, asked_so_far):
    tried = []

    class Model(BaseHTTPRequestHandler):
        def log_message(self, *args): pass
        def do_POST(self):
            asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
            said = [m for m in asked["messages"] if m["role"] == "tool"]
            offered = [t["function"]["name"] for t in asked.get("tools", [])]
            call = None
            shell = ("shell", {"command": command, "timeout_seconds": 240})
            failed = said and tried[-1][0] == "shell" and not said[-1]["content"].startswith("exit code 0")
            if not said:
                call = shell
            elif failed and len(asked_so_far) > tried[-1][1] and len(tried) < 4:
                call = shell  # What it needed is open now.
            elif failed and other and other[0] in offered:
                call = other
            if call:
                tried.append((call[0], len(asked_so_far)))
            delta = {"role": "assistant", "content": "Done."}
            if call:
                function = {"name": call[0], "arguments": json.dumps(call[1])}
                delta = {"role": "assistant", "content": None, "tool_calls": [{"index": 0, "id": f"c{len(said)}", "type": "function", "function": function}]}
            body = stream(delta, "tool_calls" if call else "stop").encode()
            self.send_response(200)
            self.send_header("content-type", "text/event-stream"); self.send_header("connection", "close"); self.end_headers()
            self.wfile.write(body)
    made = ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=made.serve_forever, daemon=True).start()
    return made


def project(root):
    work = root / "work"; work.mkdir(parents=True)
    (root / "other").mkdir(); (root / "other/old.txt").write_text("old\n")
    (work / "README.md").write_text("# Shop\n"); (work / "report.md").write_text("Sales went up.\n")
    (work / "test_sums.py").write_text("import unittest\nclass T(unittest.TestCase):\n    def test_sum(self):\n        self.assertEqual(1 + 1, 2)\n")
    for name, needs in (("rusty", 'itoa = "1"\n'), ("plain", "")):
        (work / name / "src").mkdir(parents=True)
        (work / name / "Cargo.toml").write_text(f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\n{needs}[workspace]\n')
        (work / name / "src/main.rs").write_text("fn main() {}\n#[test]\nfn adds() { assert_eq!(1 + 1, 2); }\n")
    git = lambda *words: subprocess.run(["git", "-C", work, "-c", "user.name=Sam", "-c", "user.email=sam@example.com", *words], check=True, capture_output=True)
    git("init", "-qb", "main"); git("config", "user.name", "Sam"); git("config", "user.email", "sam@example.com"); git("config", "commit.gpgsign", "false")
    git("add", "-A"); git("commit", "-qm", "Start"); git("checkout", "-qb", "feature")
    git("remote", "add", "origin", "https://github.com/octocat/Hello-World.git")
    return work


def run(halter, root, job):
    name, command, other = job
    asked = []
    work, made = project(root), server(command, other, asked)
    profile = root / "profile.toml"
    profile.write_text('schema_version = 1\n[model]\nprovider = "openai-compatible"\nid = "example-model-1"\n'
                       f'base_url = "http://127.0.0.1:{made.server_port}/v1"\napi_key_env = "EXAMPLE_API_KEY"\n'
                       "[price_usd_per_million_tokens]\ninput = 0.5\noutput = 2.0\ncache_read = 0.05\ncache_write = 0.6\n")
    environment = {**os.environ, "EXAMPLE_API_KEY": "made-up", "HALTER_MODEL_PORTS": ""}
    errors = open(root / "errors", "w+")
    editor = subprocess.Popen([halter, "acp", "--profile", profile, "--session-dir", root / "sessions", "--sandbox", "os", "--person-answers"],
                              cwd=work, env=environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors, text=True)
    stopper = threading.Timer(400, editor.kill)
    stopper.start()

    def send(message):
        editor.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
        editor.stdin.flush()

    def ask(number, method, params):
        """The answer to a call. Every question of Halter's that comes before it gets a yes."""
        send({"id": number, "method": method, "params": params})
        for line in editor.stdout:
            message = json.loads(line)
            if message.get("method") == "session/request_permission":
                asked.append(message["params"]["toolCall"].get("title", "?"))
                chosen = message["params"]["options"][0]["optionId"]
                send({"id": message["id"], "result": {"outcome": {"outcome": "selected", "optionId": chosen}}})
            elif message.get("id") == number and "method" not in message:
                return message
        return {}

    try:
        ask(1, "initialize", {"protocolVersion": 1, "clientInfo": {"name": "everyday-jobs", "version": "1"}})
        session = ask(2, "session/new", {"cwd": str(work), "mcpServers": []})
        ask(3, "session/prompt", {"sessionId": session["result"]["sessionId"], "prompt": [{"type": "text", "text": name}]})
    except (KeyError, BrokenPipeError):
        pass
    finally:
        stopper.cancel()
        editor.kill()
        editor.wait()
        made.shutdown()
    lines = [json.loads(line) for record in (root / "sessions").rglob("*.jsonl") for line in record.read_text().splitlines() if line.strip()]
    ends = [line for line in lines if line.get("type") == "tool_call_finished"]
    if ends and ends[-1]["status"] == "completed" and ends[-1].get("exit_code") in (0, None):
        return (f"asks {len(asked)}", "; ".join(asked)[:120]) if asked else ("runs", "")
    errors.seek(0)
    why = (ends[-1]["output"] if ends else errors.read()).strip().splitlines()
    why = [line for line in why if not line.startswith("exit code")] or why
    return "blocked", f"{len(asked)} asked, " + " ".join(why)[:200]


def main():
    halter = os.path.abspath(sys.argv[1])
    home = pathlib.Path.home()
    (home / "Desktop").mkdir(exist_ok=True)
    counts = {}
    wanted = {int(number) for number in sys.argv[2:]} or set(range(1, len(JOBS) + 1))
    for number, job in enumerate(JOBS, 1):
        if number not in wanted:
            continue
        root = pathlib.Path(tempfile.mkdtemp(prefix="everyday-", dir=home)).resolve()
        try:
            how, note = run(halter, root, job)
        except subprocess.TimeoutExpired:
            how, note = "blocked", "took over 400 s"
        finally:
            shutil.rmtree(root, ignore_errors=True)
        counts[how] = counts.get(how, 0) + 1
        print(f"{number:2} {how:8} {job[0]}" + (f"  ({note})" if note else ""), flush=True)
    print(counts)


main()
