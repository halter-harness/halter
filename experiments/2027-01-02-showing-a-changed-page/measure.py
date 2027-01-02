"""Counts what the reminder of a changed page does, in the prompts of jobs.toml.

Run it from the repository's root, with DEEPSEEK_API_KEY in the environment:

    uv run --project python python \\
        experiments/2027-01-02-showing-a-changed-page/measure.py HALTER RESULTS

HALTER is the installed program, with the reminder. RESULTS is a new folder that gets the sessions'
records, the pages and results.json. Four sessions run at a time. The program of the measurement of
pages in everyday work starts each one and answers what it asks. This one stops by itself at the
cost cap, and doesn't start in DeepSeek's peak hours.
"""

import hashlib
import importlib.util
import json
import os
import shutil
import sys
import threading
import tomllib
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime, timedelta
from pathlib import Path

HERE = Path(__file__).resolve().parent
SESSIONS = HERE.parent / "2027-01-01-pages-in-everyday-work" / "measure.py"
CAP_USD = 1.0
AT_A_TIME = 4
NEITHER = "changed a page, and was neither reminded nor showed it"


def program_of_sessions():
    """The earlier measurement's program, which runs Halter in a terminal and answers it."""
    spec = importlib.util.spec_from_file_location("sessions", SESSIONS)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


sessions = program_of_sessions()


def keep_as_seen(project, source):
    """Makes the file at `source` a page that the user saw a day ago, in Halter's `project`. Returns
    the page's name."""
    yesterday = datetime.now(UTC) - timedelta(days=1)
    for file in source.parent.iterdir():
        before = (yesterday - timedelta(hours=1)).timestamp()
        os.utime(file, (before, before))
    name = f"{source.stem}-{hashlib.sha256(os.fsencode(source)).hexdigest()[:12]}"
    page = project / "kept" / name
    page.mkdir(parents=True)
    shutil.copyfile(source, page / "1.md")
    (page / "1.html").write_text("<p>The page as it was yesterday.</p>\n")
    note = {
        "source": str(source),
        "title": source.stem,
        "kind": "app" if source.suffix == ".html" else "document",
        "shown_at": yesterday.strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    (page / "1.json").write_text(json.dumps(note))
    return name


def hashes(files):
    """What each of `files` holds, to tell a changed one."""
    return {file: hashlib.sha256(file.read_bytes()).digest() for file in files if file.is_file()}


def reminder_in(lines):
    """Where in `lines` the reminder stands, or none."""
    return next((at for at, line in enumerate(lines) if line.get("guard") == "changed_page"), None)


def shown_in(lines, pages=None):
    """How often one of `pages` was shown in `lines`, or any page where none are named."""
    shown = [line["page"]["page"] for line in lines if line.get("page")]
    return sum(pages is None or page in pages for page in shown)


def cost_of(lines):
    """What the replies in `lines` cost."""
    return sum(line.get("cost_usd") or 0 for line in lines)


def outcome(row):
    """What became of a try, as the plan counts it."""
    if row["kind"] == "other" and (row["problem"] or row["shown_first"] or row["shown_after"]):
        return "went wrong" if row["problem"] else "showed a page that nobody asked for"
    if row["reminded"]:
        shown = row["shown_after"] and not row["problem"]
        return "shown after the reminder" if shown else "not shown after the reminder"
    if row["problem"]:
        return "went wrong"
    if not row["changed"]:
        return "changed no page"
    return "shown without the reminder" if row["shown_first"] else NEITHER


class Run:
    """All tries, in one folder of results."""

    def __init__(self, halter, results):
        self.halter, self.results = halter, results
        self.lock = threading.Lock()
        self.rows = []
        self.running = []
        self.spent = 0.0

    def start(self, place):
        """Starts a session in `place`, unless it could bring the cost past the cap."""
        with self.lock:
            could_cost = (len(self.running) + 1) * sessions.MOST_FOR_A_SESSION_USD
            if self.spent + could_cost > CAP_USD:
                raise RuntimeError("not run, close to the cap")
            self.running.append(place)
        return sessions.Session(self.halter, place)

    def one_try(self, kind, job, number):
        """Runs one try of `job` and notes what the reminder did in it."""
        name = f"{job['name']}-{number}"
        place, session, before, problem = self.results / name, None, {}, None
        pages = set()
        try:
            place.mkdir()
            workspace = place / "workspace"
            shutil.copytree(HERE / "files" / job["files"], workspace)
            session = self.start(place)
            [project] = (place / "home/pages").iterdir()
            seen = [workspace / file for file in job.get("seen", [])]
            for file in job.get("seen_in_pages", []):
                seen.append(project / "files" / file)
                shutil.copyfile(HERE / "pages" / file, seen[-1])
            pages = {keep_as_seen(project, source) for source in seen}
            before = hashes(file for source in seen for file in source.parent.glob("*.*"))
            lines = sessions.ask(lambda: session.prompt(job["prompt"]))
            if sessions.end_of(lines) != "completed":
                problem = f"it ended with {sessions.end_of(lines)}"
        # Whatever goes wrong is in the results, and the other tries go on.
        except Exception as error:
            problem = f"{type(error).__name__}: {error}"
        lines = self.end(place, session)
        at = reminder_in(lines)
        first, after = (lines, []) if at is None else (lines[:at], lines[at:])
        # A change that is shown is that of a page the user knows. Of the others, any counts.
        wanted = pages if kind == "change" else None
        self.note(
            {
                "name": name,
                "kind": kind,
                "problem": problem,
                "changed": hashes(before) != before,
                "shown_first": shown_in(first, wanted),
                "reminded": at is not None,
                "shown_after": shown_in(after, wanted),
                "cost_after_usd": cost_of(after),
                "cost_usd": cost_of(lines),
            }
        )

    def end(self, place, session):
        """Closes `session`, when it started, and returns what its record holds."""
        lines = []
        if session:
            try:
                session.end()
            except OSError as error:
                print(f"{place.name}: Halter was gone before its end: {error}")
            lines = session.lines()
        with self.lock:
            if place in self.running:
                self.running.remove(place)
            self.spent += cost_of(lines)
        return lines

    def note(self, row):
        """Prints a line on a try and keeps it in results.json."""
        row["outcome"] = outcome(row)
        with self.lock:
            self.rows.append(row)
            text = json.dumps(sorted(self.rows, key=lambda row: row["name"]), indent=1)
            (self.results / "results.json").write_text(text + "\n")
            said = f"{row['outcome']}  {row['problem'] or ''}".rstrip()
            print(f"{row['name']:<14}${row['cost_usd']:.3f}  {said}", flush=True)


def counts(rows):
    """The plan's counts over `rows`, as lines to print."""
    told = [row for row in rows if row["reminded"]]
    said = []
    for kind, title in [("change", "Tries that change a page"), ("other", "Other tries")]:
        found = Counter(row["outcome"] for row in rows if row["kind"] == kind)
        said += [f"{title}: {found.total()}", *(f"  {n} {what}" for what, n in found.items())]
    after = sum(row["cost_after_usd"] for row in told)
    said.append(f"Cost of the replies after {len(told)} reminders: ${after:.3f}")
    if any(row["outcome"] == NEITHER for row in rows):
        said.append("THE RUN DOES NOT COUNT: a changed page was not shown, and no reminder came")
    return said


def main():
    """Runs every try and prints the counts."""
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    if not os.environ.get("DEEPSEEK_API_KEY"):
        raise SystemExit("DEEPSEEK_API_KEY is not set")
    if sessions.is_peak(datetime.now(UTC)):
        raise SystemExit("DeepSeek charges its peak prices now. They end at 04:00 and 10:00 UTC.")
    halter, results = shutil.which(sys.argv[1]), Path(sys.argv[2]).resolve()
    if halter is None:
        raise SystemExit(f"there is no program {sys.argv[1]}")
    results.mkdir(parents=True)
    plan = tomllib.loads((HERE / "jobs.toml").read_text())
    run = Run(os.path.abspath(halter), results)
    tries = [
        (kind, job, number)
        for number in range(1, plan["tries"] + 1)
        for kind in ["change", "other"]
        for job in plan[kind]
    ]
    with ThreadPoolExecutor(AT_A_TIME) as pool:
        made = [pool.submit(run.one_try, *one) for one in tries]
        try:
            for one in made:
                one.result()
        except KeyboardInterrupt:
            pool.shutdown(wait=False, cancel_futures=True)
            # Each Halter ends with the terminal that it runs in, which closes with this program.
            os._exit(130)
    print("\n".join(counts(run.rows)))
    print(f"${run.spent:.2f} in all. The records and the pages are in {results}")


if __name__ == "__main__":
    main()
