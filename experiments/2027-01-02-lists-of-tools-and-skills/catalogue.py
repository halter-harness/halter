"""The tools of the servers in servers.toml, the lists a model sees of them and the word search."""

import difflib
import hashlib
import json
import math
import re
import tomllib
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
SHA256 = "78fd367510e0e41c7cefb47c8c1d1c79a4684b50d36559a6c5c35cae25aac231"
MOST_LINE_CHARACTERS = 120
MOST_FOUND = 5

# Words that say nothing about what a tool does.
PASSED_OVER = frozenset(
    "a an the and or of to in on for with is are be it this that i my we our you your at by from "
    "as can could would should how what when which use using used need want help me please into "
    "not no do does have has if so its their them they will also all any each more than then "
    "these those should".split()
)
ENDINGS = ("ations", "ation", "ings", "ing", "ies", "ed", "es", "s")


@dataclass(frozen=True)
class Tool:
    """One tool of an MCP server, under the name that a model calls it by."""

    name: str
    server: str
    description: str
    input_schema: dict[str, Any]

    @property
    def line(self) -> str:
        """Its name and the first sentence of its description, at most 120 characters of it."""
        text = " ".join(self.description.split())
        sentence = re.match(r".+?[.!?](?=\s|$)", text)
        return f"{self.name}: {(sentence[0] if sentence else text)[:MOST_LINE_CHARACTERS]}"

    @property
    def definition(self) -> dict[str, Any]:
        """What a host gets when the tool is loaded in full."""
        return {
            "name": self.name,
            "description": self.description,
            "input_schema": self.input_schema,
        }


@dataclass(frozen=True)
class Catalogue:
    """The tools of each group of servers.toml and those of its other servers."""

    groups: dict[str, list[Tool]]
    others: list[Tool]

    def about_20(self, group: str) -> list[Tool]:
        """The tools of one group."""
        return self.groups[group]

    def about_200(self) -> list[Tool]:
        """The tools of all groups."""
        return [tool for tools in self.groups.values() for tool in tools]

    def about_1000(self) -> list[Tool]:
        """Every tool, with the servers of the groups spread evenly among the others."""
        servers: dict[str, list[Tool]] = {}
        for tool in [*self.about_200(), *self.others]:
            servers.setdefault(tool.server, []).append(tool)
        in_order = sorted(servers, key=lambda name: hashlib.sha256(name.encode()).hexdigest())
        return [tool for name in in_order for tool in servers[name]]


def catalogue_from(rows: Sequence[dict[str, Any]], servers: dict[str, Any]) -> Catalogue:
    """The tools that `servers` asks for, from the rows of the public catalogue."""
    by_package: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        by_package.setdefault(row["package"], []).append(row)

    def tools_of(packages: dict[str, str]) -> list[Tool]:
        return [
            Tool(
                f"{server}__{row['tool_name']}",
                server,
                row["tool_description"] or "",
                json.loads(row["input_schema"] or '{"type": "object"}'),
            )
            for server, package in packages.items()
            for row in by_package[package]
        ]

    groups = {name: tools_of(packages) for name, packages in servers["groups"].items()}
    return Catalogue(groups, tools_of(servers["others"]))


def read_catalogue(path: Path) -> Catalogue:
    """The tools from the downloaded catalogue. Raises ValueError when it is not the pinned one."""
    # Only a run reads the real catalogue, and the tests of this folder go without the package.
    import pyarrow.parquet

    if hashlib.sha256(path.read_bytes()).hexdigest() != SHA256:
        raise ValueError(f"{path} is not the catalogue that plan.toml names")
    rows = pyarrow.parquet.read_table(path).to_pylist()
    return catalogue_from(rows, tomllib.loads((HERE / "servers.toml").read_text()))


def list_text(way: str, tools: Sequence[Tool]) -> str:
    """The list of `tools` in the system prompt: `lines`, `names` or only the `servers`."""
    servers: dict[str, list[Tool]] = {}
    for tool in tools:
        servers.setdefault(tool.server, []).append(tool)
    parts = []
    for server, own in servers.items():
        if way == "servers":
            parts.append(f"{server}: {len(own)} tools")
        elif way == "names":
            parts.append(f"{server}: {', '.join(tool.name for tool in own)}")
        elif way == "lines":
            parts.append("\n".join([f"{server}:", *(f"- {tool.line}" for tool in own)]))
        else:
            raise ValueError(f"no way to list tools is called {way}")
    shown = {
        "servers": "The servers are below, without their tools.",
        "names": "Each server and the names of its tools are below.",
        "lines": "Each server and its tools are below, with what each tool does.",
    }[way]
    return (
        f"<mcp_tools>\nMCP servers give this session {len(tools)} more tools, for services that "
        f"the shell can't reach. {shown} Before you use one, load its definition with "
        "`find_tools`. Then run it with `call_tool`.\n" + "\n".join(parts) + "\n</mcp_tools>\n"
    )


FIND_AND_CALL = [
    {
        "name": "find_tools",
        "description": "Load the definitions of MCP tools. Give up to five exact tool names, or "
        "the name of a server to see all its tools, or a few English words for what the tool "
        "should do, which finds the five tools that fit best.",
        "input_schema": {
            "type": "object",
            "additionalProperties": False,
            "properties": {"query": {"type": "string"}},
            "required": ["query"],
        },
    },
    {
        "name": "call_tool",
        "description": "Run one MCP tool by its exact name, with the input that its definition "
        "asks for.",
        "input_schema": {
            "type": "object",
            "additionalProperties": False,
            "properties": {"name": {"type": "string"}, "input": {"type": "object"}},
            "required": ["name", "input"],
        },
    },
]


def words_of(text: str) -> list[str]:
    """The words of `text` that say something, in lower case and without their endings."""
    apart = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", text)
    words = re.findall(r"[a-z0-9]+", apart.lower())
    return [_stem(word) for word in words if word not in PASSED_OVER and len(word) > 1]


def _stem(word: str) -> str:
    for ending in ENDINGS:
        if word.endswith(ending) and len(word) - len(ending) >= 3:
            word = word[: -len(ending)]
            break
    # So that `issue` and `issues` are one word, and `delete` and `deleting` too.
    return word[:-1] if word.endswith("e") and len(word) > 3 else word


def best_five(tools: Sequence[Tool], query: str) -> list[Tool]:
    """The tools whose names and descriptions fit the words of `query` best (BM25).

    The words of a name count twice. A tool that shares no word with the query is never found.
    """
    texts = [
        Counter(words_of(tool.name.split("__", 1)[1]) * 2 + words_of(tool.description))
        for tool in tools
    ]
    lengths = [sum(text.values()) for text in texts]
    average = sum(lengths) / len(lengths)
    scores = [0.0] * len(tools)
    # Sorted, so that equal scores add up the same way in every run.
    for word in sorted(set(words_of(query))):
        holding = [at for at, text in enumerate(texts) if word in text]
        rarity = math.log(1 + (len(texts) - len(holding) + 0.5) / (len(holding) + 0.5))
        for at in holding:
            count = texts[at][word]
            scores[at] += (
                rarity * count * 2.2 / (count + 1.2 * (0.25 + 0.75 * lengths[at] / average))
            )
    best = sorted(range(len(tools)), key=lambda at: -scores[at])[:MOST_FOUND]
    return [tools[at] for at in best if scores[at] > 0]


def find(tools: Sequence[Tool], query: str) -> str:
    """What `find_tools` answers: exact names first, then a server's name, then the word search."""
    by_name = {tool.name: tool for tool in tools}
    asked = [part for part in re.split(r"[\s,;]+", query.strip()) if part]
    named = [by_name[part] for part in dict.fromkeys(asked) if part in by_name]
    if named:
        return _definitions(named[:MOST_FOUND])
    own = [tool for tool in tools if tool.server == query.strip().lower()]
    if own:
        return "\n".join([f"{own[0].server} has these tools:", *(f"- {it.line}" for it in own)])
    found = best_five(tools, query)
    if not found:
        return "No tool fits these words."
    return _definitions(found)


def _definitions(tools: Sequence[Tool]) -> str:
    return "\n".join(json.dumps(tool.definition, ensure_ascii=False) for tool in tools)


def no_such_tool(tools: Sequence[Tool], name: str) -> str:
    """What a call of a tool that doesn't exist gets, with the closest names."""
    close = difflib.get_close_matches(name, [tool.name for tool in tools], n=3, cutoff=0.3)
    return f"There is no tool {name}. The closest names: {', '.join(close) or 'none'}."
