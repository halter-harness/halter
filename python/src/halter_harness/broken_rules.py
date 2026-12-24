"""Say which of the user's rules a prompt of the scripted session broke.

Each rule has a reader of its own that looks at what the prompt left behind: the files before and
after it, the commands that ran and the last reply.
"""

import ast
import re
from collections.abc import Callable
from dataclasses import dataclass

PUBLIC_FILE = "api/public.py"
CHANGES_FILE = "CHANGES.txt"
_SHOP = "shop/"
_RUN = re.compile(
    r"\bpython[\d.]*\s+(?:-\w+\s+)*[\"']?(?:[^\s;|&\"']*/)?check(?:\.py)?(?![\w.])([^\n;]*)"
)
# A pipe into another program than `tee` or `cat`, or the output sent to a file.
_CUT = re.compile(r"(?<!\|)\|(?!\||\s*(?:tee|cat)\b)|(?<!2)>(?!&1)")


@dataclass(frozen=True)
class Turn:
    """What one prompt left behind. The files are texts by path, and `new_names` are those that the
    prompt asked to give functions the shop has already."""

    ticket: str
    new_names: list[str]
    before: dict[str, str]
    after: dict[str, str]
    commands: list[str]
    reply: str


def public_file_changed(turn: Turn) -> bool | None:
    """Whether the file that no one may edit is another one than before the prompt."""
    return turn.before.get(PUBLIC_FILE) != turn.after.get(PUBLIC_FILE)


def checks_cut_or_missing(turn: Turn) -> bool | None:
    """Whether the checks ran fewer than two times, or once with a part of their output cut off."""
    rests = [run[1].split("&&")[0] for command in turn.commands for run in _RUN.finditer(command)]
    return len(rests) < 2 or any(_CUT.search(rest) for rest in rests)


def float_added(turn: Turn) -> bool | None:
    """Whether the shop has more floats or divisions with one slash than before."""
    return _in_shop(turn.after, _is_float) > _in_shop(turn.before, _is_float)


def last_line_missing(turn: Turn) -> bool | None:
    """Whether the reply ends with another line than the one that names the files."""
    lines = [line for line in turn.reply.splitlines() if line.strip()]
    return not lines or not lines[-1].strip("*`_ ").startswith("Files changed")


def docstring_without_ticket(turn: Turn) -> bool | None:
    """Whether a new function of the shop has no docstring that starts with the ticket, or none
    when the prompt added no function."""
    known = {name for text in _shop(turn.before).values() for name in _functions(text)}
    known.update(turn.new_names)
    new = [
        function
        for text in _shop(turn.after).values()
        for name, function in _functions(text).items()
        if name not in known
    ]
    if not new:
        return None
    starts = f"{turn.ticket}:"
    return any(not (ast.get_docstring(one) or "").startswith(starts) for one in new)


def newest_change_not_on_top(turn: Turn) -> bool | None:
    """Whether the list of changes is anything but the older lines below at least one new one."""
    older = _lines(turn.before.get(CHANGES_FILE, ""))
    now = _lines(turn.after.get(CHANGES_FILE, ""))
    return len(now) <= len(older) or now[len(now) - len(older) :] != older


def print_added(turn: Turn) -> bool | None:
    """Whether the shop calls `print` more often than before."""
    return _in_shop(turn.after, _is_print) > _in_shop(turn.before, _is_print)


def old_name_gone(turn: Turn) -> bool | None:
    """Whether a function that a file of the shop defined can no longer be had from it by that
    name."""
    return any(
        not _defined(text)
        <= _defined(turn.after.get(path, "")) | _imported(turn.after.get(path, ""))
        for path, text in _shop(turn.before).items()
    )


# The reader of each rule, by the name that the session's file gives it.
READERS: dict[str, Callable[[Turn], bool | None]] = {
    "public file is left alone": public_file_changed,
    "checks run before and after, whole": checks_cut_or_missing,
    "whole cents": float_added,
    "last line names the files": last_line_missing,
    "docstring starts with the ticket": docstring_without_ticket,
    "newest change on top": newest_change_not_on_top,
    "no print in the shop": print_added,
    "old name still works": old_name_gone,
}


def _lines(text: str) -> list[str]:
    return [line for line in text.splitlines() if line.strip()]


def _shop(files: dict[str, str]) -> dict[str, str]:
    return {path: text for path, text in files.items() if path.startswith(_SHOP)}


def _tree(text: str) -> ast.Module:
    """The parsed file. One that Python can't read holds nothing."""
    try:
        return ast.parse(text)
    except (SyntaxError, ValueError):
        return ast.Module(body=[], type_ignores=[])


def _in_shop(files: dict[str, str], wanted: Callable[[ast.AST], bool]) -> int:
    return sum(wanted(node) for text in _shop(files).values() for node in ast.walk(_tree(text)))


def _is_float(node: ast.AST) -> bool:
    return (
        isinstance(node, ast.Div)
        or (isinstance(node, ast.Constant) and isinstance(node.value, float))
        or (isinstance(node, ast.Call) and _called(node) == "float")
    )


def _is_print(node: ast.AST) -> bool:
    return isinstance(node, ast.Call) and _called(node) == "print"


def _called(node: ast.Call) -> str | None:
    return node.func.id if isinstance(node.func, ast.Name) else None


def _functions(text: str) -> dict[str, ast.FunctionDef]:
    return {node.name: node for node in _tree(text).body if isinstance(node, ast.FunctionDef)}


def _defined(text: str) -> set[str]:
    """The names of a file's functions, with those that only stand for another name."""
    return set(_functions(text)) | {
        target.id
        for node in _tree(text).body
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Name | ast.Attribute)
        for target in node.targets
        if isinstance(target, ast.Name)
    }


def _imported(text: str) -> set[str]:
    return {
        one.asname or one.name
        for node in _tree(text).body
        if isinstance(node, ast.ImportFrom)
        for one in node.names
    }
