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
        for name in ("lower_name", "lower_at_keyword", "lower_value", "important", "unit"):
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
    parse = {"sheet": tinycss2.parse_stylesheet, "block": tinycss2.parse_blocks_contents}[mode]
    return json.dumps(css_values(parse(text)), indent=1)


def sql(mode: str, text: str) -> str:
    """A statement written anew, or the tree of its tokens."""
    import sqlparse

    if mode == "tree":

        def tree(token: "sqlparse.sql.Token") -> list:
            if token.is_group:
                return [type(token).__name__, [tree(inner) for inner in token.tokens]]
            return [str(token.ttype), token.value]

        return json.dumps([tree(statement) for statement in sqlparse.parse(text)], indent=1)
    options = {
        "reindent": {"reindent": True, "keyword_case": "upper"},
        "aligned": {"reindent_aligned": True, "identifier_case": "lower"},
        "short": {
            "strip_comments": True,
            "strip_whitespace": True,
            "use_space_around_operators": True,
        },
    }
    return sqlparse.format(text, **options[mode])


def js(mode: str, text: str) -> str:
    """A script, laid out in one of two styles."""
    import jsbeautifier

    options = jsbeautifier.default_options()
    if mode == "expanded":
        options.brace_style = "expand"
        options.indent_size = 2
        options.space_in_paren = True
        options.break_chained_methods = True
        options.wrap_line_length = 60
        options.comma_first = True
    return jsbeautifier.beautify(text, options)


def yaml(mode: str, text: str) -> str:
    """The events of a stream, or its documents written anew."""
    import yaml as original

    if mode == "events":
        return "\n".join(repr(event) for event in original.parse(text, original.SafeLoader))
    documents = list(original.safe_load_all(text))
    return original.safe_dump_all(documents, allow_unicode=True, width=60)


def markdown(mode: str, text: str) -> str:
    """HTML with the rules of CommonMark, or with tables, strikethrough and typography too."""
    from markdown_it import MarkdownIt

    if mode == "commonmark":
        return MarkdownIt("commonmark").render(text)
    return MarkdownIt("default", {"linkify": False, "typographer": True}).render(text)


def html(mode: str, text: str) -> str:
    """The tree of a document, or the document written anew."""
    import html5lib
    from html5lib import treebuilders

    if mode == "tree":
        builder = treebuilders.getTreeBuilder("etree")
        parser = html5lib.HTMLParser(tree=builder)
        parser.parse(text)
        return parser.tree.testSerializer(parser.tree.document._element)
    tree = html5lib.parse(text, treebuilder="etree")
    return html5lib.serialize(tree, tree="etree", alphabetical_attributes=True)


LIBRARIES = {
    "css": (css, ["sheet", "block", "color"]),
    "sql": (sql, ["reindent", "aligned", "short", "tree"]),
    "js": (js, ["default", "expanded"]),
    "yaml": (yaml, ["events", "dump"]),
    "markdown": (markdown, ["commonmark", "default"]),
    "html": (html, ["tree", "serialize"]),
}


def original(library: str, mode: str, text: str) -> str:
    """What the original writes. Raises what the original raises."""
    return LIBRARIES[library][0](mode, text)


if __name__ == "__main__":
    given = sys.stdin.buffer.read().decode()
    sys.stdout.buffer.write(original(sys.argv[1], sys.argv[2], given).encode())
