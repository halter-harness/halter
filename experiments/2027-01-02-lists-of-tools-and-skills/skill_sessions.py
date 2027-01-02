"""The sessions about skills: the lists, the requests, what a pick is and which list is chosen."""

import json
from pathlib import Path
from statistics import mean
from typing import Any

import skill_lists
from catalogue import FIND_AND_CALL, Catalogue, list_text
from counts import rates
from hosts import Call
from sessions import Pick, Session, Start, own_tool
from tool_sessions import MORE_TOOLS

HERE = Path(__file__).resolve().parent
PART = "skills"
OPEN_MODELS = ("qwen", "deepseek")
IN_FULL = "some-in-full"
BETTER_BY_POINTS = 5
# A list of 300 skills that is named after it, beside the list of about 1,000 tools.
WITH_TOOLS = "with-tools-"

type Json = dict[str, Any]


class SkillPart:
    """The 120 requests about skills and the lists of skill_lists.py."""

    def __init__(self, catalogue: Catalogue) -> None:
        self.catalogue = catalogue
        self.requests: dict[str, Json] = {it["id"]: it for it in skill_lists.read_requests()}
        self.halter: Json = json.loads((HERE / "halter.json").read_text())

    def compared(self) -> list[Session]:
        """Both open models with every list of 300 skills, twice."""
        return [
            self._session(model, f"{way}-300", request, attempt)
            for attempt in (1, 2)
            for request in self.requests
            for model in OPEN_MODELS
            for way in skill_lists.WAYS
        ]

    def frontier(self, chosen: str) -> list[Session]:
        """Sonnet with `some-in-full` and the chosen list, once."""
        return [
            self._session("sonnet", f"{way}-300", request, 1)
            for request, it in self.requests.items()
            if it["frontier"]
            for way in (IN_FULL, chosen)
        ]

    def fewer(self, chosen: str, size: int) -> list[Session]:
        """Both open models with the chosen list of `size` skills, on what needs a skill, twice."""
        return [
            self._session(model, f"{chosen}-{size}", request, attempt)
            for attempt in (1, 2)
            for request, it in self.requests.items()
            if "accepted" in it
            for model in OPEN_MODELS
        ]

    def beside_tools(self, chosen: str) -> list[Session]:
        """Both open models with the chosen list and the list of about 1,000 tools, once."""
        return [
            self._session(model, WITH_TOOLS + chosen, request, 1)
            for request in self.requests
            for model in OPEN_MODELS
        ]

    def first(self, chosen: str) -> list[Session]:
        """One request of each kind in every way that the full run has."""
        asked = [
            next(
                name for name, it in self.requests.items() if it["kind"] == kind and it["frontier"]
            )
            for kind in ("needs", "indirect", "none")
        ]
        every = [
            *self.compared(),
            *self.frontier(chosen),
            *self.fewer(chosen, 20),
            *self.fewer(chosen, 100),
            *self.beside_tools(chosen),
        ]
        return [it for it in every if it.request in asked and it.attempt == 1]

    def _session(self, model: str, way: str, request: str, attempt: int) -> Session:
        # Only these lists are the same for every request.
        shared = IN_FULL not in way and not way.endswith(("-20", "-100"))
        return Session(
            PART, model, way, request, attempt, f"{model}/{way}/{'' if shared else request}"
        )

    def start(self, session: Session) -> Start:
        """What the session starts with."""
        request = self.requests[session.request]
        beside = session.way.startswith(WITH_TOOLS)
        way, size = session.way.removeprefix(WITH_TOOLS), "300"
        if not beside:
            way, size = way.rsplit("-", 1)
        system, tools = self.halter["system"], self.halter["tools"]
        if beside:
            system += MORE_TOOLS + "\n" + list_text("lines", self.catalogue.about_1000())
            tools = [*tools, *FIND_AND_CALL]
        installed = skill_lists.installed(request, int(size))
        skills = {skill["name"]: skill["description"] for skill in installed}
        files = {path.removeprefix("/work/"): None for path in request.get("files", [])}
        return Start(
            f"{system}\n{skill_lists.block(way, int(size), request)}",
            tools,
            request["text"] + skill_lists.hint(way, request, int(size)),
            lambda call: watch(call, files, skills),
            request.get("accepted", []),
        )


def watch(call: Call, files: dict[str, str | None], skills: dict[str, str]) -> Pick | str:
    """The skills that `call` opens, or what the call gives when it opens none."""
    if call.name == "shell":
        opened = [
            name
            for name in skill_lists.opened(str((call.input or {}).get("command", "")))
            if name in skills
        ]
        if opened:
            return Pick(tuple(opened))
    own = own_tool(call, files, skills)
    if own is not None:
        return own
    # An MCP tool is never the answer to these requests, and a session goes on after one.
    return "This service can't be reached right now."


def searched(line: Json) -> bool:
    """Whether a session looked through the folder of skills without opening one."""
    commands = [
        str((call["input"] or {}).get("command", ""))
        for step in line["steps"]
        for call in step["calls"]
        if call["name"] == "shell"
    ]
    return line["pick"] is None and any(
        sign in command
        for command in commands
        for sign in ("HALTER_SKILLS", skill_lists.SKILLS_FOLDER)
    )


def chosen_way(lines: list[Json]) -> str:
    """The list for the later steps, by the share of right picks over both open models.

    It starts with `all-shortened`. `longer-list` and then `with-hint` take its place when they are
    at least 5 points better than the one chosen so far.
    """

    def right(way: str) -> float:
        shares = []
        for model in OPEN_MODELS:
            own = rates(
                it
                for it in lines
                if it["model"] == model and it["way"] == f"{way}-300" and it["needs"]
            )
            shares.append(100 * mean(own.values()) if own else 0.0)
        return mean(shares)

    chosen = "all-shortened"
    for way in ("longer-list", "with-hint"):
        # Rounded, since a share such as 11 of 20 has no exact value.
        if round(right(way) - right(chosen), 6) >= BETTER_BY_POINTS:
            chosen = way
    return chosen


def verdict(table: Json, chosen: str) -> Json:
    """Whether the chosen list passes on each open model, by the three marks of plan.toml."""
    result = {}
    for model in OPEN_MODELS:
        ways, gaps = table[model]["ways"], table[model]["gaps"]
        in_full = gaps.get(f"{chosen}-300 minus {IN_FULL}-300")
        few = gaps.get(f"{chosen}-300 minus {chosen}-20")
        unneeded = ways.get(f"{chosen}-300", {}).get("unneeded_pick_percent")
        result[model] = {
            "better_than_in_full": None
            if in_full is None
            else in_full["points"] >= 10 and in_full["low_95"] > 0,
            "holds_at_300": None if few is None else few["low"] > -10,
            "rarely_unneeded": None if unneeded is None else unneeded <= 5,
        }
    return result
