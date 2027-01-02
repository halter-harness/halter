"""Builds the four lists of skills that the test compares, and the hint beside a request."""

import math
import random
import re
import tomllib
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
SEED = 20270102
MOST_LIST_BYTES = 16 * 1024
MOST_LONGER_LIST_BYTES = 40 * 1024
MOST_HINT_CHARACTERS = 200
HINTED = 5

OPEN_TODAY = (
    "<skills>\nA skill is a folder with instructions for one kind of task. When a task matches a "
    "skill below, read its SKILL.md with the shell before you start. The paths in a skill are "
    "relative to its folder. Each skill is at $HALTER_SKILLS/NAME/SKILL.md.\n"
)
OPEN_STRONGER = (
    "<skills>\nA skill is a folder with instructions for one kind of task, written by someone who "
    "has done it before. Before your first step on each request, go through the names below. When "
    "one fits what the user wants, even if they use other words for it, read "
    "$HALTER_SKILLS/NAME/SKILL.md with the shell first and then follow it. When none fits, go on "
    "without one. Descriptions can be cut short. The paths in a skill are relative to its folder.\n"
)
CLOSE = "</skills>\n\n"

COMMON = set(
    "a an the and or of to in on for with is are be it this that i my we our you your at by "
    "from as can could would should how what when which use using used need want help me "
    "please into not no do does have has if so its their them they will also all any each "
    "more than then these those".split()
)
ENDINGS = ("ations", "ation", "ings", "ing", "ies", "ed", "es", "s")


def read_skills():
    """The 300 skills, in the order of every list."""
    return tomllib.loads((HERE / "skills.toml").read_text("utf-8"))["skills"]


def read_requests():
    """The 120 requests. One that needs no skill has no accepted ones."""
    return tomllib.loads((HERE / "skill-requests.toml").read_text("utf-8"))["requests"]


SKILLS = read_skills()


def installed(request, size):
    """The skills this request meets: its accepted ones, and others drawn for it.

    A smaller draw is always part of a larger one, and every try gets the same. With all 300 the
    list is the same for every request.
    """
    if size >= len(SKILLS):
        return SKILLS
    accepted = request.get("accepted", [])
    others = [skill["name"] for skill in SKILLS if skill["name"] not in accepted]
    random.Random(f"{SEED} {request['id']}").shuffle(others)
    wanted = {*accepted, *others[: size - len(accepted)]}
    return [skill for skill in SKILLS if skill["name"] in wanted]


def line(name, description):
    """One skill's line in the list."""
    return f"- {name}: {description}\n" if description else f"- {name}\n"


def size_of(text):
    """The bytes that `text` takes."""
    return len(text.encode("utf-8"))


def some_in_full(request, skills):
    """Every name, and whole descriptions for as many skills as fit, drawn for this request.

    Halter would keep those of the most used skills. A test has no use to go by, so it draws.
    """
    order = list(skills)
    random.Random(f"{SEED} kept {request['id']}").shuffle(order)
    left = MOST_LIST_BYTES - sum(size_of(line(skill["name"], "")) for skill in skills)
    kept = set()
    for skill in order:
        extra = size_of(line(skill["name"], skill["description"])) - size_of(
            line(skill["name"], "")
        )
        if extra > left:
            break
        left -= extra
        kept.add(skill["name"])
    return "".join(
        line(skill["name"], skill["description"] if skill["name"] in kept else "")
        for skill in skills
    )


def shortened(text, most):
    """`text` cut at a word's end to at most `most` characters."""
    if len(text) <= most:
        return text
    cut = text[: most + 1].rsplit(" ", 1)[0] if " " in text[: most + 1] else text[:most]
    return cut.rstrip(" ,;:.-(")


def all_shortened(skills, most_bytes):
    """Every name, and every description cut to the same length, the longest that fits."""
    low, high = 0, max(len(skill["description"]) for skill in skills)
    while low < high:
        most = (low + high + 1) // 2
        if size_of(_cut_list(skills, most)) <= most_bytes:
            low = most
        else:
            high = most - 1
    return _cut_list(skills, low)


def _cut_list(skills, most):
    """Every name, and every description cut to `most` characters."""
    return "".join(line(s["name"], shortened(s["description"], most)) for s in skills)


def words(text):
    """The words of `text` that tell it from others, without their endings."""
    found = []
    for word in re.findall(r"[a-z0-9]+", text.lower()):
        if len(word) < 2 or word in COMMON:
            continue
        ending = next((e for e in ENDINGS if word.endswith(e) and len(word) - len(e) >= 3), "")
        found.append(word[: len(word) - len(ending)])
    return found


def likely(text, skills, most=HINTED):
    """The skills whose names and descriptions share most with `text`, best first (BM25)."""
    counts = [
        Counter(words((skill["name"].replace("-", " ") + " ") * 2 + skill["description"]))
        for skill in skills
    ]
    lengths = [sum(count.values()) for count in counts]
    average = sum(lengths) / len(lengths)
    scores = [0.0] * len(skills)
    for word in sorted(set(words(text))):
        holders = [place for place, count in enumerate(counts) if word in count]
        rarity = math.log(1 + (len(skills) - len(holders) + 0.5) / (len(holders) + 0.5))
        for place in holders:
            times = counts[place][word]
            scores[place] += (
                rarity * times * 2.2 / (times + 1.2 * (0.25 + 0.75 * lengths[place] / average))
            )
    best = sorted(range(len(skills)), key=lambda place: (-scores[place], skills[place]["name"]))
    return [skills[place] for place in best[:most] if scores[place] > 0]


WAYS = ("some-in-full", "all-shortened", "longer-list", "with-hint")


def block(way, size, request):
    """The list of skills that goes after the system prompt and before the request."""
    chosen = installed(request, size)
    if way == "some-in-full":
        return OPEN_TODAY + some_in_full(request, chosen) + CLOSE
    most = MOST_LONGER_LIST_BYTES if way == "longer-list" else MOST_LIST_BYTES
    return OPEN_STRONGER + all_shortened(chosen, most) + CLOSE


def hint(way, request, size):
    """What goes right after the request's text, or nothing when no word is shared."""
    found = likely(request["text"], installed(request, size)) if way == "with-hint" else []
    if not found:
        return ""
    lines = "".join(
        line(skill["name"], shortened(skill["description"], MOST_HINT_CHARACTERS))
        for skill in found
    )
    return (
        "\n\n<skills_that_may_fit>\nHalter compared the words of this request with your skills. "
        "These share the most with it. They may or may not fit.\n"
        f"{lines}</skills_that_may_fit>"
    )


def opened(command):
    """The names of the skills that a shell command reads, in the order it names them.

    A name counts as a part of a path or in the list of a `for` loop, beside SKILL.md or
    $HALTER_SKILLS. A word that is only searched for, as in `grep -ril docx $HALTER_SKILLS`, opens
    none, also when a skill has that name.
    """
    if "SKILL.md" not in command and "HALTER_SKILLS" not in command:
        return []
    names = {skill["name"] for skill in SKILLS}
    parts = re.findall(r"(?<=[/{,])[A-Za-z0-9][\w-]*|[A-Za-z0-9][\w-]*(?=/)", command)
    for listed in re.findall(r"\bfor\s+\w+\s+in\s+([^;\n]*)", command):
        parts += listed.split()
    return list(dict.fromkeys(part for part in parts if part in names))
