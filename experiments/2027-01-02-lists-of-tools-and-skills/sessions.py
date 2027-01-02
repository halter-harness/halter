"""One session: a model gets a request and a list, and runs until its first pick."""

from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from typing import Any

import made_up_project
from hosts import Call, Chat, Lost, Messages, NotNow, Refused, Reply, conversation

MOST_CALLS = 6
MOST_TEXT_CHARACTERS = 600
NO_OBJECT = "The input of this call is not a JSON object, so nothing was done."

type Json = dict[str, Any]


@dataclass(frozen=True)
class Session:
    """One try of one request with one list and one model."""

    part: str
    model: str
    way: str
    request: str
    attempt: int
    # Sessions with the same one start with the same words, which a host then has in its cache.
    shared_start: str

    @property
    def id(self) -> str:
        """Its name in the answers."""
        return f"{self.part}/{self.model}/{self.way}/{self.request}/{self.attempt}"


@dataclass(frozen=True)
class Pick:
    """What one call of a model went for: a tool, or the skills that the command opens."""

    names: tuple[str, ...]
    # The inputs that its definition requires and the call left out.
    missing: tuple[str, ...] = ()


@dataclass
class Start:
    """What a session starts with, and what each of its calls gives."""

    system: str
    tools: list[Json]
    text: str
    # Gives the pick that a call makes, or else the call's result.
    watch: Callable[[Call], Pick | str]
    # What is right as a pick. Nothing is when the request needs none.
    accepted: list[str]
    invented: list[str] = field(default_factory=list)


def own_tool(call: Call, files: Mapping[str, str | None], skills: Mapping[str, str]) -> str | None:
    """What one of Halter's own two tools gives, or None when the call is for another."""
    given = call.input or {}
    if call.name == "shell":
        return made_up_project.run(str(given.get("command", "")), files, skills)
    if call.name == "edit":
        return made_up_project.edit(given, files)
    return None


def run(start: Start, model: Json, ask: Callable[[Chat | Messages], Reply]) -> Json | None:
    """The record of a session that ran until its first pick, its last word or six replies.

    All that a reply picks counts together, since its calls are made at once. `outcome` is one of:

      right     one of the picks is accepted, or none was needed and none was made
      wrong     only other picks, or any at all when none was needed
      none      no pick, though the request needs one
      cut off   a reply reached its limit of tokens before a pick
      refused   the host refused the request, as with a list that is too long for it
      lost      no usable reply came

    None means that its next call could not be made. What it had cost by then is in the purse.
    """
    talk = conversation(model, start.system, start.tools, start.text)
    steps: list[Json] = []
    record: Json = {"outcome": "none", "pick": None, "steps": steps, "invented": start.invented}
    if not start.accepted:
        record["outcome"] = "right"
    while len(steps) < MOST_CALLS:
        try:
            reply = ask(talk)
        except NotNow:
            return None
        except Refused as error:
            return record | {"outcome": "refused", "problem": str(error), "status": error.status}
        except Lost as error:
            return record | {"outcome": "lost", "problem": str(error)}
        steps.append(
            {
                "text": reply.text[:MOST_TEXT_CHARACTERS],
                "calls": [{"name": call.name, "input": call.input} for call in reply.calls],
                "tokens": reply.tokens,
                "usd": reply.cost_usd,
            }
        )
        results: dict[str, str] = {}
        picks: list[Pick] = []
        for call in reply.calls:
            seen = NO_OBJECT if call.input is None else start.watch(call)
            if isinstance(seen, Pick):
                picks.append(seen)
            else:
                results[call.id] = seen
        if picks:
            names = [name for pick in picks for name in pick.names]
            return record | {
                "outcome": "wrong" if set(start.accepted).isdisjoint(names) else "right",
                "pick": names,
                "missing": [key for pick in picks for key in pick.missing],
            }
        if reply.cut_off:
            return record | {"outcome": "cut off"}
        if not results:
            return record
        talk.answer(results)
    return record
