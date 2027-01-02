"""Asks three models to pick tools and skills from lists of different sizes, and counts the picks.

Run it from the repository's root, with DEEPSEEK_API_KEY, DEEPINFRA_API_KEY and ANTHROPIC_API_KEY in
the environment:

    uv run --project python --with pyarrow==27.0.0 python \\
        experiments/2027-01-02-lists-of-tools-and-skills/measure.py first RESULTS

`first` runs a few requests in every way, for about a dollar or less. It says whether the full run
can start and what that will cost. `full` in its place does the same when nothing has run yet, then
runs everything, and goes on where it stopped when it is started again. RESULTS is a folder that
gets every answer, the costs, results.json and results-lists-of-tools-and-skills.tar.gz.

Nothing that a model writes is ever run. The program stops before its caps, $13 for the tools and $8
for the skills, and runs only outside DeepSeek's peak hours.
"""

import argparse
import json
import os
import sys
import tarfile
import threading
import tomllib
import urllib.request
from collections import defaultdict
from collections.abc import Callable, Mapping
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from statistics import mean
from typing import Any

import skill_lists
import skill_sessions
import tool_sessions
from catalogue import Catalogue, read_catalogue
from counts import table
from hosts import Chat, Messages, NotNow, Purse, Reply, ask, trusting_certifi
from json_lines import whole_lines
from sessions import Session, run
from skill_sessions import SkillPart
from tool_sessions import ToolPart

HERE = Path(__file__).resolve().parent
CATALOGUE_URL = (
    "https://huggingface.co/datasets/automatelab/mcp-servers-tool-catalog/resolve/"
    "ecfdf88cc69e8ac0b7209b1d2697ae6cd0fe54c3/data/tools.parquet"
)
CAPS_USD = {"tools": 13.0, "skills": 8.0}
AT_ONCE = 16
# The last steps of the full run, which it can go without: the list of 100 skills, and both lists.
OPTIONAL_STEPS = (5, 6, 7)
# With every try running into its time limit and every wait between them it is 21 minutes.
LONGEST_CALL = timedelta(minutes=30)
# A wrong key or an empty account refuses every call, so nothing more is asked.
NO_ACCESS = (401, 402, 403)
NAME = "results-lists-of-tools-and-skills"

type Json = dict[str, Any]


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


def near_peak(now: datetime) -> bool:
    """Whether a call that starts at `now` could run while DeepSeek charges its peak prices."""
    return is_peak(now) or is_peak(now + LONGEST_CALL)


@dataclass
class Run:
    """A run that keeps its answers in `folder` and can be carried on."""

    folder: Path
    models: dict[str, Json]
    keys: dict[str, str]
    parts: dict[str, ToolPart | SkillPart]
    now: Callable[[], datetime] = lambda: datetime.now(UTC)
    wait: Callable[[float], None] | None = None
    say: Callable[[str], None] = print
    lines: dict[str, Json] = field(default_factory=dict)
    purses: dict[str, Purse] = field(default_factory=dict)
    # Why no more sessions start, once something stopped them.
    stopped: str = ""
    # The parts whose next call could pass their cap. The other part goes on.
    at_cap: set[str] = field(default_factory=set)
    # The steps of the full run that would have passed their cap.
    left_out: list[int] = field(default_factory=list)
    _lock: threading.Lock = field(default_factory=threading.Lock)

    def __post_init__(self) -> None:
        self.folder.mkdir(parents=True, exist_ok=True)
        self.purses = {
            part: Purse(self.folder / f"cost-{part}.jsonl", cap) for part, cap in CAPS_USD.items()
        }
        for line in whole_lines(self.answers):
            self.lines[line["id"]] = line

    @property
    def answers(self) -> Path:
        """The file with one line for each session."""
        return self.folder / "answers.jsonl"

    def of(self, part: str) -> list[Json]:
        """The answers of one part."""
        return [line for line in self.lines.values() if line["part"] == part]

    def chosen(self) -> str:
        """The list of skills that the later steps use."""
        return skill_sessions.chosen_way(self.of("skills"))

    def passes_a_cap(self, more_usd: dict[str, float]) -> bool:
        """Whether spending this much more on each part would bring one past its cap."""
        return any(
            purse.spent_usd + more_usd[part] > purse.cap_usd for part, purse in self.purses.items()
        )

    def refused_ways(self) -> set[tuple[str, str, str]]:
        """The lists that a host refused and never took, which aren't sent to it again."""
        outcomes = defaultdict(set)
        for line in self.lines.values():
            outcomes[line["part"], line["model"], line["way"]].add(line["outcome"] == "refused")
        return {way for way, refused in outcomes.items() if refused == {True}}

    def go(self, sessions: list[Session]) -> bool:
        """Runs the sessions that have no answer yet. Says whether nothing kept one from running.

        A session that was lost is asked once more. The first session with each start runs before
        the others that share it, so that these find it in the host's cache.
        """
        for lost_again in (False, True):
            refused = self.refused_ways()
            waiting = [
                it
                for it in sessions
                if (it.part, it.model, it.way) not in refused
                and (
                    it.id not in self.lines
                    or (lost_again and self.lines[it.id]["outcome"] == "lost")
                )
            ]
            leading = list({it.shared_start: it for it in reversed(waiting)}.values())[::-1]
            ids = {it.id for it in leading}
            for batch in (leading, [it for it in waiting if it.id not in ids]):
                with ThreadPoolExecutor(AT_ONCE) as pool:
                    list(pool.map(self._one, batch))
        return not self.stopped and not any(it.part in self.at_cap for it in sessions)

    def _one(self, session: Session) -> None:
        if self.stopped or session.part in self.at_cap:
            return
        model = self.models[session.model]
        purse = self.purses[session.part]
        part = self.parts[session.part]
        request = part.requests[session.request]
        extra = {} if self.wait is None else {"wait": self.wait}

        def asking(talk: Chat | Messages) -> Reply:
            if near_peak(self.now()):
                self.stopped = "DeepSeek's peak prices start soon or are on."
                raise NotNow
            return ask(talk, self.keys[model["key_name"]], purse, **extra)

        record = run(part.start(session), model, asking)
        if record is None and self.stopped:
            return
        if record is None:
            self.at_cap.add(session.part)
            return
        if record.get("status") in NO_ACCESS:
            self.stopped = f"{session.model}'s host gives no access: {record['problem']}"
            return
        line = {
            "id": session.id,
            "part": session.part,
            "model": session.model,
            "way": session.way,
            "request": session.request,
            "kind": request.get("kind") or kind_of(request),
            "needs": "accepted" in request,
            **record,
        }
        with self._lock:
            self.lines[session.id] = line
            with self.answers.open("a") as out:
                out.write(json.dumps(line, ensure_ascii=False) + "\n")
            if len(self.lines) % 100 == 0:
                spent = sum(it.spent_usd for it in self.purses.values())
                self.say(f"{len(self.lines)} sessions answered, ${spent:.2f} spent")


def kind_of(request: Json) -> str:
    """The kind of a request about tools, and whether it names the service."""
    kind = request["id"].split("-")[0]
    if kind == "none":
        return kind
    return f"{kind}, {'named' if request['named'] else 'not named'}"


def results(it: Run) -> Json:
    """All counts, gaps and verdicts so far, with what was spent."""
    chosen = it.chosen()
    tools = table(
        it.of("tools"),
        [*tool_sessions.PAIRS, (tool_sessions.WITH_SKILLS + chosen, "lines-1000")],
    )
    skills = table(
        it.of("skills"),
        [
            *((f"{way}-300", f"{skill_sessions.IN_FULL}-300") for way in skill_lists.WAYS[1:]),
            (f"{chosen}-300", f"{chosen}-20"),
            (f"{chosen}-300", f"{chosen}-100"),
            (skill_sessions.WITH_TOOLS + chosen, f"{chosen}-300"),
        ],
    )
    for model, own in skills.items():
        for way, counts in own["ways"].items():
            counts["searched_only"] = sum(
                skill_sessions.searched(line)
                for line in it.of("skills")
                if line["model"] == model and line["way"] == way
            )
    every = all(model in part for part in (tools, skills) for model in tool_sessions.OPEN_MODELS)
    return {
        "spent_usd": {part: round(purse.spent_usd, 4) for part, purse in it.purses.items()},
        "stopped": it.stopped,
        "at_cap": sorted(it.at_cap),
        "steps_left_out": it.left_out,
        "tools": tools,
        "skills": skills,
        "chosen_list_of_skills": chosen,
        "verdicts": {
            "tools": tool_sessions.verdict(tools),
            "skills": skill_sessions.verdict(skills, chosen),
        }
        if every
        else None,
    }


def steps(it: Run) -> list[Callable[[], list[Session]]]:
    """The steps of the full run in their order. What the cap cuts off is cut from the end."""
    tools, skills = it.parts["tools"], it.parts["skills"]
    assert isinstance(tools, ToolPart) and isinstance(skills, SkillPart)
    return [
        tools.compared,
        skills.compared,
        lambda: skills.frontier(it.chosen()),
        lambda: skills.fewer(it.chosen(), 20),
        lambda: skills.fewer(it.chosen(), 100),
        lambda: tools.beside_skills(it.chosen()),
        lambda: skills.beside_tools(it.chosen()),
    ]


def expected_usd(it: Run, sessions: list[Session]) -> dict[str, float]:
    """What those of `sessions` that have no answer yet will cost each part, by the mean of the
    answered ones with the same model and list, or with the same model where the list is new."""
    known = defaultdict(list)
    for line in it.lines.values():
        usd = sum(step["usd"] for step in line["steps"])
        known[line["part"], line["model"], line["way"]].append(usd)
        known[line["part"], line["model"]].append(usd)
    total = dict.fromkeys(CAPS_USD, 0.0)
    for session in sessions:
        costs = known.get((session.part, session.model, session.way)) or known.get(
            (session.part, session.model)
        )
        if session.id not in it.lines and costs:
            total[session.part] += mean(costs)
    return total


def first_sessions(it: Run) -> list[Session]:
    """A few requests in every way."""
    tools, skills = it.parts["tools"], it.parts["skills"]
    assert isinstance(tools, ToolPart) and isinstance(skills, SkillPart)
    return [*tools.first("all-shortened"), *skills.first("all-shortened")]


def first(it: Run) -> int:
    """Runs a few requests in every way, and says whether the full run can start."""
    it.go(first_sessions(it))
    problems = [it.stopped] if it.stopped else []
    for line in it.lines.values():
        if line["outcome"] in ("refused", "lost"):
            problems.append(f"{line['id']}: {line['outcome']}, {line['problem']}")
    for model in it.models:
        if not any(line["pick"] for line in it.lines.values() if line["model"] == model):
            problems.append(f"{model} never picked a tool or a skill")
    more = dict.fromkeys(CAPS_USD, 0.0)
    for number, step in enumerate(steps(it), 1):
        expected = expected_usd(it, step())
        if it.passes_a_cap({part: more[part] + usd for part, usd in expected.items()}):
            it.say(f"Step {number} of the full run would pass its cap, so it would be left out.")
            if number not in OPTIONAL_STEPS:
                problems.append(f"the full run can't go without step {number}")
        else:
            more = {part: more[part] + usd for part, usd in expected.items()}
    for part, purse in it.purses.items():
        it.say(
            f"{part}: ${purse.spent_usd:.2f} spent, about ${more[part]:.2f} more for the full "
            f"run, cap ${purse.cap_usd:.0f}"
        )
    for problem in problems:
        it.say(f"Problem: {problem}")
    it.say("The full run can NOT start yet." if problems else "The full run can start.")
    return 1 if problems else 0


def full(it: Run) -> int:
    """Runs every step until all is answered or something stops it.

    It starts with what `first` does and ends there when that finds a problem. A step that would
    pass its cap is left out whole, since half of one answers nothing.
    """
    if it.lines.keys() <= {session.id for session in first_sessions(it)} and first(it):
        return 1
    for number, step in enumerate(steps(it), 1):
        sessions = step()
        if it.passes_a_cap(expected_usd(it, sessions)):
            it.left_out.append(number)
            it.say(f"Step {number} is left out, since it would pass its cap.")
        elif not it.go(sessions):
            if it.stopped:
                it.say(f"Stopped: {it.stopped}")
                return 1
            it.say(f"Step {number} ended early, at the cap for the {' and '.join(it.at_cap)}.")
    cut = it.left_out or it.at_cap
    it.say("Everything else is answered." if cut else "Everything is answered.")
    return 0


def pack(it: Run) -> Path:
    """Writes results.json and packs it with the answers and the costs."""
    (it.folder / "results.json").write_text(json.dumps(results(it), indent=2) + "\n")
    packed = it.folder / f"{NAME}.tar.gz"
    with tarfile.open(packed, "w:gz") as out:
        for name in ("results.json", "answers.jsonl", "cost-tools.jsonl", "cost-skills.jsonl"):
            if (it.folder / name).exists():
                out.add(it.folder / name, f"{NAME}/{name}", filter=_without_owner)
    return packed


def _without_owner(file: tarfile.TarInfo) -> tarfile.TarInfo:
    """Takes out the name of the account that made the file, since the archive is passed on."""
    return file.replace(uid=0, gid=0, uname="", gname="", deep=False)


def catalogue_in(folder: Path) -> Catalogue:
    """The public catalogue of tools, downloaded into `folder` once."""
    path = folder / "tools.parquet"
    if not path.exists():
        folder.mkdir(parents=True, exist_ok=True)
        part = path.with_suffix(".part")
        with urllib.request.urlopen(
            CATALOGUE_URL, timeout=60, context=trusting_certifi()
        ) as response:
            part.write_bytes(response.read())
        part.rename(path)
    return read_catalogue(path)


def keys_in(environment: Mapping[str, str], models: dict[str, Json]) -> dict[str, str]:
    """The keys of the models' hosts. Ends the program when one isn't set."""
    names = {model["key_name"] for model in models.values()}
    missing = sorted(name for name in names if not environment.get(name))
    if missing:
        sys.exit(f"Not set: {', '.join(missing)}. Nothing was asked.")
    return {name: environment[name] for name in names}


def main() -> int:
    """Runs `first` or `full` and packs what there is."""
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("command", choices=["first", "full"])
    parser.add_argument("results", type=Path)
    options = parser.parse_args()

    models = tomllib.loads((HERE / "models.toml").read_text())
    keys = keys_in(os.environ, models)
    if near_peak(datetime.now(UTC)):
        sys.exit("DeepSeek's peak prices start soon or are on. Nothing was asked.")
    catalogue = catalogue_in(options.results)
    it = Run(
        options.results,
        models,
        keys,
        {"tools": ToolPart(catalogue), "skills": SkillPart(catalogue)},
    )
    status = {"first": first, "full": full}[options.command](it)
    print(f"Results: {pack(it)}")
    return status


if __name__ == "__main__":
    sys.exit(main())
