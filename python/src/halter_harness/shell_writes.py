"""Tell from a shell command's text whether it writes a file and by which route, and from its
output whether it stopped on a syntax error.

These are pattern matches on text, not a shell parser, so they are good to about one part in ten.
Each route is matched on the command with its here-document bodies and quoted strings taken out,
so a `>` inside a string or a file's new content is not read as a redirect.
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
_QUOTED = re.compile(r"'[^']*'|\"(?:[^\"\\]|\\.)*\"")
# The start of a command word: the line's start or a separator before it.
_WORD_START = r"(?:^|(?<=[\s;&|(`]))"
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
_IN_PLACE = re.compile(_WORD_START + r"(?:sed|perl)\b[^\n;&|]*?\s(?:-[A-Za-z]*i|--in-place)", re.M)
_PATCH = re.compile(_WORD_START + r"(?:patch\b|git\s+apply\b)", re.M)
_COPY_OR_MOVE = re.compile(_WORD_START + r"(?:cp|mv)\s", re.M)
# A redirect of output into a file: `>`, `>>` or `2>`, but not a copy of a descriptor (`2>&1`),
# a process substitution (`>(`), an arrow (`->`, `=>`) or a device such as /dev/null.
_REDIRECT = re.compile(r"(?<![<>=&|-])[0-9]?>>?(?![&(>])\s*(?!/dev/)[^\s&|;<>]")
_TEE = re.compile(_WORD_START + r"tee\s+(?:-a\s+)?(?!/dev/)[^\s&|;<>-]", re.M)
_OTHER = re.compile(_WORD_START + r"(?:dd\s[^\n;&|]*\bof=(?!/dev/)|truncate\s)", re.M)

# What a shell or an interpreter prints when it stops on a syntax error, or when a here-document
# never met its closing word, which leaves the file short with no error status.
_SYNTAX_ERROR = re.compile(
    # A module that names an export another lacks is a link error, though Node calls it a
    # SyntaxError.
    r"^\s*(?:SyntaxError|IndentationError|TabError):(?! The requested module| Export named)"
    r"|syntax error near unexpected token"
    r"|syntax error: unexpected end of file"
    r"|unexpected EOF while looking for matching"
    r"|here-document at line \d+ delimited by end-of-file"
    r"|Syntax error: Unterminated quoted string"
    r"|Syntax error: end of file unexpected",
    re.M,
)


def write_route(command: str) -> str | None:
    """Return the route by which a shell command writes a file, one of ROUTES, or None.

    A script counts only when an interpreter runs it and its text opens or writes a file, so a
    script that only reads is not a write. A here-document counts when it goes into a file
    through a redirect or tee. Output sent to a device such as /dev/null is not a write.
    """
    shell, here_document = _shell_text(command)
    redirects = bool(_REDIRECT.search(shell) or _TEE.search(shell))
    if here_document and redirects:
        return "here_document"
    if _INTERPRETER.search(shell) and _SCRIPT_WRITE.search(command):
        return "script"
    if _IN_PLACE.search(shell):
        return "in_place_edit"
    if _PATCH.search(shell):
        return "patch"
    if _COPY_OR_MOVE.search(shell):
        return "copy_or_move"
    if redirects:
        return "redirect"
    if _OTHER.search(shell):
        return "other"
    return None


def stopped_on_syntax_error(output: str) -> bool:
    """Whether a command's output shows a shell or interpreter syntax error, or a here-document
    that reached the end of the command before its closing word."""
    return bool(_SYNTAX_ERROR.search(output))


def _shell_text(command: str) -> tuple[str, bool]:
    """The command with its here-document bodies and quoted strings taken out, and whether it
    holds a here-document."""
    kept: list[str] = []
    closing: list[str] = []
    found = False
    for line in command.split("\n"):
        if closing:
            # A `<<-` body may indent its closing word with tabs.
            if line.lstrip("\t") == closing[0]:
                closing.pop(0)
            continue
        kept.append(line)
        words = [match.group(2) for match in _HERE_DOCUMENT.finditer(line)]
        found = found or bool(words)
        closing += words
    return _QUOTED.sub("''", "\n".join(kept)), found
