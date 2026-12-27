"""Make small folders with a question each, whose answer lies in or beside a very long line.

Each folder holds one file that a search prints more than 16 KB of. Its question asks for every
value of one kind. Some of the values are in sight whichever way Halter shortens the output, and
one, the far value, is not. Where that one lies makes the group:

- hidden: deep in a long line, where every way of shortening cuts it out.
- crowded-out: on a short line between two long ones.
- shown-today: in a part of a long line that is shown when only the middle of the output is cut.

Everything is made up. The same number gives the same folder each time.
"""

import hashlib
import random
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

GROUPS = ("hidden", "crowded-out", "shown-today")
_WORDS = (
    "amber basil cedar delta ember fjord grove hazel inlet juniper kelp lotus maple nectar olive "
    "pebble quartz raven sorrel tundra umber violet willow yarrow zephyr birch clover dune"
).split()
_LONG_HIDDEN = 40_000
_LONG_BESIDE = 12_000
_LONG_SHOWN = 26_000


@dataclass(frozen=True)
class Kind:
    """One kind of file. `hit` writes a value as the question means it and `other` writes a piece
    that has nothing to do with the question. A line is `before`, pieces with `between` in between,
    and `after`."""

    name: str
    path: str
    about: str
    question: str
    form: str
    search: str
    value: Callable[[random.Random], str]
    hit: Callable[[str], str]
    other: Callable[[random.Random], str]
    before: str = ""
    between: str = ""
    after: str = ""

    def line(self, pieces: Sequence[str]) -> str:
        """The line with these pieces."""
        return f"{self.before}{self.between.join(pieces)}{self.after}"

    def filler(self, chance: random.Random, values: Sequence[str], size: int) -> list[str]:
        """Pieces that say nothing of the question, about `size` bytes of them. None names one of
        `values`, which would answer the question twice, or once with yes and once with no."""
        pieces: list[str] = []
        while size > 0:
            piece = self.other(chance)
            if not any(value in piece for value in values):
                pieces.append(piece)
                size -= len(piece) + len(self.between)
        return pieces


@dataclass(frozen=True)
class MadeFolder:
    """One folder's one file, the question about it and the values that answer it. A search for
    `search` prints every line that holds a value. `far` is the value that is hard to see."""

    id: str
    group: str
    path: str
    text: str
    question: str
    answer: tuple[str, ...]
    far: str
    search: str

    def make(self, folder: Path) -> None:
        """Write the file into `folder`, which has to be new."""
        path = folder / self.path
        path.parent.mkdir(parents=True)
        path.write_text(self.text)


def _word(chance: random.Random) -> str:
    return chance.choice(_WORDS)


def _two_words(chance: random.Random) -> str:
    return f"{_word(chance)}-{_word(chance)}"


def _number(chance: random.Random) -> int:
    return chance.randrange(1000, 10_000)


KINDS = (
    Kind(
        name="flags",
        path="web/app.js",
        about="a built web app",
        question="Which trial features does it ask a flag for?",
        form="the names of the features",
        search="flag",
        value=_two_words,
        hit=lambda value: f'if(flag("{value}")){{show("{value}")}}',
        other=lambda chance: (
            f"function {_word(chance)}{_number(chance)}(a,b){{return a.x>{_number(chance)}?a:b}}"
        ),
    ),
    Kind(
        name="refunds",
        path="logs/events.jsonl",
        about="the event log of a shop",
        question="For which users was a refund refused?",
        form="the ids of the users",
        search="refus",
        value=lambda chance: f"u-{_number(chance)}",
        hit=lambda value: f'{{"event":"refund_refused","user":"{value}"}}',
        other=lambda chance: (
            f'{{"event":"page_viewed","user":"u-{_number(chance)}","page":"/{_word(chance)}"}}'
        ),
        before='{"batch":[',
        between=",",
        after="]}",
    ),
    Kind(
        name="fonts",
        path="site/styles.css",
        about="the style sheet of a site",
        question="Which font families does it load from a file of its own?",
        form="the names of the font families",
        search="font-face",
        value=lambda chance: f"{_word(chance)}{_word(chance)}".capitalize(),
        hit=lambda value: f'@font-face{{font-family:"{value}";src:url(/f/{value}.woff2)}}',
        other=lambda chance: (
            f".{_word(chance)}-{_number(chance)}{{margin:{_number(chance) % 40}px;color:#333}}"
        ),
    ),
    Kind(
        name="coupons",
        path="backup/shop.sql",
        about="a database dump of a shop",
        question="Which coupon codes are for staff?",
        form="the codes",
        search="staff",
        value=lambda chance: f"{_word(chance)}{_number(chance)}".upper(),
        hit=lambda value: f"('{value}','staff',30)",
        other=lambda chance: f"('{_word(chance).upper()}{_number(chance)}','public',5)",
        before="INSERT INTO coupons VALUES ",
        between=",",
        after=";",
    ),
    Kind(
        name="registry",
        path="deploy/services.jsonl",
        about="the list of services that a company runs",
        question="Which services still get their image from the old registry?",
        form="the names of the services",
        search="old",
        value=lambda chance: f"{_two_words(chance)}-{_number(chance)}",
        hit=lambda value: f'{{"name":"{value}","image":"old.registry.example/app:7"}}',
        other=lambda chance: (
            f'{{"name":"{_two_words(chance)}-{_number(chance)}",'
            '"image":"new.registry.example/app:9"}'
        ),
        before="[",
        between=",",
        after="]",
    ),
    Kind(
        name="sensors",
        path="data/readings.txt",
        about="the readings of the sensors in a greenhouse",
        question="Which sensors reported a fault?",
        form="the ids of the sensors",
        search="fault",
        value=lambda chance: f"S-{_number(chance)}",
        hit=lambda value: f"{value}=fault",
        other=lambda chance: f"S-{_number(chance)}={_number(chance) / 100}",
        between=" ",
    ),
    Kind(
        name="removed",
        path="public/files.html",
        about="a web page that lists documents",
        question="Which documents does it mark as removed?",
        form="the file names of the documents",
        search="removed",
        value=lambda chance: f"{_two_words(chance)}-{_number(chance)}.pdf",
        hit=lambda value: f'<li class="removed">{value}</li>',
        other=lambda chance: f"<li>{_two_words(chance)}-{_number(chance)}.pdf</li>",
        before="<ul>",
        after="</ul>",
    ),
    Kind(
        name="messages",
        path="locale/fi.jsonl",
        about="the messages of an app in Finnish",
        question="Which messages are still untranslated?",
        form="the keys of the messages",
        search="untranslated",
        value=lambda chance: f"{_word(chance)}.{_word(chance)}.{_number(chance)}",
        hit=lambda value: f'"{value}":{{"state":"untranslated"}}',
        other=lambda chance: (
            f'"{_word(chance)}.{_word(chance)}.{_number(chance)}":{{"text":"{_word(chance)}"}}'
        ),
        before="{",
        between=",",
        after="}",
    ),
)


def _middle_lines(
    kind: Kind, group: str, chance: random.Random, far: str, seen: Sequence[str]
) -> list[str]:
    """The long lines, with the far value where the group has it. In `crowded-out` the long lines
    hold a value each at the end that is always shown, so that a search prints them too."""

    def long_line(size: int, value: str, at: int) -> str:
        """A line of about `size` bytes in which `value` comes about `at` bytes in."""
        before, after = (kind.filler(chance, [far, *seen], part) for part in (at, size - at))
        return kind.line([*before, kind.hit(value), *after])

    if group == "hidden":
        return [long_line(_LONG_HIDDEN, far, chance.randrange(12_000, 26_000))]
    if group == "shown-today":
        from_an_end = chance.randrange(2_500, 5_000)
        # Half of these folders have it near the start of the line and half near its end.
        near_the_start = KINDS.index(kind) % 2 == 0
        at = from_an_end if near_the_start else _LONG_SHOWN - from_an_end
        return [long_line(_LONG_SHOWN, far, at)]
    return [
        long_line(_LONG_BESIDE, seen[-2], 200),
        kind.line([kind.hit(far)]),
        long_line(_LONG_BESIDE, seen[-1], _LONG_BESIDE - 200),
    ]


def _made(kind: Kind, group: str) -> MadeFolder:
    name = f"{kind.name}-{group}"
    chance = random.Random(name)
    values: list[str] = []
    while len(values) < 5:
        value = kind.value(chance)
        if value not in values:
            values.append(value)
    far, *seen = values
    middle = _middle_lines(kind, group, chance, far, seen)
    # The values that only the crowded-out group has in its long lines are on lines of their own in
    # the other two, so every question has five.
    alone = seen[:2] if group == "crowded-out" else seen
    short = [kind.line([kind.hit(value)]) for value in alone]
    plain = [kind.line(kind.filler(chance, values, 1)) for _ in range(6)]
    half = len(short) // 2
    lines = [*plain[:3], *short[:half], *middle, *short[half:], *plain[3:]]
    return MadeFolder(
        id=name,
        group=group,
        path=kind.path,
        text="".join(f"{line}\n" for line in lines),
        question=(
            f"This folder holds {kind.about}, in {kind.path}. {kind.question} Change nothing in "
            f"the folder.\n\nEnd with one line that starts with ANSWER: and holds {kind.form}. "
            "Put a semicolon between two values."
        ),
        answer=tuple(values),
        far=far,
        search=kind.search,
    )


def made_folders() -> list[MadeFolder]:
    """The 24 folders, eight of each group."""
    return [_made(kind, group) for kind in KINDS for group in GROUPS]


def digest(folders: Sequence[MadeFolder]) -> str:
    """The sha256 of everything the folders hold and ask, so a plan can name them."""
    whole = hashlib.sha256()
    for made in folders:
        for part in (made.id, made.path, made.text, made.question, *made.answer):
            whole.update(part.encode() + b"\0")
    return whole.hexdigest()
