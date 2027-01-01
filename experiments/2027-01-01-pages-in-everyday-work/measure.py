"""Gives Halter the prompts of jobs.toml, one try each, and says what became of each page.

Run it from the repository's root, with DEEPSEEK_API_KEY in the environment:

    uv run --project python python \\
        experiments/2027-01-01-pages-in-everyday-work/measure.py HALTER RESULTS

HALTER is the installed program. RESULTS is a new folder that gets the sessions' records, the pages
and results.json. Halter runs in a terminal of its own and keeps its files in RESULTS. Its commands
can't read the user's own sessions, pages and keys. This program answers in place of the browser. It
says yes to commands and no to anything else, such as one more host or a web search. It stops by
itself at the cost cap, and doesn't start in DeepSeek's peak hours.

Open an app of RESULTS from a copy that Halter saved. The kept file is what the model wrote, without
the locked frame around it.
"""

import fcntl
import html
import http.client
import json
import os
import pty
import re
import shlex
import shutil
import signal
import struct
import sys
import termios
import threading
import time
import tomllib
from datetime import UTC, datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
CAP_USD = 1.0
MOST_FOR_A_SESSION_USD = 0.12
LONGEST_PROMPT_SECONDS = 600
LONGEST_START_SECONDS = 30
SECONDS_BEFORE_A_SECOND_TRY = 60
LONGEST_COMMAND_ROWS = 400
QUESTION_LINES = ["approval_requested", "approval_decided"]
# Halter hides its own home from commands. In this run that is another one, so the user's stands
# here, beside a file of keys.
KEPT_FROM_COMMANDS = [Path.home() / ".halter", Path.home() / ".halter-keys"]


def is_peak(now):
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


def wait_for(what, is_there, seconds):
    """Waits until `is_there` gives something true, and returns it."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if found := is_there():
            return found
        time.sleep(0.1)
    raise TimeoutError(f"waited {seconds} seconds for {what}")


class Tab:
    """Stands in for a browser's tab that Halter opened with the file at `way_in`."""

    def __init__(self, way_in):
        address = re.search(r"0;url=http://([^/]+)(/open/[^\"]+)", way_in.read_text())
        self.host = address[1]
        answer, first = self.ask("GET", address[2], {"Sec-Fetch-Dest": "document"})
        self.cookie = answer.getheader("Set-Cookie").split(";")[0]
        self.secret = re.search(r'data-secret="([^"]+)"', first)[1]
        self.path = re.search(r'data-to="([^"]+)"', first)[1]
        self.load()
        self.said = 0
        threading.Thread(target=self.stay, daemon=True).start()

    def ask(self, method, path, headers, body=None):
        """Sends one request to Halter. Returns its answer and the text in it."""
        connection = http.client.HTTPConnection(self.host, timeout=10)
        try:
            connection.request(method, path, body, headers)
            answer = connection.getresponse()
            text = answer.read().decode()
        finally:
            connection.close()
        if answer.status >= 300:
            raise OSError(f"{method} {path} got {answer.status}: {text}")
        return answer, text

    def load(self):
        """Loads the page in its newest version, as a real tab does by itself."""
        where = {
            "Cookie": self.cookie,
            "Sec-Fetch-Dest": "document",
            "Sec-Fetch-Site": "same-origin",
        }
        self.html = self.ask("GET", self.path, where)[1]
        self.version = int(re.search(r'data-version="(\d+)"', self.html)[1])

    def stay(self):
        """Asks for the newest version once a second, so that Halter knows of the tab."""
        tab = os.urandom(16).hex()
        headers = {
            "Cookie": self.cookie,
            "Sec-Fetch-Dest": "empty",
            "Sec-Fetch-Site": "same-origin",
        }
        while True:
            self.said += 1
            try:
                path = f"{self.path}/newest/{tab}/{self.said}/shown"
                if int(self.ask("GET", path, headers)[1]) > self.version:
                    self.load()
            except OSError:
                return
            time.sleep(1)

    def comment(self, comments):
        """Sends `comments` as the page's button does."""
        body = json.dumps({"version": self.version, "comments": comments})
        headers = {
            "Cookie": self.cookie,
            "Content-Type": "application/json",
            "Origin": f"http://{self.host}",
            "Sec-Fetch-Dest": "empty",
            "Sec-Fetch-Site": "same-origin",
            "X-Halter": self.secret,
        }
        self.ask("POST", f"{self.path}/comments", headers, body)


class Session:
    """Halter in a terminal of its own, in `place`, which keeps what it leaves."""

    def __init__(self, halter, place):
        self.place = place
        self.tabs = []
        self.opened = place / "opened"
        for name in ["home", "bin"]:
            (place / name).mkdir(exist_ok=True)
        aside = place / "opening"
        opener = (
            f'#!/bin/sh\ncp "$1" {shlex.quote(str(aside))}\n'
            f"mv {shlex.quote(str(aside))} {shlex.quote(str(self.opened))}\n"
        )
        for name in ["open", "xdg-open"]:
            (place / "bin" / name).write_text(opener)
            (place / "bin" / name).chmod(0o755)
        hidden = json.dumps([str(path) for path in KEPT_FROM_COMMANDS])
        (place / "home" / "policy.toml").write_text(f"[files]\nhidden = {hidden}\n")
        before = set(self.records())
        args = ["--sandbox", "os", "--no-checkpoints", "--session-dir", str(place / "sessions")]
        args += ["--profile", str(HERE / "deepseek-flash.toml")]
        args += ["--max-cost-usd", str(MOST_FOR_A_SESSION_USD)]
        env = {
            "PATH": f"{place}/bin:{os.environ['PATH']}",
            # The real one, since Halter finds there what it hides from commands.
            "HOME": str(Path.home()),
            "HALTER_HOME": str(place / "home"),
            "DEEPSEEK_API_KEY": os.environ["DEEPSEEK_API_KEY"],
            "HALTER_MODEL_PORTS": "",
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "DISPLAY": ":0",
        }
        self.screen = b""
        self.pid, self.terminal = pty.fork()
        if self.pid == 0:
            # This copy of the program ends here, also when Halter can't start.
            try:
                os.chdir(place / "workspace")
                os.execve(halter, [halter, *args], env)
            finally:
                os._exit(127)
        fcntl.ioctl(self.terminal, termios.TIOCSWINSZ, struct.pack("HHHH", 38, 100, 0, 0))
        threading.Thread(target=self._read, daemon=True).start()
        started = b"Type what you want done"
        new = lambda: next(iter(set(self.records()) - before), None)  # noqa: E731
        try:
            wait_for("Halter to start", lambda: started in self.screen, LONGEST_START_SECONDS)
            self.record = wait_for("the session's record", new, LONGEST_START_SECONDS)
        except TimeoutError:
            self.end()
            raise

    def records(self):
        """The records of the sessions in this place."""
        return (self.place / "sessions").glob("*/record.jsonl")

    def _read(self):
        while True:
            try:
                self.screen += os.read(self.terminal, 65536)
            except OSError:
                return

    def lines(self):
        """What the record holds so far. A last line that is still being written is left out."""
        # Text in a line may hold other characters that `splitlines` takes for the end of a line.
        whole = self.record.read_text().split("\n")[:-1]
        return [json.loads(line) for line in whole]

    def prompt(self, words):
        """Gives Halter `words` and waits until it is done. Returns the lines they brought."""
        before = len(self.lines())
        os.write(self.terminal, words.encode())
        # A return that comes with the words would count as pasted.
        time.sleep(0.5)
        os.write(self.terminal, b"\r")
        return self.follow(before)

    def comment(self, comments):
        """Sends `comments` from the page and waits until Halter is done with them."""
        before = len(self.lines())
        self.tabs[-1].comment(comments)
        return self.follow(before)

    def follow(self, before):
        """Opens what Halter opens and answers what it asks, until the prompt has ended."""
        deadline = time.monotonic() + LONGEST_PROMPT_SECONDS
        while time.monotonic() < deadline:
            new = self.lines()[before:]
            if any(line["type"] == "prompt_ended" for line in new):
                return new
            if self.opened.exists():
                self.tabs.append(Tab(self.opened))
                self.opened.unlink()
            asked = [line for line in new if line["type"] in QUESTION_LINES]
            if asked and asked[-1]["type"] == "approval_requested":
                self.answer(asked[-1]["question"])
            time.sleep(0.2)
        raise TimeoutError(f"a prompt took more than {LONGEST_PROMPT_SECONDS} seconds")

    def answer(self, question):
        """Says yes to a command and no to anything else. Halter takes a yes once it has shown the
        whole command, so this goes to the end of a long one first."""
        time.sleep(1)
        os.write(self.terminal, b"\x1b[B" * LONGEST_COMMAND_ROWS)
        time.sleep(1)
        os.write(self.terminal, b"y" if question["kind"] == "command" else b"n")
        time.sleep(1)

    def cost_usd(self):
        """What the session has cost, as its record has it."""
        return sum(line.get("cost_usd") or 0 for line in self.lines())

    def end(self):
        """Closes Halter, and stops it when that takes too long."""
        os.write(self.terminal, b"\x03\x04")
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            if os.waitpid(self.pid, os.WNOHANG)[0]:
                return
            time.sleep(0.05)
        os.kill(self.pid, signal.SIGKILL)
        os.waitpid(self.pid, 0)


def newest_page(place):
    """The newest kept version in `place` as its page's name, its number and its content."""
    kept = (place / "home/pages").glob("*/kept/*/*.html")
    versions = [path for path in kept if path.stem.isdigit()]
    if not versions:
        return None
    path = max(versions, key=lambda path: json.loads(note_of(path))["shown_at"])
    return path.parent.name, int(path.stem), path.read_text()


def note_of(path):
    """The note beside the version at `path`."""
    return path.with_suffix(".json").read_text()


def text_of(content):
    """The text of a page as `plain` has it, with no mark between thousands."""
    text = html.unescape(re.sub(r"<[^>]+>", " ", content))
    return plain(re.sub(r"(?<=\d)[,.\u202f\u00a0 ](?=\d{3}(?!\d))", "", text))


def plain(text):
    """`text` in small letters, with one space for each gap or hyphen, and "day" for "days"."""
    spaced = re.sub(r"[\s\u2010-\u2015-]+", " ", text.lower())
    return re.sub(r"\bdays\b", "day", spaced)


def piece_with(words, content):
    """The first piece of text on the page that has `words`."""
    pieces = (html.unescape(piece).strip() for piece in re.split(r"<[^>]+>", content))
    return next((piece for piece in pieces if plain(words) in plain(piece)), None)


def shown(lines):
    """How the calls of `show` in `lines` ended. One that Halter turned down at once counts too."""
    calls = [
        block["id"]
        for line in lines
        if line["type"] == "assistant_message"
        for block in line["blocks"]
        if block["type"] in ("tool_call", "malformed_tool_call") and block["name"] == "show"
    ]
    ends = {
        line["call_id"]: line["status"] for line in lines if line["type"] == "tool_call_finished"
    }
    return [ends.get(call, "no result") for call in calls]


def end_of(lines):
    """Why the last prompt in `lines` ended."""
    return [line["reason"] for line in lines if line["type"] == "prompt_ended"][-1]


def ask(way):
    """Asks with `way`, and once more when the model could not be reached. Returns all lines."""
    lines = way()
    if end_of(lines) == "model_error":
        print("The model could not be reached. Asking once more in a minute.")
        time.sleep(SECONDS_BEFORE_A_SECOND_TRY)
        lines += way()
    return lines


def problems_of(job, calls, page, before):
    """What is wrong with the newest `page` after `job`, when the one `before` it is known."""
    if "completed" not in calls or page is None:
        return [f"no page was shown, {len(calls)} calls"]
    name, _, content = page
    text = text_of(content)
    found = [f"the page lacks {words}" for words in job["holds"] if plain(words) not in text]
    lacks = job.get("lacks", [])
    found += [f"the page still has {words}" for words in lacks if plain(words) in text]
    for words in job.get("has_more_of", []):
        if text.count(words) <= text_of(before[2]).count(words):
            found.append(f"nothing was added on {words}")
    if len(calls) > 2:
        found.append(f"show was called {len(calls)} times")
    if job.get("same_page") and (before is None or name != before[0]):
        found.append("it is another page")
    if job.get("has_a_chart") and not re.search(r"<svg|<img[^>]+data:image/", content):
        found.append("it has no chart")
    if job.get("is_an_app"):
        if "<script" not in content:
            found.append("it is no app")
        # The names of the languages SVG and XHTML look like addresses, and nothing loads them.
        if outside := re.findall(r"https?://(?!www\.w3\.org/)[^\s\"'<>)]+", content):
            found.append(f"it names {', '.join(outside)}")
    return found


def problems_of_the_end(lines):
    """What is wrong with how the last prompt in `lines` ended."""
    return [] if end_of(lines) == "completed" else [f"it ended with {end_of(lines)}"]


class Run:
    """All jobs in one folder of results."""

    def __init__(self, halter, results):
        self.halter, self.results = halter, results
        self.sessions = {}
        self.running = []
        self.rows = []
        self.spent = 0.0

    def place(self, name, files):
        """A new place whose workspace holds a copy of `files`."""
        place = self.results / name
        place.mkdir()
        if files == "empty":
            (place / "workspace").mkdir()
        else:
            shutil.copytree(HERE / "files" / files, place / "workspace")
        return place

    def start(self, place):
        """Starts a session in `place`, unless the next one could pass the cap."""
        if self.spent + MOST_FOR_A_SESSION_USD > CAP_USD:
            raise SystemExit(f"stopped at ${self.spent:.2f}, close to the cap of ${CAP_USD:.2f}")
        self.running.append(Session(self.halter, place))
        return self.running[-1]

    def end(self, session):
        """Closes the Halter of `session`, when it still runs."""
        if session in self.running:
            self.running.remove(session)
            session.end()

    def session_of(self, job):
        """The session that `job` is for: the one it goes on with, or a new one."""
        earlier = job.get("goes_on") or job.get("after")
        if earlier is None:
            return self.start(self.place(job["name"], job["files"]))
        if earlier not in self.sessions:
            raise LookupError(f"the job {earlier} didn't finish")
        session = self.sessions[earlier]
        return session if "goes_on" in job else self.start(session.place)

    def job(self, job):
        """Runs one of the six jobs and notes what became of it."""
        name, session, cost = job["name"], None, 0.0
        try:
            session = self.session_of(job)
            cost = session.cost_usd()
            before = newest_page(session.place)
            if "comments" in job:
                if not session.tabs:
                    raise LookupError("there is no page to comment on")
                made = [
                    {"quote": piece_with(one["on"], before[2]) if "on" in one else None}
                    | {"words": one["words"]}
                    for one in job["comments"]
                ]
                lines = ask(lambda: session.comment(made))
            else:
                lines = ask(lambda: session.prompt(job["prompt"]))
            calls = shown(lines)
            problems = problems_of(job, calls, newest_page(session.place), before)
            problems += problems_of_the_end(lines)
            self.sessions[name] = session
        except (OSError, LookupError, TimeoutError) as error:
            calls, problems = [], [f"{type(error).__name__}: {error}"]
            if session:
                self.end(session)
        # The comments need the session that has the page open.
        if session and name != "plan":
            self.end(session)
        self.note(name, calls, problems, session.cost_usd() - cost if session else 0.0)

    def ordinary(self, number, prompt):
        """Runs one of the ordinary prompts, for which `show` must not be called."""
        name, session = f"ordinary-{number}", None
        try:
            session = self.start(self.place(name, "till"))
            lines = ask(lambda: session.prompt(prompt))
            calls = shown(lines)
            problems = ["it called show"] if calls else []
            problems += problems_of_the_end(lines)
        except (OSError, TimeoutError) as error:
            calls, problems = [], [f"{type(error).__name__}: {error}"]
        if session:
            self.end(session)
        self.note(name, calls, problems, session.cost_usd() if session else 0.0)

    def note(self, name, calls, problems, cost):
        """Prints a line on a prompt and keeps it in results.json."""
        self.spent += cost
        self.rows.append({"name": name, "show": calls, "problems": problems, "cost_usd": cost})
        (self.results / "results.json").write_text(json.dumps(self.rows, indent=1) + "\n")
        print(f"{'FAILED' if problems else 'passed'}  {name}  ${cost:.3f}  {'; '.join(problems)}")


def main():
    """Runs every prompt of jobs.toml and prints what it cost."""
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    if not os.environ.get("DEEPSEEK_API_KEY"):
        raise SystemExit("DEEPSEEK_API_KEY is not set")
    if is_peak(datetime.now(UTC)):
        raise SystemExit("DeepSeek charges its peak prices now. They end at 04:00 and 10:00 UTC.")
    halter, results = shutil.which(sys.argv[1]), Path(sys.argv[2]).resolve()
    if halter is None:
        raise SystemExit(f"there is no program {sys.argv[1]}")
    halter = os.path.abspath(halter)
    results.mkdir(parents=True)
    plan = tomllib.loads((HERE / "jobs.toml").read_text())
    run = Run(halter, results)
    try:
        for job in plan["jobs"]:
            run.job(job)
        for number, one in enumerate(plan["ordinary"], 1):
            run.ordinary(number, one["prompt"])
    finally:
        for session in list(run.running):
            run.end(session)
        print(f"${run.spent:.2f} in all. The records and the pages are in {results}")


if __name__ == "__main__":
    main()
