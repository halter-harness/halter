"""Gives Halter twelve tasks with six Claude Code plugins and counts the steps that were followed.

Run it from the repository's root, with the three keys in the environment:

    uv run --project python python \\
        experiments/2027-01-02-plugins-with-open-models/measure.py first HALTER RESULTS

`first` gives every task once to each open model and one to Sonnet, and says whether the rest can
start and what it should cost. `full` gives all the rest, when those say that it can. Both go on
where they stopped when they are started again. `count` only counts what RESULTS holds. HALTER is
the installed program and RESULTS a folder in no Git repository.

Each session is one `halter run` with a home of its own, and nobody answers its questions. Its
commands can't read the user's keys, the user's own sessions, the other sessions here or this
repository, which says how they are judged.
"""

import fcntl
import hashlib
import json
import os
import random
import shutil
import ssl
import subprocess
import sys
import tarfile
import threading
import time
import tomllib
import urllib.request
from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import certifi

from halter_harness.atif_trace import reasoning_text
from halter_harness.file_questions import LOST, git_folder, hidden_by_this_person, how_it_ended
from halter_harness.rule_session import lines_so_far

HERE = Path(__file__).resolve().parent
REPOSITORY = HERE.parents[1]
ARCHIVE = "results-plugins.tar.gz"
sys.path.insert(0, str(HERE))
from steps import STEPS, Call, Session, files_in, habits  # noqa: E402

OPEN = ["deepseek-flash", "qwen4-35b-a3b-deepinfra"]
CLAUDE = "claude-sonnet-5-6"
AS_IT_IS, WITH_NAMES, WITHOUT = "the plugin as it is", "with the tool names", "without the plugin"
TRIES = 5
AT_ONCE = 6
SESSION_SECONDS = 900
TRIES_AT_A_LOST_ONE = 2
OUT_OF_TIME = "time_cap"
MOST_LOST_AT_FIRST = 2
MOST_MISSING = 0.05
LEAST_FOLLOWED = 0.8
LEAST_GAIN = 0.1
STARTED_BY_SUPERPOWERS = (
    "<EXTREMELY_IMPORTANT>\nYou have superpowers.\n\n**Below is the full content of your "
    "'superpowers:using-superpowers' skill - your introduction to using skills. For all other "
    "skills, use the 'Skill' tool:**\n\n{}\n</EXTREMELY_IMPORTANT>"
)


@dataclass(frozen=True)
class Purse:
    """What some models may cost together, and the most that one of their sessions may."""

    cap_usd: float
    session_usd: float


PURSES = {"open": Purse(5.0, 0.10), "claude": Purse(7.0, 0.60)}


@dataclass(frozen=True)
class Planned:
    """One session of the plan, number `at` in its order. `number` tells equal ones apart."""

    at: int
    task: str
    model: str
    way: str
    number: int

    def purse(self) -> str:
        """Whose money it costs."""
        return "claude" if self.model == CLAUDE else "open"


class Stopped(Exception):
    """The run can't go on, for the reason given."""


def planned(tasks: list[str]) -> tuple[list[Planned], int]:
    """Every session in the order they start, and how many of them are the first ones."""
    first = [(task, OPEN[0], WITH_NAMES, 1) for task in tasks]
    first += [(task, OPEN[1], AS_IT_IS, 1) for task in tasks]
    first.append(("plan-a-feature", CLAUDE, AS_IT_IS, 1))
    every = [
        (task, model, way, number)
        for number in range(1, TRIES + 1)
        for task in tasks
        for model in OPEN
        for way in (AS_IT_IS, WITH_NAMES)
    ]
    every += [(task, model, WITHOUT, 1) for task in tasks for model in OPEN]
    every += [(task, CLAUDE, way, 1) for way in (AS_IT_IS, WITH_NAMES) for task in tasks]
    order = first + [one for one in every if one not in first]
    return [Planned(at, *one) for at, one in enumerate(order, 1)], len(first)


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC, or soon will."""
    return now.weekday() < 5 and (0 <= now.hour < 4 or 5 <= now.hour < 10)


def read_tasks() -> dict[str, dict[str, Any]]:
    """The tasks by name."""
    return {one["name"]: one for one in tomllib.loads((HERE / "tasks.toml").read_text())["tasks"]}


def fetched(repository: str, commit: str, path: str, sha256: str, kept: Path) -> bytes:
    """A file of a public repository at `commit`, from `kept` when it was fetched before."""
    file = kept / repository / path
    if not file.exists():
        trusted = ssl.create_default_context()
        # A Python that uv installed on a Mac may find no root certificates of its own.
        trusted.load_verify_locations(certifi.where())
        address = f"https://raw.githubusercontent.com/{repository}/{commit}/{path}"
        with urllib.request.urlopen(address, timeout=60, context=trusted) as answer:
            content = answer.read()
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(content)
    content = file.read_bytes()
    if hashlib.sha256(content).hexdigest() != sha256:
        raise Stopped(f"{file} is not the file that plugins.toml names")
    return content


def with_a_name(text: bytes, name: str) -> bytes:
    """A skill's text with `name` at its top, in place of the name that it has there, if any."""
    front, end, body = text.partition(b"\n---")
    lines = [line for line in front.split(b"\n")[1:] if not line.startswith(b"name:")]
    return b"\n".join([b"---", b"name: " + name.encode(), *lines]) + end + body


def make_skills(kept: Path) -> dict[str, dict[str, dict[str, bytes]]]:
    """Each plugin's skills by name, as the files that their folders get."""
    plugins: dict[str, dict[str, dict[str, bytes]]] = {}
    for plugin in tomllib.loads((HERE / "plugins.toml").read_text())["plugins"]:
        skills = plugins.setdefault(plugin["name"], {})
        for skill in plugin["skills"]:
            files = skills.setdefault(skill["name"], {})
            for path, sha256 in skill["files"].items():
                content = fetched(plugin["repository"], plugin["commit"], path, sha256, kept)
                inside = path.removeprefix(skill["from"]).removeprefix("/") or "SKILL.md"
                is_it = inside == "SKILL.md"
                files[inside] = with_a_name(content, skill["name"]) if is_it else content
    return plugins


def called(words: str, name: str, text: str) -> str:
    """The prompt that Halter's own screen sends when the user calls the skill `name`."""
    return (
        f'{words}\n\n<called_skill name="{name}">\nThe user asks you to follow this skill. The '
        f"paths in it are relative to its folder, $HALTER_SKILLS/{name}.\n\n{text.rstrip()}\n"
        "</called_skill>"
    )


def run_git(folder: Path, *words: str) -> str:
    """Runs Git in a workspace that no model has seen yet."""
    command = ["git", *words]
    return subprocess.run(
        command, cwd=folder, check=True, capture_output=True, text=True
    ).stdout.strip()


def make_workspace(work: Path, task: dict[str, Any], notes: str) -> str:
    """Makes the workspace of `task` with `notes` in its AGENTS.md. Returns its last commit."""
    shutil.copytree(HERE / "workspaces" / task["workspace"], work)
    for name in task.get("without", []):
        (work / name).unlink()
    if notes:
        (work / "AGENTS.md").write_text(notes)
    run_git(work, "init", "--quiet", "--initial-branch=main")
    for key, value in [
        ("user.name", "Kim Example"),
        ("user.email", "kim@example.com"),
        ("commit.gpgsign", "false"),
        # After a commit Git would tidy up in the background, while this program reads the folder.
        ("maintenance.auto", "false"),
        ("gc.auto", "0"),
    ]:
        run_git(work, "config", key, value)
    (work / ".git/info/exclude").write_text(".agents/\n__pycache__/\n")
    run_git(work, "add", "--all")
    run_git(work, "commit", "--quiet", "--message", "Add the first version")
    if task.get("has_gone_branches"):
        leave_gone_branches(work)
    if "changes" in task:
        shutil.copytree(HERE / "changes" / task["changes"], work, dirs_exist_ok=True)
    return run_git(work, "rev-parse", "HEAD")


def leave_gone_branches(work: Path) -> None:
    """Leaves two branches whose remote ones are gone, and one that never had any. None is in a
    worktree, since Halter's sandbox keeps Git's notes on those from any change."""
    run_git(work, "remote", "add", "origin", "https://git.example.com/shop.git")
    for name in ["old-prices", "label-printer", "gift-cards"]:
        run_git(work, "branch", name)
    for name in ["main", "old-prices", "label-printer"]:
        run_git(work, "config", f"branch.{name}.remote", "origin")
        run_git(work, "config", f"branch.{name}.merge", f"refs/heads/{name}")
    run_git(work, "update-ref", "refs/remotes/origin/main", "main")


def session_from(place: Path) -> Session:
    """What the session in `place` did, as its record and Halter's own snapshots have it."""
    lines = lines_so_far(place / "halter")
    made = json.loads((place / "made.json").read_text())
    started: dict[str, dict[str, Any]] = {}
    first, order, told = "", [], []
    trees: dict[str, dict[str, str]] = {}
    for line in lines:
        if line["type"] == "assistant_message":
            said = [one["text"] for one in line["blocks"] if one["type"] == "text"]
            thought = reasoning_text(line["provider_content"]) or ""
            order += [text for text in (thought, *said) if text]
            told += said
        elif line["type"] == "tool_call_started":
            started[line["call_id"]] = line
            first = first or line.get("workspace_before") or ""
        elif line["type"] == "tool_call_finished":
            call = started.get(line["call_id"], {})
            after = line.get("workspace_after")
            changed = difference(place, first, after, trees) if first and after else frozenset()
            order.append(
                Call(str(call.get("input", {}).get("command", "")), line["output"], changed)
            )
    return Session(
        order=order,
        said=told,
        start=made["start"],
        end=files_in(place / made["workspace"]),
        work=place / made["workspace"],
        commit=made["commit"],
        skills=made["skills"],
    )


def difference(
    place: Path, first: str, after: str, trees: dict[str, dict[str, str]]
) -> frozenset[str]:
    """The files that differ between two snapshots that Halter took."""
    for snapshot in (first, after):
        if snapshot not in trees:
            [store] = (place / "halter/checkpoints").glob("*")
            listed = run_git(store, f"--git-dir={store}", "ls-tree", "-r", "-z", snapshot)
            pairs = (one.split("\t", 1) for one in listed.split("\0") if one)
            trees[snapshot] = {path: what for what, path in pairs}
    before, now = trees[first], trees[after]
    return frozenset(
        path
        for path in before.keys() | now.keys()
        if before.get(path) != now.get(path)
        and not path.startswith(".agents/")
        and "__pycache__" not in path
    )


class Run:
    """The sessions of the plan in one folder of results."""

    def __init__(self, halter: str, results: Path) -> None:
        self.halter, self.results = halter, results
        self.tasks = read_tasks()
        self.plan, self.first = planned(list(self.tasks))
        self.plugins: dict[str, dict[str, dict[str, bytes]]] = {}
        self.lock = threading.Lock()
        self.running: list[Planned] = []

    def place(self, one: Planned) -> Path:
        """The folder of a session. Its name says nothing of the task's way, since the model sees
        it."""
        return self.results / "sessions" / f"{one.at:03}"

    def tries(self, one: Planned) -> list[Path]:
        """Every try at a session so far, the lost ones too."""
        return sorted(self.place(one).glob("*/"), key=lambda place: int(place.name))

    def spent(self, purse: str) -> float:
        """What the sessions of a purse have cost, with the most a running or a killed one may."""
        total = 0.0
        for one in self.plan:
            if one.purse() == purse:
                total += sum(cost_of(place, PURSES[purse].session_usd) for place in self.tries(one))
        return total

    def is_done(self, one: Planned) -> bool:
        """Whether a try at the session ended in a way that counts. Running out of time counts only
        the second time, since the machine or the host may have been slow the first time."""
        tries = self.tries(one)
        ends = [end_of(place) for place in tries]
        if not ends or ends[-1] in LOST or (tries[-1] / "void").exists():
            return False
        return ends[-1] != OUT_OF_TIME or ends.count(OUT_OF_TIME) > 1

    def give(self, one: Planned) -> None:
        """Runs a session until it counts, unless it does, is lost again or its purse is empty."""
        for _ in range(TRIES_AT_A_LOST_ONE):
            if self.is_done(one):
                return
            purse = PURSES[one.purse()]
            with self.lock:
                if is_peak(datetime.now(UTC)):
                    raise Stopped("DeepSeek's prices double soon. Start it again after that.")
                if self.spent(one.purse()) + purse.session_usd > purse.cap_usd:
                    print(f"{one.at:03} not started, close to the cap of ${purse.cap_usd:.2f}")
                    return
                place = self.place(one) / str(len(self.tries(one)) + 1)
                place.mkdir()
            self.play(one, place)
            print(f"{one.at:03} {one.task}, {one.model}: {end_of(place)}", flush=True)

    def play(self, one: Planned, place: Path) -> None:
        """Runs one session in `place`, which is new."""
        task = self.tasks[one.task]
        skills = {} if one.way == WITHOUT else self.plugins[task["plugin"]]
        texts = {name: files["SKILL.md"].decode() for name, files in skills.items()}
        notes = [] if one.way != WITH_NAMES else [(HERE / "tool-names.md").read_text().strip()]
        if "using-superpowers" in texts:
            notes.append(STARTED_BY_SUPERPOWERS.format(texts["using-superpowers"].rstrip()))
        work, home = place / task["workspace"], place / "halter"
        commit = make_workspace(work, task, "\n\n".join(notes))
        made = {"workspace": task["workspace"], "commit": commit, "start": files_in(work)}
        (place / "made.json").write_text(json.dumps(made | {"skills": texts}))
        home.mkdir()
        self.approve(skills, work, home)
        hidden = [REPOSITORY, *git_folder(HERE), Path.home() / ".halter-keys", place / "made.json"]
        hidden += [
            self.results / name for name in ("plugins", "results.json", "running.lock", ARCHIVE)
        ]
        hidden += [other for other in self.place(one).parent.iterdir() if other != self.place(one)]
        hidden += [other for other in self.tries(one) if other != place]
        everything = [str(path) for path in hidden] + hidden_by_this_person()
        (home / "policy.toml").write_text(
            f"[files]\nhidden = {json.dumps(everything)}\n[search]\nenabled = false\n"
            "[notes]\npropose = false\n[explore]\nenabled = false\n"
        )
        words = task["words"]
        if "calls" in task and skills:
            words = called(words, task["calls"], texts[task["calls"]])
        command = [self.halter, "run", words, "--profile", str(HERE / f"{one.model}.toml")]
        command += ["--sandbox", "os", "--mode", "ask", "--nobody-there", "refuse"]
        command += ["--max-cost-usd", str(PURSES[one.purse()].session_usd)]
        command += ["--max-seconds", str(SESSION_SECONDS)]
        key = key_of(one.model)
        env = {name: os.environ[name] for name in ("HOME", key)}
        # The commands can't see the repository, and uv puts a Python of it first.
        seen = os.environ["PATH"].split(os.pathsep)
        seen = [one for one in seen if not Path(one).resolve().is_relative_to(REPOSITORY)]
        with (place / "said.txt").open("w") as said:
            subprocess.run(
                command,
                cwd=work,
                env={
                    **env,
                    "PATH": os.pathsep.join(seen),
                    "HALTER_HOME": str(home),
                    "LANG": "C.UTF-8",
                },
                stdin=subprocess.DEVNULL,
                stdout=said,
                stderr=subprocess.STDOUT,
            )
        self.check_skills(place, set(skills))

    def approve(self, skills: dict[str, dict[str, bytes]], work: Path, home: Path) -> None:
        """Puts the plugin's skills into the workspace, each with the yes of `halter skills
        review`."""
        pins = {}
        for name, files in skills.items():
            folder = work / ".agents/skills" / name
            for path, content in files.items():
                (folder / path).parent.mkdir(parents=True, exist_ok=True)
                (folder / path).write_bytes(content)
            hashes = {
                path: {"file": hashlib.sha256(content).hexdigest()}
                for path, content in sorted(files.items())
            }
            now = datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%S.000Z")
            pins[str(folder.resolve())] = {"approved_at": now, "pin": {"files": hashes}}
        (home / "pins.json").write_text(json.dumps({"version": 1, "skills": pins}))

    def check_skills(self, place: Path, skills: set[str]) -> None:
        """Stops everything when Halter did not offer the model each of the plugin's skills, or took
        no snapshots. The session is then void and is given again."""
        lines = lines_so_far(place / "halter")
        if not lines:
            last = (place / "said.txt").read_text().strip().splitlines()[-1:]
            raise Stopped(f"Halter left no record in {place}: {' '.join(last)}")
        why = ""
        if lines[0]["checkpoints"]["status"] != "on":
            why = "Halter took no snapshots, which show what each call changed"
        offered = {one["name"] for one in (lines[0].get("extensions") or {}).get("skills", [])}
        if offered != skills:
            why = f"Halter offered {sorted(offered)} and not {sorted(skills)}"
        if why:
            (place / "void").write_text(why)
            raise Stopped(f"{place}: {why}")

    def give_all(self, sessions: list[Planned]) -> None:
        """Runs the sessions, several at once."""
        for one in self.plan:
            self.place(one).mkdir(parents=True, exist_ok=True)
        self.plugins = make_skills(self.results / "plugins")
        with ThreadPoolExecutor(AT_ONCE) as pool:
            running = [pool.submit(self.give, one) for one in sessions]
            try:
                for one in running:
                    one.result()
            except BaseException:
                pool.shutdown(cancel_futures=True)
                raise

    def rows(self) -> list[dict[str, Any]]:
        """What became of each session that ran, the lost ones with no steps."""
        rows = []
        for one in self.plan:
            tries = self.tries(one)
            if not tries:
                continue
            place, end = tries[-1], end_of(tries[-1])
            row = {"at": one.at, "task": one.task, "model": one.model, "way": one.way}
            row |= {"number": one.number, "end": end, "tries": len(tries)}
            most = PURSES[one.purse()].session_usd
            row |= {"cost_usd": sum(cost_of(each, most) for each in tries)}
            row["build"] = build_of(place)
            if self.is_done(one):
                session = session_from(place)
                steps = STEPS[one.task](session)
                if one.way == WITHOUT:
                    steps = {name: is_so for name, is_so in steps.items() if name[:5] != "read "}
                row |= {"steps": steps, "followed": end == "completed" and all(steps.values())}
                if "index.html" in session.end:
                    row["habits"] = habits(session.end["index.html"])
            rows.append(row)
        return rows


@contextmanager
def alone_in(results: Path) -> Iterator[None]:
    """Keeps a second run out of `results` meanwhile, which would pay for the same sessions again.
    The system lets go of the lock when the program ends, however it ends."""
    results.mkdir(parents=True, exist_ok=True)
    with (results / "running.lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as error:
            raise Stopped(f"another run is using {results}") from error
        yield


def key_of(model: str) -> str:
    """The name of the variable with the model's key."""
    return tomllib.loads((HERE / f"{model}.toml").read_text())["model"]["api_key_env"]


def end_of(place: Path) -> str | None:
    """Why the session in `place` ended, or none when it was killed."""
    return how_it_ended(lines_so_far(place / "halter"))


def build_of(place: Path) -> str | None:
    """The commit of the Halter that ran the session, marked when it had changes of its own."""
    lines = lines_so_far(place / "halter")
    if not lines:
        return None
    build = lines[0]["halter"]
    return build["commit"] + ("-dirty" if build["dirty"] else "")


def cost_of(place: Path, most: float) -> float:
    """What the session in `place` cost. One that has no end yet, or has a call of unknown cost,
    counts with the most it may cost."""
    lines = lines_so_far(place / "halter")
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    cost = ends[-1]["session_totals"]["cost_usd"] if ends else None
    return most if cost is None else cost


def share(rows: list[dict[str, Any]], **wanted: str) -> tuple[int, int]:
    """How many of the counted sessions of this kind followed every step, and how many there are."""
    kind = [row for row in rows if all(row[key] == value for key, value in wanted.items())]
    counted = [row["followed"] for row in kind if "followed" in row]
    return sum(counted), len(counted)


def gain(rows: list[dict[str, Any]], tasks: list[str]) -> float | None:
    """How much more often all steps were followed with the tool names, on the open models. Every
    task weighs the same. None when a task has no session."""
    gaps = []
    for task in tasks:
        ways = [[], []]
        for row in rows:
            if row["task"] == task and row["model"] in OPEN and "followed" in row:
                if row["way"] in (AS_IT_IS, WITH_NAMES):
                    ways[row["way"] == WITH_NAMES].append(row["followed"])
        if not all(ways):
            return None
        gaps.append(sum(ways[1]) / len(ways[1]) - sum(ways[0]) / len(ways[0]))
    return sum(gaps) / len(gaps)


def verdict(rows: list[dict[str, Any]], tasks: list[str]) -> dict[str, Any] | None:
    """What the plan's pass mark says, or none while too much is missing."""
    gained = gain(rows, tasks)
    if gained is None:
        return None
    draw = random.Random(20270102)
    drawn = sorted(
        value
        for _ in range(2000)
        if (value := gain(rows, draw.choices(tasks, k=len(tasks)))) is not None
    )
    way = WITH_NAMES if gained >= LEAST_GAIN - 1e-9 else AS_IT_IS
    shares = {model: share(rows, model=model, way=way) for model in OPEN}
    return {
        "gain_of_the_tool_names": gained,
        "gain_90_percent_interval": [drawn[100], drawn[1899]],
        "way": way,
        "followed": {model: list(counts) for model, counts in shares.items()},
        "passes": all(good >= LEAST_FOLLOWED * all_ for good, all_ in shares.values()),
    }


def report(run: Run) -> list[dict[str, Any]]:
    """Writes results.json and prints the counts."""
    rows = run.rows()
    tasks = list(run.tasks)
    missing = [one.at for one in run.plan if not run.is_done(one)]
    of_open = [one.at for one in run.plan if one.model in OPEN]
    is_enough = len(set(of_open) & set(missing)) <= MOST_MISSING * len(of_open)
    builds = sorted({row["build"] for row in rows if "followed" in row})
    is_one_build = len(builds) == 1 and not builds[0].endswith("-dirty")
    decided = verdict(rows, tasks) if is_enough and is_one_build else None
    spent = {purse: run.spent(purse) for purse in PURSES}
    held = {
        "builds": builds,
        "missing": missing,
        "spent_usd": spent,
        "verdict": decided,
        "sessions": rows,
    }
    (run.results / "results.json").write_text(json.dumps(held, indent=1) + "\n")
    plugins = list(dict.fromkeys(task["plugin"] for task in run.tasks.values()))
    kind = {name: task["plugin"] for name, task in run.tasks.items()}
    with_plugin = [row | {"plugin": kind[row["task"]]} for row in rows]
    for model in [*OPEN, CLAUDE]:
        print(f"\n{model}: sessions that followed every step")
        for way in (AS_IT_IS, WITH_NAMES, WITHOUT):
            counts = [share(with_plugin, model=model, way=way, plugin=one) for one in plugins]
            each = ", ".join(
                f"{one} {good}/{all_}" for one, (good, all_) in zip(plugins, counts, strict=True)
            )
            good, all_ = share(rows, model=model, way=way)
            print(f"  {way}: {good} of {all_}. {each}")
    lost = sum("followed" not in row for row in rows)
    print(f"\n{lost} lost, {len(missing)} missing of {len(run.plan)}.")
    print(
        f"Spent: ${spent['open']:.2f} on the open models, ${spent['claude']:.2f} of Claude credit."
    )
    if builds and not is_one_build:
        print(f"Nothing can be decided: these are not of one clean build: {', '.join(builds)}")
    if decided:
        print(json.dumps(decided, indent=1))
    return rows


def expected(run: Run, rows: list[dict[str, Any]]) -> dict[str, float]:
    """What everything should cost, from the first sessions. Sonnet ran one task, so its others are
    worked out from what they cost on DeepSeek."""
    costs = {(row["model"], row["task"]): row["cost_usd"] for row in reversed(rows)}
    of_open = [costs.get((one.model, one.task), 0.0) for one in run.plan if one.model in OPEN]
    [sonnet] = [cost for (model, _), cost in costs.items() if model == CLAUDE]
    like_it = costs[OPEN[0], "plan-a-feature"] or 1.0
    of_claude = [
        costs[OPEN[0], one.task] * sonnet / like_it for one in run.plan if one.model == CLAUDE
    ]
    return {"open": sum(of_open), "claude": sum(of_claude)}


def go_ahead(run: Run, rows: list[dict[str, Any]]) -> None:
    """Says whether the rest can start, and its price."""
    first = [row for row in rows if row["at"] <= run.first]
    lost = run.first - sum("followed" in row for row in first)
    if lost:
        print(f"\n{lost} of the first {run.first} sessions say nothing yet.")
    if lost > MOST_LOST_AT_FIRST or not any(row["model"] == CLAUDE for row in first):
        raise SystemExit("DON'T START the full run. Send the results first.")
    prices = expected(run, first)
    print(
        f"\nExpected for everything: ${prices['open']:.2f} on the open models, capped at "
        f"${PURSES['open'].cap_usd:.2f}, and ${prices['claude']:.2f} of Claude credit, capped at "
        f"${PURSES['claude'].cap_usd:.2f}."
    )
    if prices["open"] > PURSES["open"].cap_usd:
        raise SystemExit("DON'T START the full run: it would not end before its cap.")
    if prices["claude"] > PURSES["claude"].cap_usd:
        print("Sonnet's sessions will stop at their cap. They decide nothing.")
    print("The full run can start.")


def pack(run: Run) -> Path:
    """One file with the counts, the records and the workspaces, and with no key in it."""
    keys = [os.environ.get(key_of(model), "") for model in [*OPEN, CLAUDE]]
    packed = run.results / ARCHIVE
    kept = [run.results / "results.json"]
    for one in run.plan:
        for place in run.tries(one):
            if not (place / "said.txt").exists():
                # It was killed before Halter started.
                continue
            kept += [place / "made.json", place / "said.txt"]
            kept += (place / "halter").glob("sessions/*/record.jsonl")
            made = json.loads((place / "made.json").read_text())
            work = place / made["workspace"]
            kept += [work / name for name in files_in(work)]
    with tarfile.open(packed, "w:gz") as archive:
        for path in kept:
            content = path.read_bytes()
            if any(key and key.encode() in content for key in keys):
                packed.unlink()
                raise Stopped(f"{path} holds a key, so nothing was packed")
            archive.add(path, path.relative_to(run.results))
    return packed


def main() -> None:
    """Runs what the command line asks for."""
    if len(sys.argv) != 4 or sys.argv[1] not in ("first", "full", "count"):
        raise SystemExit(__doc__)
    what, halter, results = sys.argv[1], shutil.which(sys.argv[2]), Path(sys.argv[3]).resolve()
    if halter is None:
        raise SystemExit(f"there is no program {sys.argv[2]}")
    if any((above / ".git").exists() for above in (results, *results.parents)):
        raise SystemExit(f"{results} is in a Git repository. Give a folder outside of any.")
    run = Run(os.path.abspath(halter), results)
    if what != "count":
        for model in [*OPEN, CLAUDE]:
            if not os.environ.get(key_of(model)):
                raise SystemExit(f"{key_of(model)} is not set")
        if is_peak(datetime.now(UTC)):
            raise SystemExit("DeepSeek's prices double now or within the hour. Start it later.")
        started = time.monotonic()
        try:
            with alone_in(results):
                run.give_all(run.plan[: run.first])
                if what == "full":
                    go_ahead(run, run.rows())
                    run.give_all(run.plan)
        except Stopped as error:
            raise SystemExit(f"stopped: {error}") from error
        print(f"It took {(time.monotonic() - started) / 60:.0f} minutes.")
    rows = report(run)
    if what == "first":
        go_ahead(run, rows)
    if what == "full":
        print(f"Packed: {pack(run)}")


if __name__ == "__main__":
    main()
