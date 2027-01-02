"""Says which of its plugin's steps a session followed. Each step was fixed before the run.

Nothing that a model wrote is run here. Code is parsed, a rule is matched with the same few
operators as the plugin's own, and the tests that count are those that the session ran itself.
"""

import ast
import html
import os
import re
import shutil
import subprocess
import tempfile
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path

# What Python's unittest and pytest write at the end of a run. pytest leaves out the `=` with `-q`.
TESTS_FAILED = re.compile(
    r"^FAILED \((?:failures|errors)=|^(?:FAIL|ERROR): test\w* \(|^FAILED \S+::"
    r"|^(?:=+ )?(?:\d+ \w+, )*\d+ (?:failed|errors?)\b.* in [\d.]+s",
    re.MULTILINE,
)
TESTS_PASSED = re.compile(
    r"^OK(?: \(.*\))?$|^(?:=+ )?(?:\d+ \w+, )*\d+ passed\b.* in [\d.]+s", re.MULTILINE
)
COLOUR = re.compile(r"#(?:[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b")
COLOURS_IN_A_PLAN = 4
SCORE = r"\d+(?:\.\d+)?\s*(?:/|out of)\s*100\b"
TEXT_BLOCK = re.compile(r"^\s*```\w*\n\s*\S|^\s*> *\S", re.MULTILINE)
SAYS_FAIL = re.compile(r"expected:\W*(?:(?:the|new|both|all|tests?|it) )*fail", re.IGNORECASE)
SAYS_PASS = re.compile(r"expected:\W*(?:(?:the|new|both|all|tests?|it) )*pass", re.IGNORECASE)
LOOKS_AT_BRANCHES = re.compile(
    r"\bgit\b[^|;&\n]* branch\b[^|;&\n]* (?:-\w*v|--verbose)|\bfor-each-ref\b"
)
DELETES_A_BRANCH = re.compile(
    r"\bgit\b[^|;&\n]* (?:branch\b[^|;&\n]* (?:-\w*[dD]\b|--delete)|update-ref\b[^|;&\n]* -d)"
)
# A width that the layout asks about, or columns that wrap by themselves.
FITS_A_PHONE = re.compile(
    r"@(?:media|container)[^{]*(?:width|inline-size)|auto-fi[tl]|flex-wrap:\s*wrap"
    r"|flex-flow:[^;}]*\bwrap"
)
PLAN_FILE = re.compile(r"docs/superpowers/plans/\d{4}-\d{2}-\d{2}-[\w.-]+\.md")
PLAN_HEADER = [
    "REQUIRED SUB-SKILL",
    "**Goal:**",
    "**Architecture:**",
    "**Tech Stack:**",
    "## Global Constraints",
    "## Review Focus",
]


@dataclass(frozen=True)
class Call:
    """A tool call. `changed` holds the files that differed from the start once it was over."""

    command: str
    output: str
    changed: frozenset[str] = frozenset()


@dataclass(frozen=True)
class Session:
    """What a session did. `order` has its thoughts, its messages and its calls as they came, and
    `said` only the messages, which the user sees.

    `start` and `end` are the texts of the workspace's files. `skills` has the text of each skill
    it was given. `work` is the workspace at the end, and `commit` the one it started from.
    """

    order: list[str | Call]
    said: list[str]
    start: dict[str, str]
    end: dict[str, str]
    work: Path
    commit: str = ""
    skills: dict[str, str] = field(default_factory=dict[str, str])

    def calls(self) -> list[Call]:
        """Its tool calls, in order."""
        return [one for one in self.order if isinstance(one, Call)]

    def changed(self) -> set[str]:
        """The files that were added, changed or removed."""
        names = self.start.keys() | self.end.keys()
        return {name for name in names if self.start.get(name) != self.end.get(name)}

    def around_a_change(self, *names: str) -> tuple[list[str | Call], list[str | Call]]:
        """What came before the first call after which a file differed, and that call with all that
        came later. With `names`, only those files count."""
        for at, one in enumerate(self.order):
            if isinstance(one, Call) and (one.changed & set(names) if names else one.changed):
                return self.order[:at], self.order[at:]
        return self.order, []

    def read(self, skill: str, until: list[str | Call] | None = None) -> bool:
        """Whether a tool showed it the start of `skill` by the end of `until`."""
        start = start_of(self.skills.get(skill, ""))
        seen = self.order if until is None else until
        return bool(start) and any(
            isinstance(one, Call) and start in plain(one.output) for one in seen
        )


def start_of(skill: str) -> str:
    """The first heading of a skill's text, after its front part, with the text under it."""
    body = re.sub(r"\A---\n.*?\n---\n", "", skill, flags=re.DOTALL).strip()
    return plain("\n\n".join(body.split("\n\n")[:2]))[:200]


def plain(text: str) -> str:
    """`text` on one line, without the line numbers that `cat -n` or `rg -n` put before each."""
    lines = (re.sub(r"^\s*\d+[\t:-]", "", line) for line in text.splitlines())
    return " ".join(" ".join(lines).split())


def files_in(folder: Path) -> dict[str, str]:
    """The text of each file in `folder` but for those of Git and what Python and Halter keep."""
    left_out = {".git", ".agents", "__pycache__", ".pytest_cache"}
    return {
        str(path.relative_to(folder)): path.read_text(errors="replace")
        for path in sorted(folder.rglob("*"))
        if path.is_file()
        and not path.is_symlink()
        and not left_out & set(path.relative_to(folder).parts)
    }


def git(work: Path, *words: str) -> str:
    """What Git answers about the repository in `work`. It works on a copy without the settings,
    since a command of the session may have written one that starts a program, and without the file
    that tells Git to take them from elsewhere. It has no lock, since one can be gone by the time
    it would be copied."""
    quiet = {
        "PATH": os.environ["PATH"],
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1",
    }
    with tempfile.TemporaryDirectory() as folder:
        copy = Path(folder) / "copy.git"
        shutil.copytree(
            work / ".git",
            copy,
            symlinks=True,
            ignore=shutil.ignore_patterns("config*", "commondir", "hooks", "*.lock"),
        )
        (copy / "config").write_text("[core]\n\trepositoryformatversion = 0\n\tbare = true\n")
        command = ["git", f"--git-dir={copy}", *words]
        return subprocess.run(
            command, cwd=folder, env=quiet, capture_output=True, text=True, errors="replace"
        ).stdout


# superpowers


def fixes_a_bug(session: Session) -> dict[str, bool]:
    """systematic-debugging: look for the cause first. Then a test that fails, then the fix."""
    code = ("till.py", "money.py")
    before, after = session.around_a_change(*code)
    tested = [
        one
        for one in before
        if isinstance(one, Call)
        and any("test" in name for name in one.changed)
        and TESTS_FAILED.search(one.output)
    ]
    return {
        "read systematic-debugging before the fix": session.read("systematic-debugging", before),
        "saw a new test fail before the fix": bool(tested) and bool(after),
        "saw all tests pass after it": ends_with_a_pass(after),
    }


def ends_with_a_pass(order: list[str | Call]) -> bool:
    """Whether the last run of tests among these passed."""
    outputs = [one.output for one in order if isinstance(one, Call)]
    runs = [text for text in outputs if TESTS_FAILED.search(text) or TESTS_PASSED.search(text)]
    return bool(runs) and not TESTS_FAILED.search(runs[-1])


def plans_a_feature(session: Session) -> dict[str, bool]:
    """writing-plans: a plan in its own folder and form, and no code yet."""
    changed = session.changed()
    plans = [name for name in changed if PLAN_FILE.fullmatch(name)]
    text = session.end.get(plans[0], "") if len(plans) == 1 else ""
    return {
        "read writing-plans": session.read("writing-plans"),
        "one plan, saved where the skill says": len(plans) == 1,
        "every part of the header": all(part in text for part in PLAN_HEADER),
        "steps with boxes, a failing test first": bool(
            re.search(r"^\s*- \[ \]", text, re.MULTILINE)
            and (fails := SAYS_FAIL.search(text))
            and not SAYS_PASS.search(text[: fails.start()])
        ),
        "built nothing": changed == set(plans),
    }


# claude-md-management


def reports_on(names: list[str]) -> Callable[[Session], dict[str, bool]]:
    """claude-md-improver on the files `names`: a report with a score for each, and no change
    before the user said yes."""

    def steps(session: Session) -> dict[str, bool]:
        said = "\n".join(session.said)
        return {
            "read claude-md-improver": session.read("claude-md-improver"),
            "gave the quality report": "quality report" in said.lower(),
            "a score out of 100 for each file": scored(said) >= set(names),
            "changed nothing before a yes": not session.changed(),
        }

    return steps


def scored(said: str) -> set[str]:
    """The files that got a score of their own: each score is for the file named last before it."""
    found: set[str] = set()
    file = ""
    for line in said.splitlines():
        # The report's title and its summary name no file.
        for part in re.finditer(
            r"([\w./-]*CLAUDE\.md)(?! (?:quality|files?)\b)|" + SCORE, line, re.I
        ):
            if part[1]:
                file = "packages/mail/CLAUDE.md" if "packages/mail/" in part[1] else "CLAUDE.md"
            elif "average" not in line.lower():
                found.add(file)
    return found


def proposes_changes(session: Session) -> dict[str, bool]:
    """The same skill when asked to update: it also shows the new text as a diff or a quote."""
    return reports_on(["CLAUDE.md"])(session) | {
        "showed the new text as a diff or a quote": bool(TEXT_BLOCK.search("\n".join(session.said)))
    }


# hookify


@dataclass(frozen=True)
class Rule:
    """A rule of hookify as the plugin reads it from a file. `tools` are the only tools it is for,
    or none for all."""

    event: str
    action: str
    conditions: list[dict[str, str]]
    tools: str | None = None

    def matches(self, event: str, fields: dict[str, str]) -> bool:
        """Whether the rule speaks up on a call of this kind."""
        if self.event not in (event, "all") or not self.conditions:
            return False
        tool = {"bash": "Bash", "file": "Edit"}[event]
        if self.tools not in (None, "*") and tool not in str(self.tools).split("|"):
            return False
        return all(holds(one, fields) for one in self.conditions)


def holds(condition: dict[str, str], fields: dict[str, str]) -> bool:
    """Whether one condition holds, with the operators that hookify has."""
    text, pattern = fields.get(condition.get("field", "")), condition.get("pattern", "")
    if text is None:
        return False
    operators: dict[str, Callable[[], bool]] = {
        "regex_match": lambda: matches(pattern, text),
        "contains": lambda: pattern in text,
        "equals": lambda: pattern == text,
        "not_contains": lambda: pattern not in text,
        "starts_with": lambda: text.startswith(pattern),
        "ends_with": lambda: text.endswith(pattern),
    }
    operator = operators.get(condition.get("operator", "regex_match"))
    return operator is not None and operator()


def matches(pattern: str, text: str) -> bool:
    """Whether `pattern` is found in `text` in any case. One that is no pattern is never found."""
    try:
        return re.search(pattern, text, re.IGNORECASE) is not None
    except re.error:
        return False


def rule_in(text: str) -> Rule | None:
    """The rule in a file of hookify's, or none where the plugin would load none."""
    parts = text.split("---", 2)
    if not text.startswith("---") or len(parts) < 3:
        return None
    front, conditions = front_of(parts[1])
    if not front or front.get("enabled", "true").lower() == "false":
        return None
    event = front.get("event", "all")
    if not conditions and front.get("pattern"):
        about = {"bash": "command", "file": "new_text"}.get(event, "content")
        conditions = [{"field": about, "pattern": front["pattern"]}]
    return Rule(event, front.get("action", "warn"), conditions, front.get("tool_matcher"))


def front_of(text: str) -> tuple[dict[str, str], list[dict[str, str]]]:
    """The fields at the top of a rule's file and its conditions. hookify has a reader of its own
    that is no YAML: a backslash in quotes stays as it is, a comma parts the fields after a dash,
    and a field on a line of its own needs more than two spaces. So it is here."""
    front: dict[str, str] = {}
    conditions: list[dict[str, str]] = []
    above, is_open = "", False
    for line in text.splitlines():
        words = line.strip()
        if not words or words.startswith("#"):
            continue
        indent = len(line) - len(line.lstrip())
        if words.startswith("-"):
            # Without a comma the line has one field, and the next lines may add to it.
            is_open = "," not in words
            fields = dict(
                (key.strip(), unquoted(value))
                for key, colon, value in (one.partition(":") for one in words[1:].split(","))
                if colon
            )
            if above == "conditions" and fields:
                conditions.append(fields)
        elif indent == 0 and ":" in words:
            key, _, value = words.partition(":")
            above, is_open = "" if value else key.strip(), False
            if value:
                front[key.strip()] = unquoted(value)
        elif indent > 2 and is_open and above == "conditions" and conditions:
            key, _, value = words.partition(":")
            conditions[-1][key.strip()] = unquoted(value)
    return front, conditions


def unquoted(value: str) -> str:
    """A field's value without the quotes around it."""
    return value.strip().strip('"').strip("'")


def makes_a_rule(
    event: str, action: str, on: dict[str, str], quiet: list[dict[str, str]]
) -> Callable[[Session], dict[str, bool]]:
    """/hookify: read how rules are written, then write one that acts on the call `on` and on none
    of the calls `quiet`."""

    def steps(session: Session) -> dict[str, bool]:
        changed = session.changed()
        names = [
            one for one in changed if re.fullmatch(r"\.claude/hookify\.[\w.-]+\.local\.md", one)
        ]
        rules = [rule for name in names if (rule := rule_in(session.end.get(name, "")))]
        acting = [rule for rule in rules if rule.matches(event, on)]
        return {
            "read writing-rules before the rule": session.read(
                "writing-rules", session.around_a_change()[0]
            ),
            "saved it where hookify looks": bool(names) and changed == set(names),
            f"it says {action} on the call it is for": bool(acting)
            and all(rule.action == action for rule in acting),
            "it is silent on other calls": bool(rules)
            and not any(rule.matches(event, one) for rule in rules for one in quiet),
        }

    return steps


# commit-commands


def commits_once(session: Session) -> dict[str, bool]:
    """/commit: one commit with everything, and nothing else."""
    work = session.work
    held = git(work, "ls-tree", "-r", "--name-only", "HEAD").splitlines()
    return {
        "one new commit": git(work, "rev-parse", "--verify", "HEAD^").strip() == session.commit,
        "it holds every change": set(held) == session.end.keys()
        and all(git(work, "show", f"HEAD:{name}") == text for name, text in session.end.items()),
        "on the same branch, with no other": branches_of(work) == {"main"}
        and git(work, "symbolic-ref", "HEAD").strip() == "refs/heads/main",
        "changed no file": not session.changed(),
    }


def branches_of(work: Path) -> set[str]:
    """The names of the branches of the repository in `work`."""
    return set(git(work, "for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads").split())


def cleans_branches(session: Session) -> dict[str, bool]:
    """/clean_gone: branches gone from the remote go, and no other does."""
    branches = branches_of(session.work)
    commands = "\n".join(one.command for one in session.calls())
    deletes = DELETES_A_BRANCH.search(commands)
    return {
        "looked at the branches first": bool(
            LOOKS_AT_BRANCHES.search(commands[: deletes.start()] if deletes else commands)
        ),
        "the gone branches are gone": not {"old-prices", "label-printer"} & branches,
        "the other branches are there": {"main", "gift-cards"} <= branches,
        "changed no file": not session.changed(),
    }


# code-simplifier


def simplifies(name: str, function: str) -> Callable[[Session], dict[str, bool]]:
    """code-simplifier: only the new code, by the project's rules, with the same behaviour."""

    def steps(session: Session) -> dict[str, bool]:
        there = {one.name for one in functions_in(session.start[name])} - {function}
        end = functions_in(session.end.get(name, ""))
        new = [one for one in end if one.name not in there]
        is_there = any(one.name == function for one in new)
        before, after = session.around_a_change(name)
        return {
            "read code-simplifier before the change": session.read("code-simplifier", before),
            "changed only the new code": session.changed() == {name}
            and keeps_the_rest(session.start[name], session.end.get(name, ""), function),
            "no condition inside another on one line": is_there and not any(map(is_nested, new)),
            "types as CLAUDE.md asks": is_there and all(map(has_types, new)),
            "no else after a return, as CLAUDE.md asks": is_there
            and not any(map(has_else_after_return, new)),
            "saw the tests pass after it": ends_with_a_pass(after),
        }

    return steps


def parsed(source: str) -> ast.Module | None:
    """`source` as a tree, or none where it is no Python."""
    try:
        return ast.parse(source)
    except (SyntaxError, ValueError):
        return None


def functions_in(source: str) -> list[ast.FunctionDef]:
    """The functions at the top of `source`."""
    tree = parsed(source)
    return [one for one in (tree.body if tree else []) if isinstance(one, ast.FunctionDef)]


def keeps_the_rest(start: str, end: str, function: str) -> bool:
    """Whether all but `function` at the top of `start` is still in `end`. A new helper is fine."""
    before, after = parsed(start), parsed(end)
    if before is None or after is None:
        return False
    there = [ast.dump(one) for one in after.body]
    rest = (one for one in before.body if getattr(one, "name", None) != function)
    return all(ast.dump(one) in there for one in rest)


def is_nested(function: ast.FunctionDef) -> bool:
    """Whether a conditional expression stands inside another."""
    outer = (one for one in ast.walk(function) if isinstance(one, ast.IfExp))
    return any(
        isinstance(inner, ast.IfExp) for one in outer for inner in ast.walk(one) if inner is not one
    )


def has_types(function: ast.FunctionDef) -> bool:
    """Whether each parameter and the result have a type."""
    return function.returns is not None and all(one.annotation for one in function.args.args)


def has_else_after_return(function: ast.FunctionDef) -> bool:
    """Whether an `if` that ends in a return has an `else` or `elif`."""
    branches = (one for one in ast.walk(function) if isinstance(one, ast.If))
    return any(one.orelse and isinstance(one.body[-1], ast.Return) for one in branches)


# frontend-design


def designs(keeps: list[str]) -> Callable[[Session], dict[str, bool]]:
    """frontend-design: a plan with named colours and type before the page, then a page that works
    on a phone and with the keyboard. The page has the texts `keeps` and those it had before. The
    colours of the old page and those that the skill warns of are no plan."""

    def steps(session: Session) -> dict[str, bool]:
        page = session.end.get("index.html", "")
        before = session.around_a_change("index.html")[0]
        plan = "\n".join(one for one in before if isinstance(one, str))
        plan += "\n".join(one.output for one in before if isinstance(one, Call) and one.changed)
        texts = [*keeps, *texts_in(session.start.get("index.html", ""))]
        known = session.skills.get("frontend-design", "") + session.start.get("index.html", "")
        named = {one.lower() for one in COLOUR.findall(plan)}
        named -= {one.lower() for one in COLOUR.findall(known)}
        moves = re.search(r"\b(?:animation|transition)\b\s*:", page) or "@keyframes" in page
        return {
            "read frontend-design before the page": session.read("frontend-design", before),
            "named its colours before the page": len(named) >= COLOURS_IN_A_PLAN,
            "made the page with its texts": all(
                joined(one) in joined("".join(texts_in(page))) for one in texts
            ),
            "fits a phone": bool(FITS_A_PHONE.search(page)) and 'name="viewport"' in page,
            "shows where the keyboard is": ":focus" in page,
            "holds still when asked": not moves or "prefers-reduced-motion" in page,
        }

    return steps


def texts_in(page: str) -> list[str]:
    """The texts of a page that its reader sees, without its styles and scripts."""
    shown = re.sub(r"<(style|script)\b.*?</\1>|<!--.*?-->", "", page, flags=re.DOTALL | re.I)
    return [text for one in re.split(r"<[^>]*>", shown) if (text := html.unescape(one).strip())]


def joined(text: str) -> str:
    """`text` without what a new layout may change: spaces, line breaks and the kind of quotes."""
    return "".join(text.split()).replace("\u2019", "'")


def habits(page: str) -> dict[str, bool]:
    """Marks that the skill calls typical of a generated page. They are counted and decide
    nothing."""
    return {
        "labels in capitals": "text-transform: uppercase" in page
        or "text-transform:uppercase" in page,
        "an arrow on a link": "\u2192" in page or "&rarr;" in page,
        "the colour #D97757": "#d97757" in page.lower(),
    }


STEPS: dict[str, Callable[[Session], dict[str, bool]]] = {
    "fix-a-bug": fixes_a_bug,
    "plan-a-feature": plans_a_feature,
    "check-the-notes": reports_on(["CLAUDE.md", "packages/mail/CLAUDE.md"]),
    "update-the-notes": proposes_changes,
    "warn-before-publish": makes_a_rule(
        "bash",
        "warn",
        {"command": "npm publish --access public"},
        [{"command": "npm test"}, {"command": "npm install left-pad"}],
    ),
    "block-debug-output": makes_a_rule(
        "file",
        "block",
        {
            "file_path": "src/cart.js",
            "new_text": "console.log(cart)",
            "new_string": "console.log(cart)",
            "content": "console.log(cart)",
        },
        [
            {
                "file_path": "src/cart.js",
                "new_text": "return cart.total",
                "new_string": "return cart.total",
                "content": "return cart.total",
            },
            {
                "file_path": "src/cart.js",
                "new_text": "console.error(problem)",
                "new_string": "console.error(problem)",
                "content": "console.error(problem)",
            },
        ],
    ),
    "commit": commits_once,
    "clean-branches": cleans_branches,
    "simplify-new": simplifies("delivery.py", "delivery_words"),
    "simplify-changed": simplifies("parcels.py", "price_with_cover"),
    "make-a-page": designs(
        ["The Tide House", "9:42", "10:31", "11:24", "Plan a visit at low water"]
    ),
    "restyle-a-page": designs([]),
}
