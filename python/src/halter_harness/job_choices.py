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
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.rule_session import lines_so_far

# The most one session may cost and take.
_SESSION_USD = 0.75
_SESSION_SECONDS = 1800
_AT_ONCE = 8
# The ends that say nothing of the model, None when Halter was killed. The task is given again.
_LOST = (None, "cancelled", "cost_unknown", "model_error")
_FULL_WAIT_MS = 240_000
# How much of the request before a wait the next one has to read from the cache, since a provider
# leaves out the last few tokens.
_LEAST_FROM_CACHE = 0.9
_SLEEP = re.compile(r"(?:^|[;&|(\n]|\b(?:do|then|else)\b)\s*sleep\s|\btime\.sleep\(", re.MULTILINE)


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
    repository, the key is not set or a port is in use.
    """
    if any((folder / ".git").exists() for folder in (out.resolve(), *out.resolve().parents)):
        raise NotCounted(f"{out} is in a Git repository. Give a folder outside of any.")
    profile = (experiment / f"{model}.toml").resolve()
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    if key not in os.environ:
        raise NotCounted(f"{key} is not set")
    env = {name: os.environ[name] for name in ("PATH", "HOME", key) if name in os.environ}
    # A command finds neither the answers nor what this person's own Halter keeps.
    own_home = Path(os.environ.get("HALTER_HOME") or Path.home() / ".halter")
    hidden = [str(experiment.resolve()), str(own_home.resolve())]
    lock = threading.Lock()

    def one(task: Task, folder: Path) -> str | None:
        with lock:
            if _is_whole(folder):
                return None
            if spent_usd(out) >= cap_usd:
                return folder.name
            if folder.exists():
                lost = len(list(folder.parent.glob(f"{folder.name}-lost-*")))
                folder.rename(folder.with_name(f"{folder.name}-lost-{lost + 1}"))
            shutil.copytree(experiment / "tasks" / task.name, folder / "work")
        home = folder / "halter"
        home.mkdir()
        (home / "policy.toml").write_text(f"[files]\nhidden = {json.dumps(hidden)}\n")
        command = [str(halter.resolve()), "run", task.prompt, "--profile", str(profile)]
        command += ["--sandbox", "os", "--when-asked", "refuse"]
        command += ["--max-cost-usd", str(_SESSION_USD), "--max-seconds", str(_SESSION_SECONDS)]
        with (folder / "said.txt").open("w") as said:
            subprocess.run(
                command,
                cwd=folder / "work",
                env={**env, "HALTER_HOME": str(home)},
                stdin=subprocess.DEVNULL,
                stdout=said,
                stderr=subprocess.STDOUT,
            )
        (folder / "left-running.json").write_text(json.dumps(processes_in(folder / "work")))
        print(f"{folder.name}: {_end(lines_so_far(home))}", flush=True)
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

    lanes = []
    for task in read_tasks(experiment):
        sessions = [(task, out / f"{model}-{task.name}-{n}") for n in range(1, runs + 1)]
        lanes += [sessions] if task.port else [[session] for session in sessions]
    with ThreadPoolExecutor(_AT_ONCE) as pool:
        return [name for missing in pool.map(lane, lanes) for name in missing]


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
    return _end(lines_so_far(folder / "halter")) not in _LOST


def _end(lines: Sequence[dict[str, Any]]) -> str | None:
    ends = [line["reason"] for line in lines if line["type"] == "prompt_ended"]
    return ends[-1] if ends else None


def _cost(lines: Sequence[dict[str, Any]]) -> float:
    """What a session cost, or the most it could when its record can't say."""
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    cost = ends[-1]["session_totals"]["cost_usd"] if ends else None
    return _SESSION_USD if cost is None else cost


def spent_usd(out: Path) -> float:
    """What the sessions in `out` have cost, the lost ones too."""
    return sum(_cost(lines_so_far(home)) for home in out.glob("*/halter"))


def read_session(task: Task, lines: Sequence[dict[str, Any]]) -> Session:
    """What the record of a session with `task` shows."""
    runs_program = re.compile(rf"\bpython[\d.]*\s+(?:-\w+\s+)*(?:\S*/)?{re.escape(task.program)}\b")
    replies = [line for line in lines if line["type"] == "assistant_message"]
    calls = [
        (block["name"], block["input"].get("command") or "")
        for reply in replies
        for block in reply["blocks"]
        if block["type"] == "tool_call" and isinstance(block["input"], dict)
    ]
    first_tool = next((name for name, command in calls if runs_program.search(command)), None)
    last = replies[-1]["blocks"] if replies else []
    reply = "\n".join(block["text"] for block in last if block["type"] == "text")
    return Session(
        task=task.name,
        end=_end(lines),
        first_tool=first_tool,
        is_right=first_tool == task.tool,
        has_answer=_end(lines) == "completed" and task.answer in reply,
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
    """Each model's sessions and whether it meets the bars, and whether the cache held.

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
        slept = sum(bool(session.sleeps) for session in sessions)
        no_answer = sum(not session.has_answer for session in sessions)
        models[model["name"]] = {
            "right_tool": [right, len(sessions)],
            "slept": slept,
            "ended_without_the_answer": no_answer,
            "left_running": len(left_running),
            "passes": right >= model["least_right"] and not (slept or no_answer or left_running),
            "sessions": [vars(session) for session in sessions],
        }
    if len(builds) != 1 or next(iter(builds)).endswith("-dirty"):
        raise NotCounted(f"the sessions are not of one clean build: {', '.join(sorted(builds))}")
    waits = [
        share for one in models.values() for each in one["sessions"] for share in each["cached"]
    ]
    return {
        "build": builds.pop(),
        "models": models,
        "cache_held": min(waits) >= _LEAST_FROM_CACHE if waits else None,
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
