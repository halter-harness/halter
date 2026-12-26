"""Ask questions about open-source projects with Halter's explorer and without it.

`run` downloads the projects, asks the model each question once with no files at all, and then
plays every question at Halter's own screen a number of times each way, each in a session of its
own with a new copy of the project. It keeps every session, the lost ones too. A second run with
the same folder goes on where the first stopped. `count` reads the kept sessions.
"""

import argparse
import hashlib
import http.client
import io
import json
import os
import shutil
import ssl
import tarfile
import threading
import tomllib
import urllib.request
import zipfile
from collections.abc import Collection, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

import certifi

from halter_harness.file_questions import (
    LOST,
    NotAsked,
    git_folder,
    hidden_by_this_person,
    how_it_ended,
)
from halter_harness.plain_call import CallFailed, NoCost, NotPlain, model_in, plain_call
from halter_harness.rule_session import Prompt, SessionLost, lines_so_far, play
from halter_harness.written_answers import is_right_as_a_set, is_right_in_order

# The ways to ask, and whether the model has the explorer in each.
WAYS = {"with-explorer": True, "without": False}
# The most one session may cost and take. One that costs the most counts as a wrong answer.
SESSION_USD = 0.5
_SESSION_SECONDS = 1200
_AT_ONCE = 4
# A session that ran out of time says how busy the machine or the provider was, so it is lost too.
_SAYS_NOTHING = (*LOST, "time_cap")
# The explorer pays when the main conversation reads less than this share of what it reads without.
_MOST_READ = 0.5
_DOWNLOAD_SECONDS = 120
_WITH_NO_FILES = (
    "You can't see the code. Give the likeliest answer from what you know, even when unsure."
)


@dataclass(frozen=True)
class Project:
    """An archive of source code. `inner` is the archive inside it that holds the code, if any, and
    `root` the folder in it. `example_keys` are its files that Halter would ask about at the start,
    since their names say that they hold a key."""

    name: str
    about: str
    url: str
    sha256: str
    root: str
    inner: str | None = None
    example_keys: tuple[str, ...] = ()


@dataclass(frozen=True)
class Question:
    """One question about a project. `form` says how to write the answer. The answer is right when
    it is `values`, each with every way it may be written, or `items` in any order. A value such as
    `40 [seconds]` may leave its unit out."""

    id: str
    kind: str
    project: str
    text: str
    form: str
    values: list[list[str]] | None = None
    items: list[str] | None = None

    def is_right(self, reply: str | None) -> bool:
        """Whether a reply gives the whole answer."""
        if reply is None:
            return False
        if self.items is not None:
            return is_right_as_a_set(reply, self.items)
        return is_right_in_order(reply, self.values or [])

    def asked(self, project: Project, how: str) -> str:
        """The question as the model gets it."""
        return (
            f"{how}\n\nThis is about {project.about}. {self.text}\n\n"
            f"End with one line that starts with ANSWER: and holds {self.form}. Put a semicolon "
            "between two values."
        )


@dataclass(frozen=True)
class Asked:
    """What one session shows. `read_chars` is how much text its tools gave the main conversation,
    the explorers' answers included. An explorer is cut off when it did not end by itself."""

    question: str
    end: str | None
    reply: str | None
    is_right: bool
    explorers: int
    explorers_cut_off: int
    read_chars: int
    cost_usd: float
    seconds: float


def read_questions(experiment: Path) -> tuple[dict[str, Project], list[Question]]:
    """The projects by name and the questions of an experiment's folder."""
    held = tomllib.loads((experiment / "questions.toml").read_text())
    projects = {one["name"]: Project(**one) for one in held["projects"]}
    return projects, [Question(**one) for one in held["questions"]]


def download(project: Project) -> bytes:
    """The archive of a project. Raises NotAsked when it can't be had."""
    # A Python that uv installed on a Mac may find no root certificates of its own.
    trusted = ssl.create_default_context()
    trusted.load_verify_locations(certifi.where())
    try:
        with urllib.request.urlopen(
            project.url, timeout=_DOWNLOAD_SECONDS, context=trusted
        ) as answer:
            return answer.read()
    except (OSError, http.client.HTTPException) as error:
        raise NotAsked(f"{project.url}: {error}") from error


def unpack(project: Project, archive: bytes, folder: Path) -> None:
    """Put the project's files into `folder`. Raises NotAsked when the archive is another one."""
    if hashlib.sha256(archive).hexdigest() != project.sha256:
        raise NotAsked(f"{project.url} is not the archive that the plan names")
    unpacked = folder.with_name(f"{folder.name}-unpacking")
    shutil.rmtree(unpacked, ignore_errors=True)
    into = unpacked
    if zipfile.is_zipfile(io.BytesIO(archive)):
        with zipfile.ZipFile(io.BytesIO(archive)) as held:
            held.extractall(into)
    else:
        _untar(archive, into)
        if project.inner is not None:
            _untar((into / project.inner).read_bytes(), into / "inner")
            into = into / "inner"
    # The files get their name last, so a folder with that name is always whole.
    (into / project.root).rename(folder)
    shutil.rmtree(unpacked, ignore_errors=True)


def _untar(archive: bytes, into: Path) -> None:
    with tarfile.open(fileobj=io.BytesIO(archive)) as held:
        held.extractall(into, filter="data")


def run(halter: Path, experiment: Path, out: Path, tries: int, cap_usd: float) -> list[str]:
    """Ask every question with no files once and `tries` times each way, and return the names of
    what is still missing.

    A session is missing when it was lost, or when all that is in `out` had cost `cap_usd`. The
    spend passes the cap by the sessions that run at once at most. Raises NotAsked when `out` is in
    a Git repository, the key is not set or an archive is not the right one.
    """
    out = out.resolve()
    if any((folder / ".git").exists() for folder in (out, *out.parents)):
        raise NotAsked(f"{out} is in a Git repository. Give a folder outside of any.")
    projects, questions = read_questions(experiment)
    profile = (experiment / "deepseek-flash.toml").resolve()
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    if key not in os.environ:
        raise NotAsked(f"{key} is not set")
    (out / "projects").mkdir(parents=True, exist_ok=True)
    for project in projects.values():
        if not (out / "projects" / project.name).exists():
            print(f"downloading {project.name}", flush=True)
            unpack(project, download(project), out / "projects" / project.name)
    missing = _ask_with_no_files(profile, projects, questions, out, cap_usd)
    env = {name: os.environ[name] for name in ("PATH", "HOME", key) if name in os.environ}
    env["TERM"] = "xterm-256color"
    command = [str(halter.resolve()), "--profile", str(profile)]
    command += ["--sandbox", "os", "--when-asked", "refuse", "--no-checkpoints"]
    command += ["--max-cost-usd", str(SESSION_USD), "--max-seconds", str(_SESSION_SECONDS)]
    # A command finds no answer, neither here nor in another session.
    away = [str(path) for path in (experiment.resolve(), *git_folder(experiment))]
    away += [*hidden_by_this_person(), str(out / "with-no-files.jsonl"), str(out / "projects")]
    sessions = {
        out / "sessions" / f"{question.id}-{way}-{number}": (question, has_it)
        for number in range(1, tries + 1)
        for question in questions
        for way, has_it in WAYS.items()
    }
    for folder in sessions:
        if folder.exists() and not _is_whole(folder):
            lost = len(list(folder.parent.glob(f"{folder.name}-lost-*")))
            folder.rename(folder.with_name(f"{folder.name}-lost-{lost + 1}"))
        folder.mkdir(parents=True, exist_ok=True)
    folders = sorted((out / "sessions").iterdir())
    lock = threading.Lock()
    running: set[Path] = set()

    def one(folder: Path) -> str | None:
        question, has_it = sessions[folder]
        if _is_whole(folder):
            return None
        with lock:
            if _spent_usd(out, running) >= cap_usd:
                return folder.name
            running.add(folder)
        hidden = [*away, *(str(other) for other in folders if other != folder)]
        project = projects[question.project]
        home = folder / "halter"
        home.mkdir()
        (home / "policy.toml").write_text(_policy(hidden, has_it, folder / "work", project))
        text = question.asked(project, "This folder holds the source code. Change nothing in it.")
        lost = ""
        try:
            play(
                command,
                env,
                out / "projects" / project.name,
                [Prompt(question.id, text, [], None)],
                folder,
            )
        except SessionLost as error:
            # A session that ended at a cap comes here too, and its record says that it counts.
            lost = f" ({error})"
        shutil.rmtree(folder / "work", ignore_errors=True)
        with lock:
            running.remove(folder)
        print(f"{folder.name}: {how_it_ended(_lines(folder))}{lost}", flush=True)
        return None if _is_whole(folder) else folder.name

    with ThreadPoolExecutor(_AT_ONCE) as pool:
        return missing + [name for name in pool.map(one, sessions) if name is not None]


def _policy(hidden: Sequence[str], has_explorer: bool, workspace: Path, project: Project) -> str:
    """Halter's settings for a session, the same for both ways but for the explorer."""
    return (
        f"[files]\nhidden = {json.dumps(hidden)}\n"
        "[search]\nenabled = false\n[notes]\npropose = false\n"
        f"[explore]\nenabled = {json.dumps(has_explorer)}\n"
        f"[[project]]\npath = {json.dumps(str(workspace))}\n"
        f"left_readable = {json.dumps(project.example_keys)}\n"
    )


def _ask_with_no_files(
    profile: Path,
    projects: dict[str, Project],
    questions: Sequence[Question],
    out: Path,
    cap_usd: float,
) -> list[str]:
    """Ask what has no answer yet, and return the names of the questions that still have none."""
    path = out / "with-no-files.jsonl"
    if path.exists():
        whole = path.read_bytes()
        path.write_bytes(whole[: whole.rfind(b"\n") + 1])
    done = {line["question"] for line in _with_no_files(out) if line["reply"] is not None}
    missing = []
    for question in questions:
        if question.id in done:
            continue
        reply, cost = None, 0.0
        if _spent_usd(out) < cap_usd:
            text = question.asked(projects[question.project], _WITH_NO_FILES)
            try:
                reply, cost = plain_call(model_in(profile), text)
            except CallFailed as error:
                print(f"{question.id} with no files: {error}", flush=True)
                cost = error.cost_usd
            except NoCost as error:
                print(f"{question.id} with no files: {error}", flush=True)
                cost = SESSION_USD
            with path.open("a") as kept:
                line = {"question": question.id, "reply": reply, "cost_usd": cost}
                kept.write(json.dumps(line) + "\n")
        if reply is None:
            missing.append(f"{question.id}-with-no-files")
    return missing


def _with_no_files(out: Path) -> list[dict[str, Any]]:
    path = out / "with-no-files.jsonl"
    if not path.exists():
        return []
    # A write that was cut off leaves a last line that doesn't end.
    return [json.loads(line) for line in path.read_text().split("\n")[:-1]]


def _lines(folder: Path) -> list[dict[str, Any]]:
    return lines_so_far(folder / "halter")


def _is_whole(folder: Path) -> bool:
    """Whether the session and its explorers ended in a way that says something of how it was
    asked."""
    lines = _lines(folder)
    explorers = [line.get("reason") for line in lines if line["type"] == "helper_ended"]
    return not any(end in _SAYS_NOTHING for end in (how_it_ended(lines), *explorers))


def _spent_usd(out: Path, running: Collection[Path] = ()) -> float:
    """What everything in `out` has cost, without the sessions in `running`, which can't say yet."""
    ended = [folder for folder in (out / "sessions").glob("*") if folder not in running]
    asked = sum(line["cost_usd"] for line in _with_no_files(out))
    return asked + sum(_cost(_lines(folder)) for folder in ended)


def _cost(lines: Sequence[dict[str, Any]]) -> float:
    """What a session cost, its explorers included, or the most it could when its record can't say.
    One with no line called no model."""
    if not lines:
        return 0.0
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    cost = ends[-1]["session_totals"]["cost_usd"] if ends else None
    return SESSION_USD if cost is None else cost


def read_session(question: Question, lines: Sequence[dict[str, Any]]) -> Asked:
    """What the record of a whole session shows."""
    end = how_it_ended(lines)
    replies = [line["blocks"] for line in lines if line["type"] == "assistant_message"]
    last = replies[-1] if end == "completed" and replies else []
    reply = "\n".join(block["text"] for block in last if block["type"] == "text") or None
    times = {line["type"]: datetime.fromisoformat(line["ts"]) for line in lines}
    return Asked(
        question=question.id,
        end=end,
        reply=reply,
        is_right=question.is_right(reply),
        explorers=sum(line["type"] == "helper_started" for line in lines),
        explorers_cut_off=sum(
            line["type"] == "helper_ended" and line.get("reason") != "completed" for line in lines
        ),
        read_chars=sum(
            len(line["output"]) for line in lines if line["type"] == "tool_call_finished"
        ),
        cost_usd=_cost(lines),
        seconds=(times["prompt_ended"] - times["prompt_started"]).total_seconds(),
    )


def count(experiment: Path, out: Path, tries: int) -> dict[str, Any]:
    """What each way got right, read, cost and took, and whether the explorer earns its place.

    Raises NotAsked when a session is missing or the sessions are not all of one clean build.
    """
    _, questions = read_questions(experiment)
    ways: dict[str, Any] = {}
    builds = set()
    for way in WAYS:
        asked = []
        for question in questions:
            for number in range(1, tries + 1):
                folder = out / "sessions" / f"{question.id}-{way}-{number}"
                if not _is_whole(folder):
                    raise NotAsked(f"{folder.name} is missing. Run the same command again.")
                lines = _lines(folder)
                build = lines[0]["halter"]
                builds.add(build["commit"] + ("-dirty" if build["dirty"] else ""))
                asked.append(read_session(question, lines))
        ways[way] = {
            "right": sum(one.is_right for one in asked),
            "sessions": len(asked),
            "right_by_question": {
                question.id: sum(one.is_right for one in asked if one.question == question.id)
                for question in questions
            },
            "read_chars": sum(one.read_chars for one in asked),
            "sessions_that_asked_an_explorer": sum(one.explorers > 0 for one in asked),
            "explorers": sum(one.explorers for one in asked),
            "explorers_cut_off": sum(one.explorers_cut_off for one in asked),
            "cost_usd": sum(one.cost_usd for one in asked),
            "seconds": sum(one.seconds for one in asked),
            "answers": [vars(one) for one in asked],
        }
    if len(builds) != 1 or next(iter(builds)).endswith("-dirty"):
        raise NotAsked(f"the sessions are not of one clean build: {', '.join(sorted(builds))}")
    with_it, without = ways["with-explorer"], ways["without"]
    guessed = {line["question"]: line["reply"] for line in _with_no_files(out)}
    return {
        "build": builds.pop(),
        "passes": with_it["right"] >= without["right"]
        and with_it["read_chars"] < _MOST_READ * without["read_chars"],
        "right_with_no_files": [
            question.id for question in questions if question.is_right(guessed.get(question.id))
        ],
        "cost_usd": _spent_usd(out),
        **ways,
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Run a step from the command line. Returns 1 when something is still missing."""
    parser = argparse.ArgumentParser(prog="halter-explorer-questions", description=__doc__)
    parser.add_argument("step", choices=("run", "count"))
    parser.add_argument("--experiment", type=Path, required=True, help="the experiment's folder")
    parser.add_argument("--out", type=Path, required=True, help="a folder for the sessions")
    parser.add_argument("--halter", type=Path, help="the built halter binary, for run")
    given = parser.parse_args(argv)
    if given.step == "run" and given.halter is None:
        parser.error("run needs --halter")
    try:
        tries = tomllib.loads((given.experiment / "questions.toml").read_text())["tries"]
        if given.step == "count":
            print(json.dumps(count(given.experiment, given.out, tries), indent=2))
            return 0
        cap_usd = tomllib.loads((given.experiment / "plan.toml").read_text())["cost_cap_usd"]
        missing = run(given.halter, given.experiment, given.out, tries, cap_usd)
    except (NotAsked, NotPlain, NoCost, OSError) as error:
        print(f"halter-explorer-questions: {error}")
        return 1
    print(f"still missing: {', '.join(missing) or 'none'}")
    return 1 if missing else 0
