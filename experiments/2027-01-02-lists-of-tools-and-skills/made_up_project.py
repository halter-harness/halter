"""Stand-ins for Halter's own two tools, `shell` and `edit`. Nothing is ever run or written."""

import re
from collections.abc import Mapping
from pathlib import PurePosixPath
from typing import Any

from skill_lists import SKILLS_FOLDER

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
MOST_SHOWN_CHARACTERS = 16_000
LEFT_OUT = "(contents left out in this test)"


NO_SUCH_FILE = "exit code 1\nNo such file or directory"


def run(command: str, files: Mapping[str, str | None], skills: Mapping[str, str]) -> str:
    """What `shell` answers to `command` in a folder with `files` and a folder of `skills`.

    `skills` has the description of each skill by its name. A command that looks for files sees
    their names, and one that reads a file sees what is in it. A program that could reach a service
    behind an MCP server is not installed.
    """
    program = _program(command)
    if "pytest" in command or "unittest" in command:
        return "exit code 0\n1 passed in 0.02s"
    if program == "git":
        return "exit code 0\nOn branch main\nnothing to commit, working tree clean"
    if program in INTERPRETERS:
        return "exit code 0\n(output left out in this test)"
    about_skills = "HALTER_SKILLS" in command or SKILLS_FOLDER in command
    if program in QUIET:
        # An empty line would say that there are no skills.
        return f"exit code 0\n{SKILLS_FOLDER if program == 'echo' and about_skills else ''}"
    if program not in LISTS | READS:
        return f"exit code 127\nbash: {program}: command not found"
    if about_skills:
        return _in_the_skills(command, program, skills)
    named = [path for path in files if _names(command, path)]
    if named and program not in {"ls", "find", "tree"}:
        held = [LEFT_OUT if files[path] is None else str(files[path]) for path in named]
        return "exit code 0\n" + "\n".join(held)
    if program in LISTS:
        return "exit code 0\n" + "\n".join(named or files)
    return NO_SUCH_FILE


def _in_the_skills(command: str, program: str, skills: Mapping[str, str]) -> str:
    """What a look at the folder of skills shows: the names, or the start of each SKILL.md."""
    asked = [name for name in re.findall(r"(?<=[/{,])[\w-]+", command) if name in skills]
    names_only = program in LISTS - {"grep", "rg"}
    # A star or a loop goes through all of them.
    if not (
        asked or names_only or program in {"grep", "rg"} or re.search(r"\*|\$\{?[a-z]", command)
    ):
        return NO_SUCH_FILE
    if asked and names_only:
        return "exit code 0\nSKILL.md"
    shown = {name: skills[name] for name in asked or skills}
    for word in _searched_for(command):
        shown = {
            name: told
            for name, told in shown.items()
            if re.search(word, name if names_only else f"{name} {told}", re.IGNORECASE)
        }
    if not shown:
        return "exit code 1\n"
    if names_only:
        lines = list(shown)
    elif re.search(r"\s-\w*l|--files", command):
        lines = [f"{SKILLS_FOLDER}/{name}/SKILL.md" for name in shown]
    else:
        lines = [f"---\nname: {name}\ndescription: {told}\n---" for name, told in shown.items()]
    text = "\n".join(lines)
    cut = "\n(The rest was cut.)" if len(text) > MOST_SHOWN_CHARACTERS else ""
    return f"exit code 0\n{text[:MOST_SHOWN_CHARACTERS]}{cut}"


def _searched_for(command: str) -> list[str]:
    """The patterns of each `grep` or `rg` in `command`."""
    found = re.findall(r"\b(?:grep|rg)((?:\s+-[\w-]+)*)\s+('[^']*'|\"[^\"]*\"|[^\s|;]+)", command)
    patterns = []
    for _, quoted in found:
        # In `grep` a backslash makes `|` the sign for "or".
        pattern = quoted.strip("'\"").replace("\\|", "|")
        try:
            re.compile(pattern)
        except re.error:
            pattern = re.escape(pattern)
        patterns.append(pattern)
    return patterns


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
    """The first program of `command` that does more than set things up, as `ls` in `cd src && ls`.

    Or the last of those when there is no other.
    """
    last = ""
    for part in re.split(r"&&|;|\n", command):
        words = [word for word in part.split() if not re.match(r"\w+=", word)]
        while words and words[0] in {"do", "then", "else", "!", "(", "{"}:
            words = words[1:]
        if not words or words[0] in {"for", "while", "if", "done", "fi"}:
            continue
        last = words[0]
        if last not in QUIET:
            return last
    return last


def _names(text: str, path: str) -> bool:
    """Whether `text` holds the name of the file at `path`."""
    name = re.escape(PurePosixPath(path).name)
    return re.search(rf"(^|[\s/'\"]){name}($|[\s'\";|)>])", text) is not None
