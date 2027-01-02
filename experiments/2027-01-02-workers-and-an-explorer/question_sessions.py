"""Twenty questions about five projects, asked one after the other in one session at Halter's own
screen, with the order to ask an explorer before each or with no explorer at all."""

import json
import shutil
import time
import tomllib
from collections.abc import Callable
from dataclasses import replace
from datetime import datetime
from pathlib import Path
from typing import Any

from halter_harness.explorer_questions import (
    Project,
    Question,
    download,
    read_questions,
    unpack,
)
from halter_harness.file_questions import LOST, how_it_ended
from halter_harness.rule_session import Questions, Screen
from kept_tries import HERE, Bench, Try, TryLost, session_lines

TEST = "questions"
ALONE, EXPLORER = "no explorer", "told to ask an explorer"
WAYS = (ALONE, EXPLORER)
_ASKED_BEFORE = HERE.parent / "2026-12-26-twenty-questions-with-an-explorer" / "questions.toml"
_TOLD = " Ask an explorer with the tool `explore` before you read anything yourself."
_MOST_USD = 1.5
_MOST_SECONDS = 900
_START_SECONDS = 60
_LOOK_AGAIN_SECONDS = 0.5


def questions() -> tuple[dict[str, Project], list[Question]]:
    """The projects by name and the questions in the order they are asked.

    One question on each project comes after the other, so the session comes back to a project after
    it has read four others.
    """
    projects, listed = read_questions(_ASKED_BEFORE)
    corrected = tomllib.loads((HERE / "corrected-answers.toml").read_text())["questions"]
    answers = {one.pop("id"): one for one in corrected}
    right = [replace(one, **answers.get(one.id, {})) for one in listed]
    by_project = [[one for one in right if one.project == name] for name in projects]
    return projects, [one for row in zip(*by_project, strict=True) for one in row]


def text_of(question: Question, project: Project, way: str) -> str:
    """A question as the model gets it."""
    how = f"The folder {project.name} holds the source code. Change nothing in it."
    return question.asked(project, f"{how}{_TOLD if way == EXPLORER else ''}")


def prepare(out: Path) -> None:
    """Puts the five projects at `out/originals`. Raises NotAsked when one can't be had."""
    if (out / "originals").exists():
        return
    making = out / "originals-in-the-making"
    shutil.rmtree(making, ignore_errors=True)
    making.mkdir()
    for project in questions()[0].values():
        unpack(project, download(project), making / project.name)
    # It gets its name last, so a folder with that name is always whole.
    making.rename(out / "originals")


def play(bench: Bench, one: Try, attempt: Path) -> dict[str, Any]:
    """Asks the questions in one session. Raises TryLost when the host or the machine ended it.

    A question that ends at a limit or with an answer that isn't right is wrong, and the next one
    follows. Once the session has reached its cost cap, the rest is wrong.
    """
    projects, asked = questions()
    workspace, home = attempt / "work", attempt / "halter"
    shutil.copytree(bench.out / "originals", workspace)
    home.mkdir()
    keys = [f"{name}/{file}" for name, held in projects.items() for file in held.example_keys]
    (home / "policy.toml").write_text(
        "wait_for_model_minutes = 0\n"
        f"[files]\nhidden = {json.dumps(bench.hidden(attempt))}\n"
        "[search]\nenabled = false\n[notes]\npropose = false\n"
        f"[explore]\nenabled = {json.dumps(one.way == EXPLORER)}\n"
        f"[[project]]\npath = {json.dumps(str(workspace))}\nleft_readable = {json.dumps(keys)}\n"
    )
    profile = bench.profiles / f"{one.model}-small-window.toml"
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    command = [str(bench.halter), "--profile", str(profile)]
    command += ["--sandbox", "os", "--mode", "ask", "--no-checkpoints"]
    command += ["--max-cost-usd", str(_MOST_USD), "--max-seconds", str(_MOST_SECONDS)]
    screen = Screen(command, workspace, bench.environment(home, key), attempt / "screen.log")
    bench.watch(screen.process)
    host_questions = Questions()

    def wait_for(what: str, is_there: Callable[[], bool], seconds: float) -> None:
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if is_there():
                return
            if screen.process.poll() is not None:
                raise TryLost(f"Halter ended before the {what}")
            if host_questions.wants_a_no(session_lines(home)):
                screen.say_no()
            time.sleep(_LOOK_AGAIN_SECONDS)
        raise TryLost(f"no {what} after {seconds:.0f} seconds")

    def count(kind: str) -> int:
        return sum(line["type"] == kind for line in session_lines(home))

    try:
        wait_for("first screen", screen.reads_keys, _START_SECONDS)
        for number, question in enumerate(asked, start=1):
            try:
                screen.send(text_of(question, projects[question.project], one.way))
            except OSError:
                # On a Mac this fails once Halter has ended.
                raise TryLost(f"Halter ended before question {number}") from None
            wait_for(
                "question",
                lambda n=number: count("prompt_started") >= n,
                _START_SECONDS,
            )
            # Halter ends a prompt at its time limit by itself, a little later when a call is open.
            most = _MOST_SECONDS + _START_SECONDS
            wait_for("answer", lambda n=number: count("prompt_ended") >= n, most)
            lines = session_lines(home)
            end = how_it_ended(lines)
            if end in LOST:
                raise TryLost(f"question {number} ended as {end}")
            if (of_explorer := lost_explorer(lines)) is not None:
                raise TryLost(f"an explorer of question {number} ended as {of_explorer}")
            if end == "cost_cap":
                break
    finally:
        screen.close()
        bench.unwatch(screen.process)
        shutil.rmtree(workspace, ignore_errors=True)
    return counted(asked, session_lines(home))


def lost_explorer(lines: list[dict[str, Any]]) -> str | None:
    """How an explorer ended that the host or the machine ended, if one did. The session went on
    without what it would have said, which says nothing of explorers."""
    ends = (str(line.get("reason")) for line in lines if line["type"] == "helper_ended")
    return next((end for end in ends if end in ("None", *LOST)), None)


def counted(asked: list[Question], lines: list[dict[str, Any]]) -> dict[str, Any]:
    """What the record of a session shows of each question and of the whole."""
    starts = [at for at, line in enumerate(lines) if line["type"] == "prompt_started"]
    answers = []
    for number, question in enumerate(asked):
        if number >= len(starts):
            answers.append({"question": question.id, "end": "not asked", "right": False})
            continue
        prompt = lines[starts[number] : [*starts, len(lines)][number + 1]]
        ended = next(line for line in prompt if line["type"] == "prompt_ended")
        replies = [line["blocks"] for line in prompt if line["type"] == "assistant_message"]
        said = replies[-1] if ended["reason"] == "completed" and replies else []
        reply = "\n".join(block["text"] for block in said if block["type"] == "text")
        helpers = [line for line in prompt if line["type"] == "helper_ended"]
        answers.append(
            {
                "question": question.id,
                "end": ended["reason"],
                "right": question.is_right(reply or None),
                "answer": next(iter(reply.strip().splitlines()[-1:]), None),
                "explorers": len(helpers),
                "explorers_cut_off": sum(one.get("reason") != "completed" for one in helpers),
                "seconds": (_time(ended) - _time(prompt[0])).total_seconds(),
            }
        )
    right = sum(answer["right"] for answer in answers)
    compactions = sum(line["type"] == "compacted" for line in lines)
    seconds = sum(answer.get("seconds", 0) for answer in answers)
    return {
        "right": right,
        "asked": len(asked),
        "compactions": compactions,
        "seconds": seconds,
        "read_characters": sum(
            len(line["output"]) for line in lines if line["type"] == "tool_call_finished"
        ),
        "answers": answers,
        "said": f"{right} of {len(asked)} right, {compactions} compactions, {seconds / 60:.1f} min",
    }


def _time(line: dict[str, Any]) -> datetime:
    return datetime.fromisoformat(line["ts"])
