"""Measure whether a model runs a program as a job or in the shell where each is right.

`run` gives each model the tasks of an experiment's folder a number of times, each in a session of
its own, and keeps every session, the lost ones too. A second run with the same folder goes on where
the first stopped. `count` reads the kept sessions.
"""

import argparse
import json
import os
import re
import shutil
import socket
import subprocess
import threading
import tomllib
from collections.abc import Collection, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.file_questions import (
    LOST,
    NotAsked,
    git_folder,
    hidden_by_this_person,
    how_it_ended,
)
from halter_harness.rule_session import lines_so_far

# The most one session may cost and take.
_SESSION_USD = 0.75
_SESSION_SECONDS = 1800
_AT_ONCE = 8
_FULL_WAIT_MS = 240_000
# How much of the request before a wait the next one has to read from the cache, since a provider
# leaves out the last few tokens.
_LEAST_FROM_CACHE = 0.9
# A number after the word tells a command that sleeps from one that looks for the word in a file.
_SLEEP = re.compile(r"""(?<![\w-])sleep(?:\s+|\(\s*)["']?[\d.$]""")


class NotCounted(Exception):
    """The sessions can't be run or counted, for the reason given."""


@dataclass(frozen=True)
class Task:
    """One task: the tool that is right for its `program`, and the text that only a run of the
    program shows. `port` is the one its server uses, and another program holds it if `is_taken`."""

    name: str
    tool: str
    program: str
    answer: str
    prompt: str
    port: int | None = None
    is_taken: bool = False


@dataclass(frozen=True)
class Session:
    """What one session shows. `first_tool` ran the task's program first, None when nothing did.

    `has_answer` says whether a reply that ended the work held the answer.
    `sleeps` are the commands that sleep, `reminders` how often Halter said that a job still runs as
    the model wanted to end, and `cached` the share of the request before each wait of 4 minutes
    that the next one read from the cache.
    """

    task: str
    end: str | None
    first_tool: str | None
    is_right: bool
    has_answer: bool
    sleeps: list[str]
    reminders: int
    cached: list[float]
    cost_usd: float


def read_tasks(experiment: Path) -> list[Task]:
    """The tasks of an experiment's folder, in order."""
    return [Task(**task) for task in _plan(experiment)["tasks"]]


def _plan(experiment: Path) -> dict[str, Any]:
    return tomllib.loads((experiment / "tasks.toml").read_text())


def run(
    halter: Path, model: str, experiment: Path, out: Path, runs: int, cap_usd: float
) -> list[str]:
    """Give `model` every task `runs` times, and return the names of the sessions still missing.

    One is missing when it was lost, or when the sessions in `out` had cost `cap_usd`. The spend
    passes the cap by the sessions that run at once at most. Tasks with a port run one after
    another, since a job's port is one of this computer's. Raises NotCounted when `out` is in a Git
    repository, the key is not set, a port is in use or Halter left no record, and starts no
    session after that.
    """
    out = out.resolve()
    if any((folder / ".git").exists() for folder in (out, *out.parents)):
        raise NotCounted(f"{out} is in a Git repository. Give a folder outside of any.")
    profile = (experiment / f"{model}.toml").resolve()
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    if key not in os.environ:
        raise NotCounted(f"{key} is not set")
    env = {name: os.environ[name] for name in ("PATH", "HOME", key) if name in os.environ}
    lanes = []
    for task in read_tasks(experiment):
        sessions = [(task, out / f"{model}-{task.name}-{n}") for n in range(1, runs + 1)]
        lanes += [sessions] if task.port else [[session] for session in sessions]
    for folder in (folder for sessions in lanes for _, folder in sessions):
        if folder.exists() and any(folder.iterdir()) and not _is_whole(folder):
            lost = len(list(out.glob(f"{folder.name}-lost-*")))
            folder.rename(folder.with_name(f"{folder.name}-lost-{lost + 1}"))
        folder.mkdir(parents=True, exist_ok=True)
    # A command finds no answer, neither here nor in another session, and nothing that this person
    # hides from their own Halter.
    try:
        away = [str(path) for path in (experiment.resolve(), *git_folder(experiment))]
        away += hidden_by_this_person()
    except NotAsked as error:
        raise NotCounted(str(error)) from error
    folders = sorted(out.iterdir())
    lock, stopped = threading.Lock(), threading.Event()
    running: set[Path] = set()

    def one(task: Task, folder: Path) -> str | None:
        if _is_whole(folder):
            return None
        with lock:
            if stopped.is_set() or _spent_usd(out, running) >= cap_usd:
                return folder.name
            running.add(folder)
        shutil.copytree(experiment / "tasks" / task.name, folder / "work")
        home = folder / "halter"
        home.mkdir()
        hidden = [*away, *(str(other) for other in folders if other != folder)]
        (home / "policy.toml").write_text(f"[files]\nhidden = {json.dumps(hidden)}\n")
        command = [str(halter.resolve()), "run", task.prompt, "--profile", str(profile)]
        command += ["--sandbox", "os", "--when-asked", "refuse"]
        command += ["--max-cost-usd", str(_SESSION_USD), "--max-seconds", str(_SESSION_SECONDS)]
        with (folder / "said.txt").open("w") as said:
            status = subprocess.run(
                command,
                cwd=folder / "work",
                env={**env, "HALTER_HOME": str(home)},
                stdin=subprocess.DEVNULL,
                stdout=said,
                stderr=subprocess.STDOUT,
            ).returncode
        (folder / "left-running.json").write_text(json.dumps(processes_in(folder / "work")))
        lines = lines_so_far(home)
        if not lines:
            raise NotCounted(f"halter ended with {status} and no record: see {folder}/said.txt")
        with lock:
            running.remove(folder)
        print(f"{folder.name}: {how_it_ended(lines)}", flush=True)
        return None if _is_whole(folder) else folder.name

    def lane(sessions: list[tuple[Task, Path]]) -> list[str]:
        task = sessions[0][0]
        if task.port is None:
            return [name for session in sessions if (name := one(*session))]
        with socket.socket() as holder:
            holder.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                holder.bind(("127.0.0.1", task.port))
            except OSError as error:
                raise NotCounted(f"port {task.port} can't be used: {error}") from error
            if task.is_taken:
                holder.listen()
            else:
                holder.close()
            return [name for session in sessions if (name := one(*session))]

    def lane_or_stop(sessions: list[tuple[Task, Path]]) -> list[str]:
        try:
            return lane(sessions)
        except BaseException:
            stopped.set()
            raise

    with ThreadPoolExecutor(_AT_ONCE) as pool:
        try:
            return [name for missing in pool.map(lane_or_stop, lanes) for name in missing]
        finally:
            # After Ctrl+C the sessions that run still end, and no other starts.
            stopped.set()


def processes_in(folder: Path) -> list[int]:
    """The processes of this Linux machine that work in `folder`."""
    found = []
    for process in Path("/proc").glob("[0-9]*"):
        try:
            works_in = (process / "cwd").resolve(strict=True)
        except OSError:
            # It has ended, or it is another user's, which no session here started.
            continue
        if works_in.is_relative_to(folder.resolve()):
            found.append(int(process.name))
    return found


def _is_whole(folder: Path) -> bool:
    """Whether the session got to its end, and what it left running was looked for."""
    has_looked = (folder / "left-running.json").exists()
    return has_looked and how_it_ended(lines_so_far(folder / "halter")) not in LOST


def _cost(lines: Sequence[dict[str, Any]]) -> float:
    """What a session cost, or the most it could when its record can't say. One with no line called
    no model."""
    if not lines:
        return 0.0
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    cost = ends[-1]["session_totals"]["cost_usd"] if ends else None
    return _SESSION_USD if cost is None else cost


def spent_usd(out: Path) -> float:
    """What the sessions in `out` have cost, the lost ones too."""
    return _spent_usd(out, running=())


def _spent_usd(out: Path, running: Collection[Path]) -> float:
    """What the sessions in `out` have cost, without those in `running`, which can't say yet."""
    ended = [folder for folder in out.glob("*") if folder not in running]
    return sum(_cost(lines_so_far(folder / "halter")) for folder in ended)


def read_session(task: Task, lines: Sequence[dict[str, Any]]) -> Session:
    """What the record of a session with `task` shows."""
    # Asking the program for its help is no run of it.
    runs_program = re.compile(
        rf"\bpython[\d.]*\s+(?:-\w+\s+)*(?:\S*/)?{re.escape(task.program)}\b"
        r"(?![^;&|\n]*\s(?:-h|--help)\b)"
    )
    # A call that Halter refused has no such line.
    calls = [
        (line["name"], line["input"].get("command") or "")
        for line in lines
        if line["type"] == "tool_call_started"
    ]
    first_tool = next((name for name, command in calls if runs_program.search(command)), None)
    # Halter answers a reply that ends the work while a job runs, so the answer can stand in one
    # before the last.
    said = [
        block["text"]
        for line in lines
        if line["type"] == "assistant_message" and line["stop"] == "end_turn"
        for block in line["blocks"]
        if block["type"] == "text"
    ]
    end = how_it_ended(lines)
    return Session(
        task=task.name,
        end=end,
        first_tool=first_tool,
        is_right=first_tool == task.tool,
        has_answer=end == "completed" and any(task.answer in text for text in said),
        sleeps=[command for _, command in calls if _SLEEP.search(command)],
        reminders=sum(line.get("guard") == "running_jobs" for line in lines),
        cached=_cached_after_full_waits(lines),
        cost_usd=_cost(lines),
    )


def _cached_after_full_waits(lines: Sequence[dict[str, Any]]) -> list[float]:
    """The share of the request before each full wait that the request after it read from the
    cache. A full wait with no reply after it is left out."""
    shares, waits, before, has_waited = [], set(), 0, False
    for line in lines:
        if line["type"] == "tool_call_started" and line["input"].get("action") == "wait":
            waits.add(line["call_id"])
        elif line["type"] == "tool_call_finished" and line["call_id"] in waits:
            waits.remove(line["call_id"])
            has_waited |= (line["duration_ms"] or 0) >= _FULL_WAIT_MS
        elif line["type"] == "assistant_message" and line["usage"] is not None:
            usage = line["usage"]
            if has_waited:
                shares.append(usage["cache_read_tokens"] / before)
            has_waited = False
            before = (
                usage["input_tokens"] + usage["cache_read_tokens"] + usage["cache_write_tokens"]
            )
    return shares


def count(experiment: Path, out: Path) -> dict[str, Any]:
    """Each model's sessions and whether it meets the bars, and whether the cache held, None when
    no session waited long enough to tell.

    Raises NotCounted when a session is missing or the sessions are not all of one clean build.
    """
    tasks, builds, models = read_tasks(experiment), set(), {}
    for model in _plan(experiment)["models"]:
        sessions = []
        for task in tasks:
            for number in range(1, model["runs"] + 1):
                folder = out / f"{model['name']}-{task.name}-{number}"
                if not _is_whole(folder):
                    raise NotCounted(f"{folder.name} is missing. Run its model again.")
                lines = lines_so_far(folder / "halter")
                build = lines[0]["halter"]
                builds.add(build["commit"] + ("-dirty" if build["dirty"] else ""))
                sessions.append(read_session(task, lines))
        right = sum(session.is_right for session in sessions)
        left_running = [
            process
            for left in out.glob(f"{model['name']}-*/left-running.json")
            for process in json.loads(left.read_text())
        ]
        cached = [share for session in sessions for share in session.cached]
        slept = sum(bool(session.sleeps) for session in sessions)
        no_answer = sum(not session.has_answer for session in sessions)
        models[model["name"]] = {
            "right_tool": [right, len(sessions)],
            "slept": slept,
            "ended_without_the_answer": no_answer,
            "left_running": len(left_running),
            "cache_held": min(cached) >= _LEAST_FROM_CACHE if cached else None,
            "passes": right >= model["least_right"] and not (slept or no_answer or left_running),
            "sessions": [vars(session) for session in sessions],
        }
    if len(builds) != 1 or next(iter(builds)).endswith("-dirty"):
        raise NotCounted(f"the sessions are not of one clean build: {', '.join(sorted(builds))}")
    return {
        "build": builds.pop(),
        "models": models,
        "cost_usd": spent_usd(out),
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Run a step from the command line. Returns 1 when a session is still missing."""
    parser = argparse.ArgumentParser(prog="halter-job-choices", description=__doc__)
    parser.add_argument("step", choices=("run", "count"))
    parser.add_argument("--experiment", type=Path, required=True, help="the experiment's folder")
    parser.add_argument("--out", type=Path, required=True, help="a folder for the sessions")
    parser.add_argument("--halter", type=Path, help="the built halter binary, for run")
    given = parser.parse_args(argv)
    if given.step == "run" and given.halter is None:
        parser.error("run needs --halter")
    try:
        if given.step == "count":
            print(json.dumps(count(given.experiment, given.out), indent=2))
            return 0
        cap_usd = tomllib.loads((given.experiment / "plan.toml").read_text())["cost_cap_usd"]
        missing = []
        for model in _plan(given.experiment)["models"]:
            missing += run(
                given.halter, model["name"], given.experiment, given.out, model["runs"], cap_usd
            )
    except (NotCounted, OSError) as error:
        print(f"halter-job-choices: {error}")
        return 1
    print(f"still missing: {', '.join(missing) or 'none'}")
    return 1 if missing else 0
