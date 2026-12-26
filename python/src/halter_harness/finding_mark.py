"""Read the mark at the start of a finding that says how sure the inspector is, and take it off.

Instructions may have an inspector begin each problem with SURE or NOT SURE and with how bad the
fault is. Inspectors write the two in any order, and some in brackets, quotes or bold.
"""

import re

_END = r"(?!_*[A-Za-z0-9])"
_BETWEEN = r"(?:[^\w.:]|_)+"
_HOW_BAD = rf"(?:HIGH|MEDIUM|LOW){_END}(?:{_BETWEEN}(?:HIGH|MEDIUM|LOW){_END})?(?: severity\b)?"
_HOW_SURE = rf"(?:NOT[\W_]+)?SURE{_END}"
_CLOSE = r"""[\]).,:;*_"'`]*\s*(?:(?:[|/–—]|--?)\s+)?"""
# A full stop or a colon ends the mark, unless how bad the fault is stands alone behind it: a
# problem may start with a word such as LOW. What opens the first word of the problem stays, such as
# a backtick or the dashes of an option.
_IN_CAPITALS = re.compile(
    r"[\W_]*(?:"
    rf"(?:{_HOW_BAD}{_BETWEEN})?{_HOW_SURE}(?:{_BETWEEN}{_HOW_BAD}|[.:]\s*{_HOW_BAD}(?=\s*[.:]))?"
    rf"|{_HOW_BAD}(?=[^\w\s]*[.:])"
    rf"){_CLOSE}"
)
# In small letters only a full stop or a colon tells a mark from the words of the problem.
_IN_ANY_CASE = re.compile(
    rf"[\W_]*(?:{_HOW_BAD}{_BETWEEN})?{_HOW_SURE}(?:{_BETWEEN}{_HOW_BAD})?(?=[^\w\s]*[.:]){_CLOSE}",
    re.IGNORECASE,
)


def is_sure(problem: str) -> bool:
    """Whether the inspector left its finding unmarked or marked it as a sure one."""
    return re.search(r"NOT[\W_]+SURE", _mark(problem), re.IGNORECASE) is None


def without_mark(problem: str) -> str:
    """The problem as it reads when the inspector was not asked how sure it is."""
    return problem.removeprefix(_mark(problem))


def _mark(problem: str) -> str:
    found = _IN_CAPITALS.match(problem) or _IN_ANY_CASE.match(problem)
    return found[0] if found else ""
