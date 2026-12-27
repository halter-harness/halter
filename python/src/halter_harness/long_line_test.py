"""Ask the questions about files with very long lines of two builds of Halter, and compare them.

`run` makes the folders and asks each question at Halter's own screen a number of times with each
build, each in a session of its own. It keeps every session, the lost ones too, and a second run
with the same folder goes on where the first stopped. `count` reads the kept sessions and says
whether shortening long lines first passes.
"""

import argparse
import json
import os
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
from halter_harness.long_line_folders import GROUPS, MadeFolder, digest, made_folders
from halter_harness.rule_session import Prompt, SessionLost, lines_so_far, play
from halter_harness.written_answers import is_right_as_a_set

# The build that cuts only the middle of an output, and the one that shortens long lines first.
BUILDS = ("today", "shortened")
TRIES = 4
# Shortening passes when it gives this many more right answers in the first two groups together,
# and at most this many fewer in the third.
FEWEST_MORE = 10
MOST_FEWER = 3
# The most one session may cost and take. One that costs the most counts as a wrong answer.
SESSION_USD = 0.25
_SESSION_SECONDS = 900
_AT_ONCE = 4
# A session that ran out of time says how busy the machine or the provider was, so it is lost too.
_SAYS_NOTHING = (*LOST, "time_cap")


@dataclass(frozen=True)
class Session:
    """One try at a folder's question with a build. Its name does not say which group or build it
    is, since the model sees the name of the folder it works in."""

    made: MadeFolder
    build: str
    name: str


def sessions() -> list[Session]:
    """All the sessions, the builds taking turns so that both meet the same busy hours."""
    return [
        Session(made, build, f"{number:02}-{'ab'[BUILDS.index(build)]}-{attempt}")
        for attempt in range(1, TRIES + 1)
        for number, made in enumerate(made_folders(), start=1)
        for build in BUILDS
    ]


def _check_folders(experiment: Path) -> None:
    """Raises NotAsked when the folders are not the ones that the plan names."""
    pins = [one["pin"] for one in _plan(experiment)["inputs"] if one["name"] == "folders"]
    if not any(digest(made_folders()) in pin for pin in pins):
        raise NotAsked("the folders are not the ones that the plan names")


def _plan(experiment: Path) -> dict[str, Any]:
    return tomllib.loads((experiment / "plan.toml").read_text())


def _version(halter: Path) -> str:
    """What the binary says of its build. Raises NotAsked when it can't be started or was built
    from uncommitted changes."""
    try:
        asked = subprocess.run([str(halter), "--version"], capture_output=True, text=True)
    except OSError as error:
        raise NotAsked(f"{halter} can't be started: {error}") from error
    said = asked.stdout.strip()
    if "(commit " not in said or "dirty" in said:
        raise NotAsked(f"{halter} is not a clean build of a commit: {said}")
    return said


def _check_kept(versions: dict[str, str], out: Path) -> None:
    """Raises NotAsked when `out` holds a session of another build than those that `versions` are
    of, since the sessions of a mix can't be counted and would cost money for nothing."""
    for session in sessions():
        folder = out / "sessions" / session.name
        if not _is_whole(folder):
            continue
        commit = lines_so_far(folder / "halter")[0]["halter"]["commit"]
        if commit not in versions[session.build]:
            raise NotAsked(
                f"{session.name} was asked of the build of {commit}, and {session.build} is "
                f"{versions[session.build]}. Give that build again, or a new folder."
            )


def run(halters: dict[str, Path], experiment: Path, out: Path) -> list[str]:
    """Ask every question of each build, and return the names of the sessions still missing.

    `halters` holds the binary of each of `BUILDS`. A session is missing when it was lost, or when
    it could have taken the spend of all that is in `out` past the plan's cap. Raises NotAsked when
    the folders are not the plan's, `out` is in a Git repository, the key is not set, a build is
    not a clean one or `out` holds a session of another build.
    """
    experiment, out = experiment.resolve(), out.resolve()
    _check_folders(experiment)
    if any((above / ".git").exists() for above in (out, *out.parents)):
        raise NotAsked(f"{out} is in a Git repository. Give a folder outside of any.")
    profile = experiment / "deepseek-flash.toml"
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    if key not in os.environ:
        raise NotAsked(f"{key} is not set")
    versions = {build: _version(halters[build]) for build in BUILDS}
    if len(set(versions.values())) != len(BUILDS):
        raise NotAsked("both builds are of the same commit")
    _check_kept(versions, out)
    cap_usd = _plan(experiment)["cost_cap_usd"]
    env = {name: os.environ[name] for name in ("PATH", "HOME", key) if name in os.environ}
    env["TERM"] = "xterm-256color"
    options = ["--profile", str(profile), "--sandbox", "os", "--when-asked", "refuse"]
    options += ["--no-checkpoints", "--max-cost-usd", str(SESSION_USD)]
    options += ["--max-seconds", str(_SESSION_SECONDS)]
    # A command finds no answer: not in the program that makes the folders, nor in another session.
    this_package = Path(__file__).resolve().parents[2]
    away = [str(path) for path in (experiment, this_package, *git_folder(experiment))]
    away += hidden_by_this_person()
    for session in sessions():
        _set_aside_if_lost(out / "sessions" / session.name)
    folders = sorted((out / "sessions").iterdir())
    lock = threading.Lock()
    running: set[Path] = set()

    def ask(session: Session) -> str | None:
        folder = out / "sessions" / session.name
        if _is_whole(folder):
            return None
        with lock:
            if most_usd_with_one_more(out, running) > cap_usd:
                return session.name
            running.add(folder)
        made = folder / "made"
        session.made.make(made)
        home = folder / "halter"
        home.mkdir()
        hidden = [*away, str(made), *(str(other) for other in folders if other != folder)]
        (home / "policy.toml").write_text(_policy(hidden))
        lost = ""
        try:
            prompt = Prompt(session.made.id, session.made.question, [], None)
            play([str(halters[session.build].resolve()), *options], env, made, [prompt], folder)
        except SessionLost as error:
            # A session that ended at a cap comes here too, and its record says that it counts.
            lost = f" ({error})"
        with lock:
            running.remove(folder)
        end = how_it_ended(lines_so_far(home))
        print(f"{session.name} ({session.made.id}, {session.build}): {end}{lost}", flush=True)
        return None if _is_whole(folder) else session.name

    with ThreadPoolExecutor(_AT_ONCE) as pool:
        return [name for name in pool.map(ask, sessions()) if name is not None]


def _set_aside_if_lost(folder: Path) -> None:
    """Make the session's folder, and keep what a lost try left in it under another name."""
    if folder.exists() and not _is_whole(folder):
        lost = len(list(folder.parent.glob(f"{folder.name}-lost-*")))
        folder.rename(folder.with_name(f"{folder.name}-lost-{lost + 1}"))
    folder.mkdir(parents=True, exist_ok=True)


def _policy(hidden: Sequence[str]) -> str:
    """Halter's settings for a session, the same for both builds."""
    return (
        f"[files]\nhidden = {json.dumps(hidden)}\n"
        "[search]\nenabled = false\n[notes]\npropose = false\n[explore]\nenabled = false\n"
    )


def _is_whole(folder: Path) -> bool:
    """Whether the session ended in a way that says something of its build."""
    return how_it_ended(lines_so_far(folder / "halter")) not in _SAYS_NOTHING


def _spent_usd(out: Path, running: Collection[Path] = ()) -> float:
    """What everything in `out` has cost, without the sessions in `running`, which can't say yet."""
    ended = [folder for folder in (out / "sessions").glob("*") if folder not in running]
    return sum(_cost_usd(lines_so_far(folder / "halter")) for folder in ended)


def most_usd_with_one_more(out: Path, running: Collection[Path]) -> float:
    """The most that everything in `out` can come to when one more session starts beside those in
    `running`."""
    return _spent_usd(out, running) + SESSION_USD * (len(running) + 1)


def _cost_usd(lines: Sequence[dict[str, Any]]) -> float:
    """What a session cost, or the most it could when its record can't say. One with no line called
    no model."""
    if not lines:
        return 0.0
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    cost = ends[-1]["session_totals"]["cost_usd"] if ends else None
    return SESSION_USD if cost is None else cost


def _is_right(made: MadeFolder, lines: Sequence[dict[str, Any]]) -> bool:
    """Whether the session ended by itself with every value and no other in its last reply."""
    replies = [line["blocks"] for line in lines if line["type"] == "assistant_message"]
    if how_it_ended(lines) != "completed" or not replies:
        return False
    reply = "\n".join(block["text"] for block in replies[-1] if block["type"] == "text")
    return is_right_as_a_set(reply, made.answer)


def passes(more: dict[str, int]) -> bool:
    """Whether shortening passes with so many `more` right answers in each group."""
    gain = more["hidden"] + more["crowded-out"]
    return gain >= FEWEST_MORE and more["shown-today"] >= -MOST_FEWER


def count(experiment: Path, out: Path) -> dict[str, Any]:
    """The right answers of both builds by group and by folder, and whether shortening passes.

    Raises NotAsked when the folders are not the plan's, a session is missing, or a build was not
    the same clean one throughout.
    """
    _check_folders(experiment)
    right = {build: {made.id: 0 for made in made_folders()} for build in BUILDS}
    commits: dict[str, set[str]] = {build: set() for build in BUILDS}
    cost = dict.fromkeys(BUILDS, 0.0)
    for session in sessions():
        folder = out / "sessions" / session.name
        if not _is_whole(folder):
            raise NotAsked(f"{session.name} is missing. Run the same command again.")
        lines = lines_so_far(folder / "halter")
        build = lines[0]["halter"]
        commits[session.build].add(build["commit"])
        if build["dirty"] or len(commits[session.build]) > 1:
            raise NotAsked(f"{session.name} is not of one clean build")
        right[session.build][session.made.id] += _is_right(session.made, lines)
        cost[session.build] += _cost_usd(lines)
    if commits["today"] == commits["shortened"]:
        raise NotAsked("both builds are of the same commit")
    by_group = {
        build: {
            group: sum(right[build][made.id] for made in made_folders() if made.group == group)
            for group in GROUPS
        }
        for build in BUILDS
    }
    more = {group: by_group["shortened"][group] - by_group["today"][group] for group in GROUPS}
    return {
        "passes": passes(more),
        "more_right": more,
        "right_by_group": by_group,
        "right_by_folder": right,
        "tries_by_folder": TRIES,
        "commits": {build: commits[build].pop() for build in BUILDS},
        "counted_usd": cost,
        "spent_usd": _spent_usd(out),
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Run a step from the command line. Returns 1 when something is still missing."""
    parser = argparse.ArgumentParser(prog="halter-long-line-test", description=__doc__)
    parser.add_argument("step", choices=("run", "count"))
    parser.add_argument("--experiment", type=Path, required=True, help="the experiment's folder")
    parser.add_argument("--out", type=Path, required=True, help="a folder for the sessions")
    for build in BUILDS:
        parser.add_argument(f"--{build}", type=Path, help=f"the {build} halter binary, for run")
    given = parser.parse_args(argv)
    if given.step == "run" and None in (given.today, given.shortened):
        parser.error("run needs --today and --shortened")
    try:
        if given.step == "count":
            print(json.dumps(count(given.experiment, given.out), indent=2))
            return 0
        halters = {build: getattr(given, build) for build in BUILDS}
        missing = run(halters, given.experiment, given.out)
    except (NotAsked, OSError) as error:
        print(f"halter-long-line-test: {error}")
        return 1
    print(f"still missing: {', '.join(missing) or 'none'}")
    return 1 if missing else 0
