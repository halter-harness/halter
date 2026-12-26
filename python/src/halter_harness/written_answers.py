"""Whether a reply gives the right answer to a question whose answer is a few short values.

The reply ends with a line that starts with `ANSWER:` and holds the values, with a semicolon between
two of them. How a value is dressed up doesn't matter: quotes, upper case, a label such as `A:`
before it, a remark in brackets or a unit behind it. A list written with commas and a last `and` is
read too. Every value has to be right, and a unit that the answer names can't be another one.
"""

import re
from collections.abc import Sequence

_LINE = re.compile(r"^\W*answer\W*?:(.*)$", re.IGNORECASE | re.MULTILINE)
_WRAPPED_IN = " \t`'\"*_.,()"
_LABEL = re.compile(r"^\W*(?:case\s+)?[a-g]\W*[:=)\s]\s*", re.IGNORECASE)
# The marks between thousands, as in 114,688.
_THOUSANDS = re.compile(r"(?<=\d)[,_](?=\d{3}(?!\d))")
_NUMBER_WITH_UNIT = re.compile(r"(\d+(?:\.\d+)?)\s*([a-z]*)[a-z ]*")
# A right answer such as `40 [seconds]`: the unit may be left out or cut short.
_WANTED_UNIT = re.compile(r"(\d+(?:\.\d+)?)(?: \[([a-z]+)\])?")
# What a value says about itself, as in `none (it is closed)` or `run()`. Brackets at the start of a
# value hold a label or the value.
_REMARK = re.compile(r"(?<=[^\s;,(])\s*\([^()]*\)")


def values_in(reply: str) -> list[str] | None:
    """The values on the last answer line of `reply`, or None when it has none."""
    lines = _LINE.findall(reply)
    if not lines:
        return None
    return [plain for part in _parts(_without_remarks(lines[-1])) if (plain := _plain(part))]


def _without_remarks(line: str) -> str:
    """The line without its brackets, those inside others first."""
    while (shorter := _REMARK.sub("", line)) != line:
        line = shorter
    return line


def _parts(line: str) -> list[str]:
    if ";" in line:
        return re.split(r";(?:\s*and\s)?", _THOUSANDS.sub("", line))
    # Where a space follows the commas between values, one with no space is inside a number.
    if re.search(r",\s", line):
        line = _THOUSANDS.sub("", line)
    return re.split(r",|\sand\s", line)


def _plain(value: str) -> str:
    """A value without what is around it."""
    return _LABEL.sub("", value).strip(_WRAPPED_IN).lower()


def is_right_in_order(reply: str, wanted: Sequence[Sequence[str]]) -> bool:
    """Whether the reply gives as many values as `wanted`, each one of those that are right at its
    place."""
    values = values_in(reply)
    return (
        values is not None
        and len(values) == len(wanted)
        and all(
            any(_is_same(value, right) for right in rights)
            for value, rights in zip(values, wanted, strict=True)
        )
    )


def is_right_as_a_set(reply: str, wanted: Sequence[str]) -> bool:
    """Whether the reply gives every value of `wanted` and no other, in any order."""
    values = values_in(reply)
    return values is not None and set(values) == {_plain(value) for value in wanted}


def _is_same(value: str, right: str) -> bool:
    if wanted := _WANTED_UNIT.fullmatch(right):
        given = _NUMBER_WITH_UNIT.fullmatch(value)
        return (
            given is not None
            and float(given[1]) == float(wanted[1])
            and (wanted[2] is None or wanted[2].startswith(given[2].removesuffix("s")))
        )
    # A path may start with ./, whose dot is gone by now, and end with the number of a line.
    return re.sub(r"^/|:\d+(-\d+)?$", "", value) == _plain(right)
