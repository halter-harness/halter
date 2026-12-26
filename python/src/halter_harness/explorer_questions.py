"""Ask questions about open-source projects in several ways, with Halter's explorer and without it.

`guess` asks the model each question once with no files at all. `run` downloads the projects and
plays every question at Halter's own screen a number of times each way, each in a session of its
own with a new copy of the project. It keeps every session, the lost ones too. A second run with
the same folder goes on where the first stopped. `choose` and `confirm` read the kept sessions:
the one picks the best of several ways to offer the explorer, and the other says whether one way
beats having no explorer.
"""

import argparse
import hashlib
import http.client
import io
import json
import os
import shutil
import ssl
import subprocess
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

# The most one session may cost and take. One that costs the most counts as a wrong answer.
SESSION_USD = 0.5
_SESSION_SECONDS = 1200
_AT_ONCE = 4
# A session that ran out of time says how busy the machine or the provider was, so it is lost too.
_SAYS_NOTHING = (*LOST, "time_cap")
# The explorer pays when the main conversation reads less than this share of what it reads without.
_MOST_READ = 0.5
_DOWNLOAD_SECONDS = 120
_WITH_FILES = "This folder holds the source code. Change nothing in it."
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
        has_several = self.items is not None or len(self.values or []) > 1
        between = " Put a semicolon between two values." if has_several else ""
        return (
            f"{how}\n\nThis is about {project.about}. {self.text}\n\n"
            f"End with one line that starts with ANSWER: and holds {self.form}.{between}"
        )


@dataclass(frozen=True)
class Way:
    """One way to ask every question.

    `letter` names its sessions, since the model sees the name of the folder it works in. `commit`
    is the build of Halter, and `told` stands before each question.
    """

    letter: str
    name: str
    commit: str
    has_explorer: bool
    told: str = ""


@dataclass(frozen=True)
class Marks:
    """What a way has to reach to be chosen: its fewest right sessions, the fewest that ask an
    explorer on the large questions and the most that ask one on the others."""

    right: int
    asked_on_large: int
    asked_on_small: int


@dataclass(frozen=True)
class Experiment:
    """What `ways.toml` and the questions it names hold. `large` are the ids of the questions that
    take a lot of reading."""

    projects: dict[str, Project]
    questions: list[Question]
    questions_file: Path
    ways: list[Way]
    tries: int
    large: tuple[str, ...] = ()
    marks: Marks | None = None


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


def read_questions(path: Path) -> tuple[dict[str, Project], list[Question]]:
    """The projects by name and the questions of a file of questions."""
    held = tomllib.loads(path.read_text())
    projects = {one["name"]: Project(**one) for one in held["projects"]}
    return projects, [Question(**one) for one in held["questions"]]


def read_experiment(folder: Path) -> Experiment:
    """What the `ways.toml` in `folder` asks for. A question it leaves out is not asked."""
    held = tomllib.loads((folder / "ways.toml").read_text())
    path = (folder / held["questions"]).resolve()
    projects, questions = read_questions(path)
    left_out = held.get("leave_out", [])
    return Experiment(
        projects=projects,
        questions=[one for one in questions if one.id not in left_out],
        questions_file=path,
        ways=[Way(**one) for one in held["ways"]],
        tries=held["tries"],
        large=tuple(held.get("large", ())),
        marks=Marks(**held["marks"]) if "marks" in held else None,
    )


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


def _profile(folder: Path) -> Path:
    """The profile of the experiment in `folder`. Raises NotAsked when its key is not set."""
    profile = (folder / "deepseek-flash.toml").resolve()
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    if key not in os.environ:
        raise NotAsked(f"{key} is not set")
    return profile


def _in_no_repository(out: Path) -> Path:
    """The full path of `out`. Raises NotAsked when it is in a Git repository."""
    out = out.resolve()
    if any((above / ".git").exists() for above in (out, *out.parents)):
        raise NotAsked(f"{out} is in a Git repository. Give a folder outside of any.")
    return out


def _of_commit(builds: Path, commit: str) -> Path:
    """The binary of `commit` in `builds`. Raises NotAsked when it is of another one or has
    uncommitted changes."""
    binary = builds.resolve() / commit
    try:
        asked = subprocess.run([str(binary), "--version"], capture_output=True, text=True)
    except OSError as error:
        raise NotAsked(f"{binary} can't be started: {error}") from error
    if f"(commit {commit})" not in asked.stdout:
        raise NotAsked(f"{binary} is not a clean build of its commit: {asked.stdout.strip()}")
    return binary


def run(builds: Path, folder: Path, out: Path, cap_usd: float) -> list[str]:
    """Ask every question of the experiment in `folder` each way, and return the names of what is
    still missing. `builds` holds a halter binary for each commit, named after it.

    A session is missing when it was lost, or when all that is in `out` had cost `cap_usd`. The
    spend passes the cap by the sessions that run at once at most. Raises NotAsked when `out` is in
    a Git repository, the key is not set, a build is missing or an archive is not the right one.
    """
    out = _in_no_repository(out)
    experiment = read_experiment(folder)
    profile = _profile(folder)
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    halters = {way.letter: _of_commit(builds, way.commit) for way in experiment.ways}
    (out / "projects").mkdir(parents=True, exist_ok=True)
    for project in experiment.projects.values():
        if not (out / "projects" / project.name).exists():
            print(f"downloading {project.name}", flush=True)
            unpack(project, download(project), out / "projects" / project.name)
    env = {name: os.environ[name] for name in ("PATH", "HOME", key) if name in os.environ}
    env["TERM"] = "xterm-256color"
    command = ["--profile", str(profile)]
    command += ["--sandbox", "os", "--when-asked", "refuse", "--no-checkpoints"]
    command += ["--max-cost-usd", str(SESSION_USD), "--max-seconds", str(_SESSION_SECONDS)]
    # A command finds no answer, neither here nor in another session.
    answers = (folder.resolve(), experiment.questions_file.parent, *git_folder(folder))
    away = list(dict.fromkeys(str(path) for path in answers))
    away += [*hidden_by_this_person(), str(out / "with-no-files.jsonl"), str(out / "projects")]
    sessions = {
        _folder(out, question, way, number): (question, way)
        for number in range(1, experiment.tries + 1)
        for question in experiment.questions
        for way in experiment.ways
    }
    for session in sessions:
        if session.exists() and not _is_whole(session):
            lost = len(list(session.parent.glob(f"{session.name}-lost-*")))
            session.rename(session.with_name(f"{session.name}-lost-{lost + 1}"))
        session.mkdir(parents=True, exist_ok=True)
    folders = sorted((out / "sessions").iterdir())
    lock = threading.Lock()
    running: set[Path] = set()

    def one(session: Path) -> str | None:
        question, way = sessions[session]
        if _is_whole(session):
            return None
        with lock:
            if _spent_usd(out, running) >= cap_usd:
                return session.name
            running.add(session)
        hidden = [*away, *(str(other) for other in folders if other != session)]
        project = experiment.projects[question.project]
        home = session / "halter"
        home.mkdir()
        (home / "policy.toml").write_text(
            _policy(hidden, way.has_explorer, session / "work", project)
        )
        text = question.asked(project, f"{_WITH_FILES} {way.told}".strip())
        lost = ""
        try:
            play(
                [str(halters[way.letter]), *command],
                env,
                out / "projects" / project.name,
                [Prompt(question.id, text, [], None)],
                session,
            )
        except SessionLost as error:
            # A session that ended at a cap comes here too, and its record says that it counts.
            lost = f" ({error})"
        shutil.rmtree(session / "work", ignore_errors=True)
        with lock:
            running.remove(session)
        print(f"{session.name}: {how_it_ended(_lines(session))}{lost}", flush=True)
        return None if _is_whole(session) else session.name

    with ThreadPoolExecutor(_AT_ONCE) as pool:
        return [name for name in pool.map(one, sessions) if name is not None]


def _policy(hidden: Sequence[str], has_explorer: bool, workspace: Path, project: Project) -> str:
    """Halter's settings for a session, the same for both ways but for the explorer."""
    return (
        f"[files]\nhidden = {json.dumps(hidden)}\n"
        "[search]\nenabled = false\n[notes]\npropose = false\n"
        f"[explore]\nenabled = {json.dumps(has_explorer)}\n"
        f"[[project]]\npath = {json.dumps(str(workspace))}\n"
        f"left_readable = {json.dumps(project.example_keys)}\n"
    )


def guess(folder: Path, out: Path, cap_usd: float) -> list[str]:
    """Ask with no files what has no answer yet, and return the names of the questions that still
    have none. Raises NotAsked when `out` is in a Git repository or the key is not set."""
    out = _in_no_repository(out)
    experiment, model = read_experiment(folder), model_in(_profile(folder))
    out.mkdir(parents=True, exist_ok=True)
    path = out / "with-no-files.jsonl"
    if path.exists():
        whole = path.read_bytes()
        path.write_bytes(whole[: whole.rfind(b"\n") + 1])
    done = {line["question"] for line in _with_no_files(out) if line["reply"] is not None}
    missing = []
    for question in experiment.questions:
        if question.id in done:
            continue
        reply, cost, said = None, 0.0, "not asked, the cap is reached"
        if _spent_usd(out) < cap_usd:
            text = question.asked(experiment.projects[question.project], _WITH_NO_FILES)
            try:
                (reply, cost), said = plain_call(model, text), "answered"
            except CallFailed as error:
                cost, said = error.cost_usd, str(error)
            except NoCost as error:
                cost, said = SESSION_USD, str(error)
            with path.open("a") as kept:
                line = {"question": question.id, "reply": reply, "cost_usd": cost}
                kept.write(json.dumps(line) + "\n")
        print(f"{question.id} with no files: {said}", flush=True)
        if reply is None:
            missing.append(f"{question.id}-with-no-files")
    return missing


def _with_no_files(out: Path) -> list[dict[str, Any]]:
    path = out / "with-no-files.jsonl"
    if not path.exists():
        return []
    # A write that was cut off leaves a last line that doesn't end.
    return [json.loads(line) for line in path.read_text().split("\n")[:-1]]


def _folder(out: Path, question: Question, way: Way, number: int) -> Path:
    return out / "sessions" / f"{question.id}-{way.letter}-{number}"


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


def _count(experiment: Experiment, out: Path) -> dict[str, dict[str, Any]]:
    """What each way got right, read, cost and took, by its name.

    Raises NotAsked when a session is missing or not of a clean build of its way's commit.
    """
    counted: dict[str, dict[str, Any]] = {}
    for way in experiment.ways:
        asked = []
        for question in experiment.questions:
            for number in range(1, experiment.tries + 1):
                folder = _folder(out, question, way, number)
                if not _is_whole(folder):
                    raise NotAsked(f"{folder.name} is missing. Run the same command again.")
                lines = _lines(folder)
                build = lines[0]["halter"]
                if build["commit"] != way.commit or build["dirty"]:
                    raise NotAsked(f"{folder.name} is not of a clean build of {way.commit}")
                asked.append(read_session(question, lines))
        asked_one = [one.question in experiment.large for one in asked if one.explorers > 0]
        counted[way.name] = {
            "commit": way.commit,
            "right": sum(one.is_right for one in asked),
            "sessions": len(asked),
            "right_by_question": {
                question.id: sum(one.is_right for one in asked if one.question == question.id)
                for question in experiment.questions
            },
            "read_chars": sum(one.read_chars for one in asked),
            "sessions_that_asked_an_explorer": len(asked_one),
            "asked_on_large": sum(asked_one),
            "asked_on_small": len(asked_one) - sum(asked_one),
            "explorers": sum(one.explorers for one in asked),
            "explorers_cut_off": sum(one.explorers_cut_off for one in asked),
            "cost_usd": sum(one.cost_usd for one in asked),
            "seconds": sum(one.seconds for one in asked),
            "answers": [vars(one) for one in asked],
        }
    return counted


def choose(folder: Path, out: Path) -> dict[str, Any]:
    """The counts of each way, and the one to go on with: of those that reach every mark, the one
    whose main conversations read least. A way that is told to ask an explorer is never chosen.

    Raises NotAsked when a session is missing or of another build.
    """
    experiment = read_experiment(folder)
    marks = experiment.marks
    if marks is None:
        raise NotAsked("ways.toml names no marks to choose by")
    counted = _count(experiment, out)
    reach = [
        way.name
        for way in experiment.ways
        if not way.told
        and counted[way.name]["right"] >= marks.right
        and counted[way.name]["asked_on_large"] >= marks.asked_on_large
        and counted[way.name]["asked_on_small"] <= marks.asked_on_small
    ]
    return {
        "chosen": min(reach, key=lambda name: counted[name]["read_chars"], default=None),
        "reach_the_marks": reach,
        "cost_usd": _spent_usd(out),
        "ways": counted,
    }


def confirm(folder: Path, out: Path) -> dict[str, Any]:
    """The counts of the way with an explorer and the one without, and whether the explorer earns
    its place.

    Raises NotAsked when a session is missing or of another build, when a question was not asked
    with no files, or when the ways are not one of each.
    """
    experiment = read_experiment(folder)
    having = [way.name for way in experiment.ways if way.has_explorer]
    lacking = [way.name for way in experiment.ways if not way.has_explorer]
    if len(having) != 1 or len(lacking) != 1:
        raise NotAsked("ways.toml doesn't name one way with an explorer and one without")
    counted = _count(experiment, out)
    with_it, without = counted[having[0]], counted[lacking[0]]
    guessed = {line["question"]: line["reply"] for line in _with_no_files(out)}
    for question in experiment.questions:
        if guessed.get(question.id) is None:
            raise NotAsked(f"{question.id} has no answer with no files. Run guess.")
    return {
        "passes": with_it["right"] >= without["right"]
        and with_it["read_chars"] < _MOST_READ * without["read_chars"],
        "right_with_no_files": [
            question.id
            for question in experiment.questions
            if question.is_right(guessed[question.id])
        ],
        "cost_usd": _spent_usd(out),
        "ways": counted,
    }


def main(argv: Sequence[str] | None = None) -> int:
    """Run a step from the command line. Returns 1 when something is still missing."""
    parser = argparse.ArgumentParser(prog="halter-explorer-questions", description=__doc__)
    parser.add_argument("step", choices=("guess", "run", "choose", "confirm"))
    parser.add_argument("--experiment", type=Path, required=True, help="the experiment's folder")
    parser.add_argument("--out", type=Path, required=True, help="a folder for the sessions")
    parser.add_argument("--builds", type=Path, help="a folder of halter binaries, for run")
    given = parser.parse_args(argv)
    if given.step == "run" and given.builds is None:
        parser.error("run needs --builds")
    try:
        if given.step in ("choose", "confirm"):
            read = choose if given.step == "choose" else confirm
            print(json.dumps(read(given.experiment, given.out), indent=2))
            return 0
        cap_usd = tomllib.loads((given.experiment / "plan.toml").read_text())["cost_cap_usd"]
        if given.step == "guess":
            missing = guess(given.experiment, given.out, cap_usd)
        else:
            missing = run(given.builds, given.experiment, given.out, cap_usd)
    except (NotAsked, NotPlain, NoCost, OSError) as error:
        print(f"halter-explorer-questions: {error}")
        return 1
    print(f"still missing: {', '.join(missing) or 'none'}")
    return 1 if missing else 0
