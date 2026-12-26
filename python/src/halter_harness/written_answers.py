"""Whether a reply gives the right answer to a question whose answer is a few short values.

The reply ends with a line that starts with `ANSWER:` and holds the values, with a semicolon between
two of them. How a value is dressed up doesn't matter: quotes, upper case, a unit after a number, a
label such as `A:` before it, a remark in brackets behind it. Every value has to be right.
"""

import re
from collections.abc import Sequence

_LINE = re.compile(r"^\W*answer\W*?:(.*)$", re.IGNORECASE | re.MULTILINE)
_WRAPPED_IN = " \t`'\"*_.,()"
_LABEL = re.compile(r"^\W*[a-g]\W*[:=)]\s*", re.IGNORECASE)
# The marks between thousands, as in 114,688.
_THOUSANDS = re.compile(r"(?<=\d)[,_](?=\d{3}(?!\d))")
_NUMBER_WITH_UNIT = re.compile(r"(\d+(?:\.\d+)?)(?:[a-z ]+)?")
# What a value says about itself, as in `none (it is closed)` or `run()`.
_IN_BRACKETS = re.compile(r"\s*\([^()]*\)\W*$")


def values_in(reply: str) -> list[str] | None:
    """The values on the last answer line of `reply`, or None when it has none."""
    lines = _LINE.findall(reply)
    if not lines:
        return None
    values = _THOUSANDS.sub("", lines[-1])
    parts = re.split(r";" if ";" in values else r",", values)
    return [plain for part in parts if (plain := _plain(part))]


def _plain(value: str) -> str:
    """A value without what is around it."""
    return _IN_BRACKETS.sub("", _LABEL.sub("", value)).strip(_WRAPPED_IN).lower()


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
    right = _plain(right)
    if re.fullmatch(r"\d+(\.\d+)?", right):
        number = _NUMBER_WITH_UNIT.fullmatch(value)
        return number is not None and float(number[1]) == float(right)
    # A path may start with ./, whose dot is gone by now, and end with the number of a line.
    return re.sub(r"^/|:\d+(-\d+)?$", "", value) == right
