"""Tell from a shell command's text whether it writes a file and by which route, and from its
output whether the write stopped on a syntax error.

These are pattern matches on text, not a shell parser, so they are good to about one part in ten.
Each route is matched on the command with its here-document bodies, quoted strings and
arithmetic taken out, so a `>` inside a string or a file's new content is not read as a redirect.
"""

import re

# The routes a shell command can write a file by, in the order they are tried. A command that
# matches several is counted under the first.
ROUTES = (
    "here_document",
    "script",
    "in_place_edit",
    "patch",
    "copy_or_move",
    "redirect",
    "other",
)

# A here-document's start: `<<WORD`, `<<-WORD`, `<<'WORD'` or `<<"WORD"`, but not `<<<`.
_HERE_DOCUMENT = re.compile(r"(?<!<)<<(?!<)-?\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\1")
# A here-document's start with a quoted closing word, which is kept, or a quoted string, which is
# taken out. One pattern, so the quotes around a closing word are never read as a string.
_QUOTED = re.compile(
    r"(?P<start>(?<!<)<<(?!<)-?\s*(['\"])[A-Za-z_][A-Za-z0-9_]*\2)|'[^']*'|\"(?:[^\"\\]|\\.)*\""
)
_ARITHMETIC = re.compile(r"\$\(\([^)]*\)\)")
# The start of a command word: the line's start or a separator before it.
_WORD_START = r"(?:^|(?<=[\s;&|(`]))"
# The rest of one command, up to the next separator.
_REST = r"[^\n;&|]*"
_INTERPRETER = re.compile(_WORD_START + r"(?:python[0-9.]*|perl|node|ruby|php|bun|deno)\b", re.M)
# What a script writes a file with: Python's open in a write or append mode and pathlib's write
# calls, Perl's open for writing, Node's and Ruby's write calls, PHP's file_put_contents.
_SCRIPT_WRITE = re.compile(
    r"open\([^()]*['\"][wax]b?\+?['\"]"
    r"|\.write_(?:text|bytes)\("
    r"|open\s*\(\s*(?:my\s+)?[$\w]+\s*,\s*['\"](?:>|\+<)"
    r"|\b(?:writeFileSync|writeFile|appendFileSync|appendFile)\s*\("
    r"|\bFile\.write\b"
    r"|\bfile_put_contents\s*\("
)
# sed's or perl's -i, alone, with a backup suffix or last in a cluster such as -pi, but not a
# flag that only holds an i, such as perl's -Ilib.
_IN_PLACE = re.compile(
    _WORD_START + r"(?:sed|perl)\b" + _REST + r"?\s(?:-[a-z]*i(?:\.\S*)?(?=[\s']|$)|--in-place)",
    re.M,
)
# A patch that is applied, not one that is only checked or summed up.
_PATCH = re.compile(
    _WORD_START
    + r"(?:patch\b|git\s+apply\b)(?!"
    + _REST
    + r"\s--(?:check|dry-run|stat|numstat|summary)\b)",
    re.M,
)
# A copy or move, with the words that follow it in the same command.
_COPY_OR_MOVE = re.compile(_WORD_START + r"(?:cp|mv)\s(" + _REST + r")", re.M)
# Places that hold nothing of the task's, so a copy into them is not a write.
_OUTSIDE = ("/tmp/", "/dev/")
# A redirect of output into a file: `>`, `>>` or `2>`, but not a copy of a descriptor (`2>&1`),
# a process substitution (`>(`), an arrow (`->`, `=>`) or a device such as /dev/null.
_REDIRECT = re.compile(r"(?<![<>=&|-])[0-9]?>>?(?![&(>])\s*(?!/dev/)[^\s&|;<>]")
_TEE = re.compile(_WORD_START + r"tee\s+(?:-a\s+)?(?!/dev/)[^\s&|;<>-]", re.M)
_OTHER = re.compile(_WORD_START + r"(?:dd\s" + _REST + r"\bof=(?!/dev/)|truncate\s)", re.M)

# What a shell prints when it stops on a syntax error, or when a here-document never met its
# closing word, which leaves the file short with no error status.
_SHELL_SYNTAX_ERROR = re.compile(
    r"syntax error near unexpected token"
    r"|syntax error: unexpected end of file"
    r"|unexpected EOF while looking for matching"
    r"|here-document at line \d+ delimited by end-of-file"
    r"|Syntax error: Unterminated quoted string"
    r"|Syntax error: end of file unexpected"
)
# What an interpreter prints when the script it was given doesn't parse. A module that names an
# export another lacks is a link error, though Node calls it a SyntaxError.
_SCRIPT_SYNTAX_ERROR = re.compile(
    r"^\s*(?:SyntaxError|IndentationError|TabError):(?! The requested module| Export named)",
    re.M,
)


def write_route(command: str) -> str | None:
    """Return the route by which a shell command writes a file, one of ROUTES, or None.

    A here-document counts when the line that starts it sends it into a file through a redirect
    or tee. A script counts only when an interpreter runs it and its text opens or writes a file,
    so a script that only reads is not a write. A copy or move into /tmp or /dev, and output sent
    to a device such as /dev/null, is not a write.
    """
    shell, here_document_lines = _shell_text(command)
    if any(_redirects(line) for line in here_document_lines):
        return "here_document"
    if _INTERPRETER.search(shell) and _SCRIPT_WRITE.search(command):
        return "script"
    if _IN_PLACE.search(shell):
        return "in_place_edit"
    if _PATCH.search(shell):
        return "patch"
    if any(_into_the_task(match.group(1)) for match in _COPY_OR_MOVE.finditer(shell)):
        return "copy_or_move"
    if _redirects(shell):
        return "redirect"
    if _OTHER.search(shell):
        return "other"
    return None


def stopped_on_syntax_error(output: str, route: str) -> bool:
    """Whether a write command's output shows that the write itself stopped on a syntax error.

    A shell's syntax error, or a here-document that reached the end of the command before its
    closing word, counts on any route. An interpreter's syntax error counts only when the write
    is that interpreter's script, since on another route it comes from running what was written.
    """
    if _SHELL_SYNTAX_ERROR.search(output):
        return True
    return route == "script" and bool(_SCRIPT_SYNTAX_ERROR.search(output))


def _redirects(shell: str) -> bool:
    """Whether shell text sends output into a file, by a redirect or tee."""
    return bool(_REDIRECT.search(shell) or _TEE.search(shell))


def _into_the_task(arguments: str) -> bool:
    """Whether a copy's or move's last word names a place outside /tmp and /dev."""
    words = [word for word in arguments.split() if not word.startswith("-")]
    return bool(words) and not words[-1].startswith(_OUTSIDE)


def _shell_text(command: str) -> tuple[str, list[str]]:
    """The command with its here-document bodies, quoted strings and arithmetic taken out, and
    each line of it that starts a here-document."""
    kept: list[str] = []
    starts: list[str] = []
    closing: list[str] = []
    for line in command.split("\n"):
        if closing:
            # A `<<-` body may indent its closing word with tabs.
            if line.lstrip("\t") == closing[0]:
                closing.pop(0)
            continue
        kept.append(line)
        # A string can span lines, so this line's own quotes are taken out only to find a start.
        unquoted = _unquote(line)
        words = [match.group(2) for match in _HERE_DOCUMENT.finditer(unquoted)]
        if words:
            starts.append(unquoted)
        closing += words
    return _unquote("\n".join(kept)), starts


def _unquote(text: str) -> str:
    """Take quoted strings and arithmetic out of shell text, keeping each here-document start."""
    return _QUOTED.sub(_unquoted, _ARITHMETIC.sub("0", text))


def _unquoted(match: re.Match[str]) -> str:
    """Keep a here-document's start as it is, and empty a quoted string."""
    return match.group(0) if match.group("start") else "''"
