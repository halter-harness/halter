"""The sessions about tools: which lists, which requests and what a pick is."""

import json
import tomllib
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import skill_lists
from catalogue import FIND_AND_CALL, Catalogue, Tool, find, list_text, no_such_tool
from hosts import Call
from made_up_project import STOREFRONT
from sessions import Pick, Session, Start, own_tool

HERE = Path(__file__).resolve().parent
PART = "tools"
OPEN_MODELS = ("qwen", "deepseek")
WAYS = ("full-20", "full-200", "lines-200", "lines-1000", "names-1000", "servers-1000")
SONNET_WAYS = ("full-20", "lines-1000", "servers-1000")
# The list of about 1,000 tools with a line each, beside a list of skills that is named after it.
WITH_SKILLS = "with-skills-"
MOST_WORSE_POINTS = 10
# What Halter adds to its system prompt when a session has more tools than its own two.
MORE_TOOLS = (
    "This session has more tools than those. The descriptions in your tool list say what each one\n"
    "does.\n"
)

type Json = dict[str, Any]


class ToolPart:
    """The 96 requests about tools, each with every list."""

    def __init__(self, catalogue: Catalogue) -> None:
        self.catalogue = catalogue
        listed = tomllib.loads((HERE / "tool-requests.toml").read_text())["requests"]
        self.requests: dict[str, Json] = {it["id"]: it for it in listed}
        self.halter: Json = json.loads((HERE / "halter.json").read_text())

    def compared(self) -> list[Session]:
        """Both open models with every list, twice, and Sonnet with three of them, once."""
        return [
            self._session(model, way, request, attempt)
            for attempt in (1, 2)
            for request in self.requests
            for model, ways in {
                "qwen": WAYS,
                "deepseek": WAYS,
                "sonnet": SONNET_WAYS if attempt == 1 else (),
            }.items()
            for way in ways
        ]

    def beside_skills(self, chosen: str) -> list[Session]:
        """Both open models with about 1,000 tools and the chosen list of 300 skills, once."""
        return [
            self._session(model, WITH_SKILLS + chosen, request, 1)
            for request in self.requests
            for model in OPEN_MODELS
        ]

    def first(self, chosen: str) -> list[Session]:
        """One request of each kind in every way that the full run has, and one of each group with
        its own tools in full, since a host can refuse the definition of a single tool."""
        asked = ("one-1", "several-1", "none-1")
        groups = {it["group"]: name for name, it in reversed(self.requests.items())}
        every = [*self.compared(), *self.beside_skills(chosen)]
        return [
            it
            for it in every
            if it.attempt == 1
            and (it.request in asked or (it.way == "full-20" and it.request in groups.values()))
        ]

    def _session(self, model: str, way: str, request: str, attempt: int) -> Session:
        group = self.requests[request]["group"] if way == "full-20" else ""
        return Session(PART, model, way, request, attempt, f"{model}/{way}/{group}")

    def start(self, session: Session) -> Start:
        """What the session starts with."""
        request = self.requests[session.request]
        beside = session.way.startswith(WITH_SKILLS)
        way, size = ("lines", "1000") if beside else session.way.split("-")
        tools = {
            "20": lambda: self.catalogue.about_20(request["group"]),
            "200": self.catalogue.about_200,
            "1000": self.catalogue.about_1000,
        }[size]()
        system = self.halter["system"] + MORE_TOOLS
        if way == "full":
            offered = [tool.definition for tool in tools]
        else:
            offered = FIND_AND_CALL
            system += "\n" + list_text(way, tools)
        text, skills = request["text"], {}
        if beside:
            # Each request keeps its own draw where a list of skills has one.
            asked = {"id": request["id"], "text": text}
            chosen = session.way.removeprefix(WITH_SKILLS)
            system += "\n" + skill_lists.block(chosen, 300, asked)
            text += skill_lists.hint(chosen, asked, 300)
            skills = {skill["name"]: skill["description"] for skill in skill_lists.SKILLS}
        invented: list[str] = []
        return Start(
            system,
            [*self.halter["tools"], *offered],
            text,
            lambda call: watch(call, tools, way != "full", invented, skills),
            request.get("accepted", []),
            invented,
        )


def watch(
    call: Call,
    tools: Sequence[Tool],
    listed: bool,
    invented: list[str],
    skills: Mapping[str, str],
) -> Pick | str:
    """The MCP tool that `call` runs, or what the call gives when it runs none.

    A call by a tool's real name counts also where the list asks for `call_tool`. A name that no
    tool has goes to `invented`.
    """
    own = own_tool(call, STOREFRONT, skills)
    if own is not None:
        return own
    name, given = call.name, call.input
    if listed and name == "find_tools":
        return find(tools, str((given or {}).get("query", "")))
    if listed and name == "call_tool":
        name = str((given or {}).get("name", ""))
        given = (given or {}).get("input")
        if not name:
            return "call_tool needs the name of a tool."
    for tool in tools:
        if tool.name == name:
            held = given if isinstance(given, dict) else {}
            required = tool.input_schema.get("required") or []
            return Pick((name,), tuple(key for key in required if key not in held))
    invented.append(name)
    return no_such_tool(tools, name)


def verdict(table: Json) -> Json:
    """Which list each open model gets, by the marks of plan.toml.

    A shorter list takes the place of a longer one when the 90% interval rules out that it is 10
    points worse or more. The list that is left passes when the same holds against 20 tools in full.
    """
    result = {}
    for model in OPEN_MODELS:
        ways, gaps = table[model]["ways"], table[model]["gaps"]

        def holds(one: str, other: str, gaps: Json = gaps) -> bool | None:
            apart = gaps.get(f"{one} minus {other}")
            return None if apart is None else apart["low"] > -MOST_WORSE_POINTS

        shortest = next(
            (way for way in ("servers-1000", "names-1000") if holds(way, "lines-1000")),
            "lines-1000",
        )
        unneeded = ways.get(shortest, {}).get("unneeded_pick_percent")
        in_full = gaps.get("full-200 minus lines-200")
        result[model] = {
            "shortest_list": shortest,
            "holds_at_1000": holds(shortest, "full-20"),
            "holds_at_200": holds("lines-200", "full-20"),
            "rarely_unneeded": None if unneeded is None else unneeded <= 5,
            "in_full_is_better_at_200": None if in_full is None else in_full["low"] > 0,
        }
    return result


PAIRS = (
    ("lines-200", "full-20"),
    ("full-200", "full-20"),
    ("full-200", "lines-200"),
    ("lines-1000", "full-20"),
    ("names-1000", "full-20"),
    ("servers-1000", "full-20"),
    ("names-1000", "lines-1000"),
    ("servers-1000", "lines-1000"),
)
