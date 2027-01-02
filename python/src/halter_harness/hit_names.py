"""Ask the same questions about open-source projects with the function named beside each search hit
and without it, and say whether the names make an answer cheaper.

`first` asks a few of them once each way and says whether the rest can start and what it will cost.
`full` asks the rest and counts. Both keep every session in the same folder, so `full` goes on from
`first`, and from itself when it was stopped. Halter stays as it is: a relay on this machine adds
the names on the way to the model, and only the relay has the real key.
"""

import argparse
import contextlib
import hashlib
import json
import math
import os
import queue
import re
import shutil
import statistics
import subprocess
import tarfile
import threading
import tomllib
from collections.abc import Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, replace
from datetime import UTC, datetime, timedelta
from pathlib import Path
from subprocess import TimeoutExpired as Hung
from typing import Any

from halter_harness.explorer_questions import (
    Project,
    Question,
    download,
    read_questions,
    unpack,
)
from halter_harness.file_questions import LOST, NotAsked, hidden_by_this_person, how_it_ended
from halter_harness.model_relay import ModelRelay, Prices, Upstream
from halter_harness.named_hits import HitNamer, with_named_hits
from halter_harness.rule_session import lines_so_far

PLAIN, NAMED = WAYS = ("plain", "named")
RESULTS = "results-names-beside-search-hits.tar.gz"
# The marks: how much cheaper an answer has to be, and how many points fewer may be right.
_LEAST_SAVING = 0.10
_MOST_POINTS_FEWER = 5.0
# On a model that only shows harm, so many right answers fewer count as harm.
_HARM = 4
# An interval of 95% reaches so many standard errors to each side.
_ERRORS_TO_EACH_SIDE = 1.96
_AT_ONCE = 6
_SESSION_SECONDS = 1200
_SECONDS_TO_END = 60
# A session that ran out of time says how busy the machine or the provider was, so it is lost too.
_SAYS_NOTHING = (*LOST, "time_cap")
# So many lost sessions in one go mean that something is wrong that more sessions won't get past.
_MOST_LOST = 8
_ROUNDS = 3
_HOW = "This folder holds the source code. Change nothing in it."
# What Halter gets in place of a key. The relay puts in the real one.
_NO_KEY = "the-relay-holds-the-key"


@dataclass(frozen=True)
class Model:
    """One model to ask, as `runs.toml` has it. Only a model that `decides` counts for the result.
    `first` are the ids of its questions in the first run."""

    name: str
    profile: str
    purse: str
    decides: bool
    tries: int
    session_usd: float
    first: list[str]


@dataclass(frozen=True)
class Session:
    """One question, asked of one model in one way for the `number`-th time."""

    model: Model
    question: Question
    way: str
    number: int

    @property
    def name(self) -> str:
        """The name of its folder among the kept ones."""
        return f"{self.model.name}-{self.question.id}-{self.way}-{self.number}"


@dataclass(frozen=True)
class Runs:
    """What an experiment's `runs.toml` and the questions it names hold."""

    projects: dict[str, Project]
    questions: list[Question]
    models: list[Model]
    purses: dict[str, float]

    def sessions(self) -> list[Session]:
        """Every session of the full run. The two ways stand side by side and take turns at being
        first, so neither gets more of what the host has just read."""
        return [
            Session(model, question, way, number)
            for number in range(1, max(model.tries for model in self.models) + 1)
            for question in self.questions
            for model in self.models
            if number <= model.tries
            for way in (WAYS if number % 2 else reversed(WAYS))
        ]

    def first(self) -> list[Session]:
        """The sessions of the first run."""
        return [
            one for one in self.sessions() if one.number == 1 and one.question.id in one.model.first
        ]


def read_runs(folder: Path) -> Runs:
    """What the experiment in `folder` asks for, with the corrected answers in place."""
    held = tomllib.loads((folder / "runs.toml").read_text())
    projects, questions = read_questions(folder / held["questions"])
    corrected = {one.pop("id"): one for one in held["corrected"]}
    if unknown := corrected.keys() - {question.id for question in questions}:
        raise NotAsked(f"runs.toml corrects no question of the file: {', '.join(unknown)}")
    return Runs(
        projects=projects,
        questions=[replace(one, **corrected.get(one.id, {})) for one in questions],
        models=[Model(**one) for one in held["models"]],
        purses=held["purses"],
    )


def _now() -> datetime:
    return datetime.now(UTC)


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


class Asker:
    """Plays sessions, at most six at once, and keeps what came of each in `out/sessions`.

    A session works in `out/places/N`, and all that is written about it lies in `out/notes/N`, which
    becomes its kept folder when it is over. So a command finds no sign of the way it is asked. The
    same few folders are hidden from every command: the notes, the other places, the sessions so
    far, this repository with its answers, Halter's own folder and the file of keys.
    """

    def __init__(self, halter: Path, folder: Path, out: Path) -> None:
        self._halter, self._folder, self._out = halter, folder, out
        self._runs = read_runs(folder)
        _check_build(halter, out)
        for model in self._runs.models:
            profile = tomllib.loads((folder / model.profile).read_text())
            if (key := profile["model"]["api_key_env"]) not in os.environ:
                raise NotAsked(f"{key} is not set")
        self._hidden = [
            *_repository_of(folder),
            str(Path.home() / ".halter-keys"),
            str(out / "notes"),
            str(out / "sessions"),
            str(out / "projects"),
            *hidden_by_this_person(),
        ]
        self._answers = _lines_with_answers(folder)
        # It guards all that the threads share, and tells them when a session is over.
        self._changed = threading.Condition()
        self._running: list[Session] = []
        self._lost = 0
        self._stopped_by: str | None = None
        self._empty: list[str] = []
        self._places: queue.SimpleQueue[str] = queue.SimpleQueue()
        for number in range(1, _AT_ONCE + 1):
            self._places.put(str(number))

    def ask(self, sessions: Sequence[Session]) -> str | None:
        """Play those of `sessions` that are not kept yet, and the lost ones up to two times more.
        Returns why it stopped before the last one, or None when it didn't."""
        (self._out / "sessions").mkdir(parents=True, exist_ok=True)
        for notes in (self._out / "notes").glob("*"):
            # It was under way when the program was killed, and is kept as lost.
            name = (notes / "name").read_text()
            self._keep(next(one for one in self._runs.sessions() if one.name == name), notes)
        shutil.rmtree(self._out / "places", ignore_errors=True)
        # What was cut off with an earlier run says nothing of this one.
        self._lost = 0
        for project in self._runs.projects.values():
            if not (self._out / "projects" / project.name).exists():
                (self._out / "projects").mkdir(exist_ok=True)
                print(f"downloading {project.name}", flush=True)
                unpack(project, download(project), self._out / "projects" / project.name)
        for _ in range(_ROUNDS):
            left = [one for one in sessions if not _is_kept(self._out, one)]
            with ThreadPoolExecutor(_AT_ONCE) as pool:
                list(pool.map(self._one, left))
        if self._stopped_by is None and self._empty:
            return f"one more session could take {' and '.join(self._empty)} past its cap"
        return self._stopped_by

    def _one(self, session: Session) -> None:
        if not self._may_start(session):
            return
        place = self._places.get()
        try:
            said = self._play(session, place)
        finally:
            self._places.put(place)
            with self._changed:
                self._running.remove(session)
                self._changed.notify_all()
        print(said, flush=True)

    def _may_start(self, session: Session) -> bool:
        """Whether nothing stands against one more session, which then counts as running. When only
        what the running ones may still cost stands against it, this waits for one to end."""
        purse, most = session.model.purse, self._runs.purses[session.model.purse]
        with self._changed:
            while self._stopped_by is None and purse not in self._empty:
                own = [one for one in self._running if one.model.purse == purse]
                spent = spent_usd(self._out, self._runs)[purse] + session.model.session_usd
                if self._lost >= _MOST_LOST:
                    self._stopped_by = f"{self._lost} sessions were lost. Their said.txt tells why"
                elif is_peak(_now()) or is_peak(_now() + timedelta(seconds=_SESSION_SECONDS)):
                    self._stopped_by = "DeepSeek's peak hours, which cost double, are near or on"
                elif spent > most:
                    self._empty.append(purse)
                elif spent + sum(one.model.session_usd for one in own) > most:
                    self._changed.wait()
                else:
                    self._running.append(session)
                    return True
        return False

    def _play(self, session: Session, number: str) -> str:
        """Play one session in the place with this number, keep it, and say how it went."""
        project = self._runs.projects[session.question.project]
        source, work = self._out / "projects" / project.name, self._out / "places" / number
        notes = self._out / "notes" / number
        home = notes / "halter"
        home.mkdir(parents=True)
        (notes / "name").write_text(session.name)
        shutil.copytree(source, work, symlinks=True)
        others = [str(work.with_name(str(one))) for one in range(1, _AT_ONCE + 1)]
        others.remove(str(work))
        (home / "policy.toml").write_text(
            f"[files]\nhidden = {json.dumps([*self._hidden, *others])}\n"
            "[search]\nenabled = false\n[notes]\npropose = false\n[explore]\nenabled = false\n"
            f"[[project]]\npath = {json.dumps(str(work))}\n"
            f"left_readable = {json.dumps(project.example_keys)}\n"
        )
        namer = HitNamer(source, work)

        def named(body: bytes) -> bytes:
            changed, count = with_named_hits(body, namer)
            with (notes / "named").open("a") as counts:
                counts.write(f"{count}\n")
            return changed

        profile = (self._folder / session.model.profile).read_text()
        model = tomllib.loads(profile)["model"]
        upstream = upstream_of(tomllib.loads(profile), os.environ[model["api_key_env"]])
        change = named if session.way == NAMED else bytes
        with ModelRelay(upstream, notes / "asked.jsonl", change) as relay:
            # The relay stands where the host was. All else in the profile stays.
            (notes / "profile.toml").write_text(profile.replace(model["base_url"], relay.url))
            # Halter ends a session at its time limit. One that hangs is killed, and the session is
            # lost, since its record has no end.
            with (notes / "said.txt").open("w") as said, contextlib.suppress(Hung):
                subprocess.run(
                    self._command(session, notes / "profile.toml"),
                    cwd=work,
                    env=self._environment(model["api_key_env"], home),
                    stdin=subprocess.DEVNULL,
                    stdout=said,
                    stderr=subprocess.STDOUT,
                    timeout=_SESSION_SECONDS + _SECONDS_TO_END,
                )
        shutil.rmtree(work)
        return self._keep(session, notes)

    def _command(self, session: Session, profile: Path) -> list[str]:
        text = session.question.asked(self._runs.projects[session.question.project], _HOW)
        command = [str(self._halter), "run", text, "--profile", str(profile)]
        command += ["--sandbox", "os", "--when-asked", "refuse", "--no-checkpoints"]
        command += ["--max-cost-usd", str(session.model.session_usd)]
        return [*command, "--max-seconds", str(_SESSION_SECONDS)]

    def _environment(self, key: str, home: Path) -> dict[str, str]:
        passed = {name: os.environ[name] for name in ("PATH", "HOME") if name in os.environ}
        # An empty list of ports keeps Halter from looking for other models on this machine.
        return {**passed, "HALTER_HOME": str(home), "HALTER_MODEL_PORTS": "", key: _NO_KEY}

    def _keep(self, session: Session, notes: Path) -> str:
        """Move the notes on a session that is over to its own folder, and say how it went."""
        # Each request holds the whole conversation, so the largest count is that of all of them.
        counts = (notes / "named").read_text().split() if (notes / "named").exists() else []
        lines = lines_so_far(notes / "halter")
        found = read_session(session, lines, max(map(int, counts), default=0))
        # Another copy of the answers can lie anywhere on this machine.
        printed = [line["output"] for line in lines if line["type"] == "tool_call_finished"]
        if any(answer in output for output in printed for answer in self._answers):
            found |= {"lost": True, "end": "it read the answers"}
        (notes / "session.json").write_text(json.dumps(found))
        # It holds the conversation once for each request, and the record holds it too.
        (notes / "asked.jsonl").unlink(missing_ok=True)
        with self._changed:
            name = session.name
            if found["lost"]:
                self._lost += 1
                name += f"-lost-{len(list((self._out / 'sessions').glob(f'{name}-lost-*'))) + 1}"
            notes.rename(self._out / "sessions" / name)
        right = session.question.is_right(found["reply"])
        how = f"lost, {found['end']}" if found["lost"] else "right" if right else "wrong"
        return f"{name}: {how}, ${found['cost_usd']:.4f}, {found['seconds']:.0f} s"


def _check_build(halter: Path, out: Path) -> None:
    """Raise NotAsked when `halter` has changes that no commit holds, or is another build than that
    of the sessions so far. Such sessions could not be counted together."""
    try:
        said = subprocess.run([str(halter), "--version"], capture_output=True, text=True).stdout
    except OSError as error:
        raise NotAsked(f"{halter} can't be started: {error}") from error
    commit = re.search(r"\(commit ([0-9a-f]{40})\)", said)
    if commit is None:
        raise NotAsked(f"{halter} is not a clean build of a commit: {said.strip()}")
    if others := {one["commit"] for one in _kept(out)} - {commit[1], None}:
        raise NotAsked(f"the sessions in {out} are of another build: {', '.join(others)}")


def upstream_of(profile: dict[str, Any], key: str) -> Upstream:
    """Where the model of a profile is, with the headers that hold `key` and the prices."""
    model, prices = profile["model"], profile["price_usd_per_million_tokens"]
    headers = {"Authorization": f"Bearer {key}"}
    if model["provider"] == "anthropic":
        headers = {"x-api-key": key}
    return Upstream(model["base_url"], headers, Prices(**prices))


def _repository_of(folder: Path) -> list[str]:
    """Every checkout of the Git repository that `folder` is in, and the folder with its history.
    Each of them holds the answers."""

    def git(*asked: str) -> list[str]:
        ran = subprocess.run(["git", *asked], cwd=folder, capture_output=True, text=True)
        if ran.returncode != 0:
            raise NotAsked(f"{folder} is in no Git repository: {ran.stderr.strip()}")
        return ran.stdout.splitlines()

    listed = git("worktree", "list", "--porcelain")
    checkouts = [line.removeprefix("worktree ") for line in listed if line.startswith("worktree ")]
    return [*checkouts, *git("rev-parse", "--path-format=absolute", "--git-common-dir")]


def _lines_with_answers(folder: Path) -> list[str]:
    """The lines of the experiment's files that name a question or hold an answer."""
    runs = folder / "runs.toml"
    questions = folder / tomllib.loads(runs.read_text())["questions"]
    lines = [*runs.read_text().splitlines(), *questions.read_text().splitlines()]
    return [
        line for line in lines if line.startswith(("id = ", "text = ", 'items = ["', "values = "))
    ]


def read_session(
    session: Session, lines: Sequence[dict[str, Any]], named_hits: int
) -> dict[str, Any]:
    """What the record of a session shows. A lost one says nothing of the way it was asked. One
    that reached a cap counts, and its answer is wrong."""
    end = how_it_ended(lines)
    replies = [line["blocks"] for line in lines if line["type"] == "assistant_message"]
    last = replies[-1] if end == "completed" and replies else []
    reply = "\n".join(block["text"] for block in last if block["type"] == "text") or None
    ends = [line for line in lines if line["type"] == "prompt_ended"]
    cost = ends[-1]["session_totals"]["cost_usd"] if ends else None
    if cost is None:
        # A session that can't say what it cost counts as one that cost the most it could. One
        # with no line called no model.
        cost = session.model.session_usd if lines else 0.0
    times = [datetime.fromisoformat(line["ts"]) for line in lines]
    return {
        "model": session.model.name,
        "question": session.question.id,
        "way": session.way,
        "number": session.number,
        "lost": end in _SAYS_NOTHING,
        "end": end,
        "reply": reply,
        "cost_usd": cost,
        "seconds": (times[-1] - times[0]).total_seconds() if times else 0.0,
        "model_calls": len(replies),
        "read_chars": sum(
            len(one["output"]) for one in lines if one["type"] == "tool_call_finished"
        ),
        "named_hits": named_hits,
        "commit": lines[0]["halter"]["commit"] if lines else None,
    }


def _is_kept(out: Path, session: Session) -> bool:
    return (out / "sessions" / session.name / "session.json").exists()


def _kept(out: Path) -> list[dict[str, Any]]:
    """What came of every session so far, the lost ones too."""
    paths = sorted((out / "sessions").glob("*/session.json"))
    return [json.loads(path.read_text()) for path in paths]


def _graded(out: Path, runs: Runs) -> list[dict[str, Any]]:
    """The sessions that were not lost, each with whether its reply is right. That is worked out
    here and never kept, so all of them are held against the same answers."""
    questions = {question.id: question for question in runs.questions}
    return [
        one | {"right": questions[one["question"]].is_right(one["reply"])}
        for one in _kept(out)
        if not one["lost"]
    ]


def spent_usd(out: Path, runs: Runs) -> dict[str, float]:
    """What all sessions so far took from each purse, the lost ones too."""
    purses = {model.name: model.purse for model in runs.models}
    spent = dict.fromkeys(runs.purses, 0.0)
    for one in _kept(out):
        spent[purses[one["model"]]] += one["cost_usd"]
    return spent


@dataclass(frozen=True)
class Forecast:
    """What the full run will have taken from each purse at its end, its minutes, and what stands
    against it."""

    usd: dict[str, float]
    minutes: float
    problems: list[str]


def forecast(out: Path, runs: Runs) -> Forecast:
    """What the sessions of the first run say about the full one."""
    usd, seconds, problems = spent_usd(out, runs), 0.0, []
    sessions, kept = runs.sessions(), _graded(out, runs)
    for model in runs.models:
        own = [one for one in kept if one["model"] == model.name]
        if len(own) < 2 * len(model.first):
            problems.append(f"{model.name} is missing sessions of the first run")
            continue
        left = sum(one.model == model and not _is_kept(out, one) for one in sessions)
        usd[model.purse] += left * statistics.mean(one["cost_usd"] for one in own)
        seconds += left * statistics.mean(one["seconds"] for one in own)
        if min(one["cost_usd"] for one in own) <= 0:
            problems.append(f"{model.name} has a session that cost nothing")
        if not model.decides:
            # It is asked too few questions for one of these to mean anything.
            continue
        if not any(one["named_hits"] for one in own if one["way"] == NAMED):
            problems.append(f"no search hit of {model.name} got a name")
        if not any(one["right"] for one in own):
            problems.append(f"{model.name} has no right answer")
    for purse, most in runs.purses.items():
        if usd[purse] > most:
            problems.append(f"{purse} would need ${usd[purse]:.2f}, more than its ${most:.2f}")
    return Forecast(usd, seconds / _AT_ONCE / 60, problems)


def count(out: Path, runs: Runs) -> dict[str, Any]:
    """The counts of each model and whether the names pass. Raises NotAsked when a session is
    missing."""
    kept = _graded(out, runs)
    if missing := [one.name for one in runs.sessions() if not _is_kept(out, one)]:
        raise NotAsked(f"{len(missing)} sessions are missing, such as {missing[0]}. Run it again.")
    models = {
        model.name: _count_model(model, [one for one in kept if one["model"] == model.name])
        for model in runs.models
    }
    return {
        "passes": all(models[model.name]["passes"] for model in runs.models if model.decides),
        "commit": kept[0]["commit"],
        "spent_usd": spent_usd(out, runs),
        "lost_sessions": sum(one["lost"] for one in _kept(out)),
        "models": models,
        "sessions": kept,
    }


def _count_model(model: Model, kept: list[dict[str, Any]]) -> dict[str, Any]:
    of = {way: [one for one in kept if one["way"] == way] for way in WAYS}
    right = {way: sum(one["right"] for one in of[way]) for way in WAYS}
    points = 100 * (right[NAMED] - right[PLAIN]) / len(of[PLAIN])
    counted: dict[str, Any] = {
        "sessions_each_way": len(of[PLAIN]),
        "right": right,
        "right_points_more": points,
        "saving": 1 - _sum(of[NAMED], "cost_usd") / _sum(of[PLAIN], "cost_usd"),
    }
    for what in ("cost_usd", "seconds", "model_calls", "read_chars", "named_hits"):
        counted[what] = {way: _sum(of[way], what) for way in WAYS}
    if not model.decides:
        return counted | {"harm": right[PLAIN] - right[NAMED] >= _HARM}
    low, high = saving_range(kept)
    passes = counted["saving"] >= _LEAST_SAVING and low > 0 and points >= -_MOST_POINTS_FEWER
    return counted | {"saving_low": low, "saving_high": high, "passes": passes}


def _sum(sessions: Sequence[dict[str, Any]], what: str) -> float:
    return sum(one[what] for one in sessions)


def saving_range(kept: Sequence[dict[str, Any]]) -> tuple[float, float]:
    """The 95% interval of the share that the named way saves, over new tries at these questions.

    The cost of a way is a sum over questions, so its variance is the sum of what the tries at
    each question show. The ratio of two such sums is taken as normal, which holds for this many
    sessions. It says nothing about other questions.
    """
    totals, variances = dict.fromkeys(WAYS, 0.0), dict.fromkeys(WAYS, 0.0)
    for way in WAYS:
        by_question: dict[str, list[float]] = {}
        for one in kept:
            if one["way"] == way:
                by_question.setdefault(one["question"], []).append(one["cost_usd"])
        for costs in by_question.values():
            totals[way] += sum(costs)
            variances[way] += len(costs) * statistics.variance(costs)
    ratio = totals[NAMED] / totals[PLAIN]
    error = ratio * math.sqrt(sum(variances[way] / totals[way] ** 2 for way in WAYS))
    away = _ERRORS_TO_EACH_SIDE * error
    return 1 - ratio - away, 1 - ratio + away


def pack(out: Path, folder: Path, counted: dict[str, Any]) -> Path:
    """Write the counts and put them, the inputs and every session's record into one file."""
    counted["inputs"] = {
        path.name: hashlib.sha256(path.read_bytes()).hexdigest()
        for path in sorted(folder.glob("*.toml"))
    }
    (out / "results.json").write_text(json.dumps(counted, indent=2))
    with tarfile.open(out / RESULTS, "w:gz") as packed:
        packed.add(out / "results.json", "results.json")
        for session in sorted((out / "sessions").iterdir()):
            records = session.glob("halter/sessions/*/record.jsonl")
            for path in (session / "session.json", session / "said.txt", *records):
                if path.exists():
                    packed.add(path, f"sessions/{session.name}/{path.name}")
    return out / RESULTS


def _in_no_repository(out: Path) -> Path:
    """The full path of `out`. Raises NotAsked when it is in a Git repository, whose files a
    command could find the answers in."""
    out = out.resolve()
    if any((above / ".git").exists() for above in (out, *out.parents)):
        raise NotAsked(f"{out} is in a Git repository. Give a folder outside of any.")
    return out


def main(argv: Sequence[str] | None = None) -> int:
    """Run a step from the command line. Returns 0 when the next one can go on from it."""
    parser = argparse.ArgumentParser(prog="halter-hit-names", description=__doc__)
    parser.add_argument("step", choices=("first", "full"))
    parser.add_argument("--experiment", type=Path, required=True, help="the experiment's folder")
    parser.add_argument("--halter", type=Path, required=True, help="a clean build of halter")
    parser.add_argument("--out", type=Path, required=True, help="a folder for the sessions")
    given = parser.parse_args(argv)
    folder = given.experiment.resolve()
    try:
        out, runs = _in_no_repository(given.out), read_runs(folder)
        asker = Asker(given.halter.resolve(), folder, out)
        stopped = asker.ask(runs.first())
        seen = forecast(out, runs)
        if stopped is None and given.step == "full" and not seen.problems:
            stopped = asker.ask(runs.sessions())
            if stopped is None:
                counted = count(out, runs)
                print(json.dumps(counted | {"sessions": len(counted["sessions"])}, indent=2))
                print(f"The results are in {pack(out, folder, counted)}")
                return 0
    except (NotAsked, OSError) as error:
        print(f"halter-hit-names: {error}")
        return 1
    spent = spent_usd(out, runs)
    print("Spent so far: " + ", ".join(f"{purse} ${usd:.2f}" for purse, usd in spent.items()))
    if stopped is not None:
        print(f"Stopped: {stopped}. The same command goes on from here.")
        return 1
    for problem in seen.problems:
        print(f"The full run can't start: {problem}.")
    if seen.problems:
        return 1
    usd = ", ".join(f"{purse} ${most:.2f}" for purse, most in seen.usd.items())
    print(f"The full run can start. In all it will cost about: {usd}.")
    print(f"It will take about {seen.minutes:.0f} minutes.")
    return 0
