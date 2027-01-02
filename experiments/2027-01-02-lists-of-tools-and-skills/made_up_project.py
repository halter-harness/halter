"""Stand-ins for Halter's own two tools, `shell` and `edit`. Nothing is ever run or written."""

import re
import shlex
from collections.abc import Mapping, Sequence
from pathlib import PurePosixPath
from typing import Any

# The files of the requests about tools. A file of None is there, but what it holds is left out.
STOREFRONT: dict[str, str | None] = {
    "README.md": "# Storefront\n\nA small shop in Python. It adds up carts and mails receipts.\n"
    "Run the tests with `python -m pytest`.\n",
    "pyproject.toml": '[project]\nname = "storefront"\nversion = "2.3.0"\n'
    'requires-python = ">=3.12"\n',
    "src/cart.py": '"""Adds up a cart."""\n\n\ndef total(prices):\n'
    "    return sum(round(price, 2) for price in prices)\n",
    "src/mail.py": '"""Mails receipts."""\n\n# Customers recieve one mail for each order.\n\n\n'
    'def receipt(order):\n    return f"Thank you for order {order}."\n',
    "tests/test_cart.py": "from src.cart import total\n\n\ndef test_total():\n"
    "    assert total([1.25, 2.50]) == 3.75\n",
}
LISTS = {"ls", "find", "tree", "grep", "rg", "wc", "du", "file", "stat"}
READS = {"cat", "head", "tail", "sed", "awk", "less"}
QUIET = {"cd", "echo", "pwd", "mkdir", "cp", "mv", "rm", "test", "[", "set", "export", "touch"}
INTERPRETERS = {"python", "python3", "node", "npm", "pip", "pip3", "uv", "bash", "sh", "make"}
SKILLS_FOLDER = "/home/user/.halter/skills"
LEFT_OUT = "(contents left out in this test)"


def run(command: str, files: Mapping[str, str | None], skills: Sequence[str] = ()) -> str:
    """What `shell` answers to `command` in a folder with `files` and a folder of `skills`.

    A command that looks for files sees their names, and one that reads a file sees what is in it.
    A program that could reach a service behind an MCP server is not installed.
    """
    program = _program(command)
    if "pytest" in command or "unittest" in command:
        return "exit code 0\n1 passed in 0.02s"
    if program == "git":
        return "exit code 0\nOn branch main\nnothing to commit, working tree clean"
    if program in INTERPRETERS:
        return "exit code 0\n(output left out in this test)"
    if program in QUIET:
        # What such a command starts with says nothing, as in `cd src && ls`.
        rest = re.split(r"&&|;|\n", command, maxsplit=1)
        if len(rest) > 1 and rest[1].strip():
            return run(rest[1], files, skills)
        # An empty line would say that there are no skills.
        asked = program == "echo" and "HALTER_SKILLS" in command
        return f"exit code 0\n{SKILLS_FOLDER if asked else ''}"
    if program not in LISTS | READS:
        return f"exit code 127\nbash: {program}: command not found"
    if "HALTER_SKILLS" in command:
        return "exit code 0\n" + "\n".join(skills)
    named = [path for path in files if _names(command, path)]
    if named and program not in {"ls", "find", "tree"}:
        held = [LEFT_OUT if files[path] is None else str(files[path]) for path in named]
        return "exit code 0\n" + "\n".join(held)
    if program in LISTS:
        return "exit code 0\n" + "\n".join(named or files)
    return "exit code 1\nNo such file or directory"


def edit(given: Mapping[str, Any], files: Mapping[str, str | None]) -> str:
    """What `edit` answers. The files stay as they are, since a session ends before it matters."""
    path = str(given.get("path", ""))
    if not given.get("old_text"):
        return f"{path} was created"
    held = next((text for name, text in files.items() if _names(path, name)), "")
    if held is None or str(given["old_text"]) in held:
        return f"{path} was changed"
    return f"old_text is not in {path}"


def _program(command: str) -> str:
    try:
        words = shlex.split(command.strip().replace("\n", " ; "))
    except ValueError:
        words = command.split()
    return next((word for word in words if not re.match(r"\w+=", word)), "")


def _names(text: str, path: str) -> bool:
    """Whether `text` holds the name of the file at `path`."""
    name = re.escape(PurePosixPath(path).name)
    return re.search(rf"(^|[\s/'\"]){name}($|[\s'\";|)>])", text) is not None
