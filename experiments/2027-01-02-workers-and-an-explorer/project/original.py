"""Writes what an original library makes of a text, which is what its port has to write.

Usage: python3 original.py LIBRARY MODE, with the text in UTF-8 on standard input.
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "python"))
# The parsers call themselves for each level of a text.
sys.setrecursionlimit(10_000)


def css_values(nodes: list) -> list:
    """The nodes of tinycss2 as lists, each with its type and serialized text first."""
    found = []
    for node in nodes:
        if node.type == "error":
            found.append([node.type, node.kind, node.message])
            continue
        one = [node.type, node.serialize()]
        for name in ("prelude", "content", "arguments", "value"):
            inner = getattr(node, name, None)
            if isinstance(inner, list):
                one.append([name, css_values(inner)])
        for name in (
            "lower_name",
            "lower_at_keyword",
            "lower_value",
            "important",
            "unit",
        ):
            if isinstance(getattr(node, name, None), (str, bool)):
                one.append([name, getattr(node, name)])
        found.append(one)
    return found


def css(mode: str, text: str) -> str:
    """A style sheet or a list of declarations as nodes, or a color as sRGB."""
    import tinycss2
    import tinycss2.color3

    if mode == "color":
        color = tinycss2.color3.parse_color(text)
        # Rounded, since the last digits of a float are not what is asked about.
        return json.dumps(
            color if color in (None, "currentColor") else [round(x, 6) for x in color]
        )
    parse = {
        "sheet": tinycss2.parse_stylesheet,
        "block": tinycss2.parse_blocks_contents,
    }[mode]
    return json.dumps(css_values(parse(text)), indent=1)


def sql(mode: str, text: str) -> str:
    """A statement laid out anew, or the tree of its tokens."""
    import sqlparse

    if mode == "reindent":
        return sqlparse.format(text, reindent=True, keyword_case="upper")

    def tree(token: "sqlparse.sql.Token") -> list:
        if token.is_group:
            return [type(token).__name__, [tree(inner) for inner in token.tokens]]
        return [str(token.ttype), token.value]

    return json.dumps([tree(statement) for statement in sqlparse.parse(text)], indent=1)


def markdown(mode: str, text: str) -> str:
    """The HTML of a text with the rules of CommonMark."""
    import commonmark

    return {"html": commonmark.commonmark}[mode](text)


LIBRARIES = {
    "css": (css, ["sheet", "block", "color"]),
    "sql": (sql, ["reindent", "tree"]),
    "markdown": (markdown, ["html"]),
}


def original(library: str, mode: str, text: str) -> str:
    """What the original writes. Raises what the original raises."""
    return LIBRARIES[library][0](mode, text)


if __name__ == "__main__":
    given = sys.stdin.buffer.read().decode()
    sys.stdout.buffer.write(original(sys.argv[1], sys.argv[2], given).encode())
