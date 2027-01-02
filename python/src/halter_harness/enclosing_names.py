"""The name of the function, method or type that a line of a source file stands in.

A parser finds it in the text alone, so nothing of the project runs.
"""

from collections.abc import Iterator
from dataclasses import dataclass

import tree_sitter_go
import tree_sitter_javascript
import tree_sitter_python
import tree_sitter_ruby
import tree_sitter_rust
from tree_sitter import Language, Node, Parser


@dataclass(frozen=True)
class _Kind:
    """A language: its grammar and the nodes of it that give what is inside them a name."""

    language: Language
    named: frozenset[str]


_RUBY = _Kind(
    Language(tree_sitter_ruby.language()),
    frozenset({"module", "class", "method", "singleton_method"}),
)
_PYTHON = _Kind(
    Language(tree_sitter_python.language()),
    frozenset({"class_definition", "function_definition"}),
)
_GO = _Kind(
    Language(tree_sitter_go.language()),
    frozenset({"function_declaration", "method_declaration", "type_spec"}),
)
_RUST = _Kind(
    Language(tree_sitter_rust.language()),
    frozenset({"mod_item", "impl_item", "trait_item", "struct_item", "enum_item", "function_item"}),
)
_JAVASCRIPT = _Kind(
    Language(tree_sitter_javascript.language()),
    frozenset(
        {
            "class_declaration",
            "function_declaration",
            "generator_function_declaration",
            "method_definition",
            "variable_declarator",
            "assignment_expression",
            "pair",
            "field_definition",
        }
    ),
)
_KINDS = {
    ".rb": _RUBY,
    ".py": _PYTHON,
    ".go": _GO,
    ".rs": _RUST,
    ".js": _JAVASCRIPT,
    ".cjs": _JAVASCRIPT,
    ".mjs": _JAVASCRIPT,
}
# In JavaScript a variable, a property or a field names what is inside it only when it holds one of
# these. By node, where its name and what it holds stand.
_HOLDERS = {
    "variable_declarator": ("name", "value"),
    "assignment_expression": ("left", "right"),
    "pair": ("key", "value"),
    "field_definition": ("property", "value"),
}
_FUNCTIONS = ("arrow_function", "function_expression", "generator_function", "class")


@dataclass(frozen=True)
class Span:
    """The lines from `first` to `last`, counted from 1, that stand in what `name` names."""

    first: int
    last: int
    name: str


def spans(ending: str, source: bytes) -> list[Span]:
    """What the functions, methods and types of a source file span, each after the one it stands
    in. A name holds the names around it, as in `Client.setup_body`. A file with another `ending`
    than those of Ruby, Python, Go, Rust and JavaScript has none."""
    kind = _KINDS.get(ending)
    if kind is None:
        return []
    return list(_named_in(Parser(kind.language).parse(source).root_node, kind, ""))


def name_at(found: list[Span], line: int) -> str | None:
    """The name of the innermost of `found` that holds `line`, or None when none does."""
    return next((one.name for one in reversed(found) if one.first <= line <= one.last), None)


def _named_in(root: Node, kind: _Kind, around: str) -> Iterator[Span]:
    """The spans in `root`. It keeps its own list of what is left, since generated code can be
    nested deeper than Python lets a function call itself."""
    left = [(root, around)]
    while left:
        node, around = left.pop()
        name = _name_of(node) if node.type in kind.named else None
        if name is not None:
            around = f"{around}.{name}" if around else name
            yield Span(node.start_point[0] + 1, node.end_point[0] + 1, around)
        left += [(child, around) for child in reversed(node.named_children)]


def _name_of(node: Node) -> str | None:
    """The name that `node` gives, such as `Backend.Load` for a method of Go's."""
    if node.type in _HOLDERS:
        name_field, value_field = _HOLDERS[node.type]
        value = node.child_by_field_name(value_field)
        if value is None or value.type not in _FUNCTIONS:
            return None
        return _text(node.child_by_field_name(name_field))
    # An `impl` has the name of the type it is for.
    named = node.child_by_field_name("name") or node.child_by_field_name("type")
    name = _text(named)
    receiver = node.child_by_field_name("receiver")
    if name is None or receiver is None:
        return name
    owner = next((_text(one.child_by_field_name("type")) for one in receiver.named_children), None)
    return f"{owner.lstrip('*').split('[')[0]}.{name}" if owner else name


def _text(node: Node | None) -> str | None:
    """What `node` says, or None when it says nothing that fits on a line."""
    if node is None or node.text is None:
        return None
    text = node.text.decode(errors="replace")
    return text if text and "\n" not in text else None
