"""The word search that finds tools for `find_tools` and skills for the hint beside a request."""

import math
import re
from collections import Counter
from collections.abc import Sequence

# Words that say nothing about what a tool or a skill does.
PASSED_OVER = frozenset(
    "a an the and or of to in on for with is are be it this that i my we our you your at by from "
    "as can could would should how what when which use using used need want help me please into "
    "not no do does have has if so its their them they will also all any each more than then "
    "these those".split()
)
ENDINGS = ("ations", "ation", "ings", "ing", "ies", "ed", "es", "s")


def words_of(text: str) -> list[str]:
    """The words of `text` that say something, in lower case and without their endings."""
    apart = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", text)
    words = re.findall(r"[a-z0-9]+", apart.lower())
    return [_stem(word) for word in words if word not in PASSED_OVER and len(word) > 1]


def _stem(word: str) -> str:
    """`word` without its ending, so that one thing and many of it are the same word."""
    for ending in ENDINGS:
        if word.endswith(ending) and len(word) - len(ending) >= 3:
            word = word[: -len(ending)] + ("y" if ending == "ies" else "")
            break
    # `issues` and `deleting` have lost this letter with their ending.
    return word[:-1] if word.endswith("e") and len(word) > 3 else word


def best(query: str, named: Sequence[tuple[str, str]], most: int) -> list[int]:
    """The places in `named`, pairs of a name and a description, that fit `query` best (BM25).

    The words of a name count twice. What shares no word with the query is never found.
    """
    texts = [Counter(words_of(name) * 2 + words_of(told)) for name, told in named]
    lengths = [sum(text.values()) for text in texts]
    average = sum(lengths) / len(lengths)
    scores = [0.0] * len(texts)
    # Sorted, so that equal scores add up the same way in every run.
    for word in sorted(set(words_of(query))):
        holding = [at for at, text in enumerate(texts) if word in text]
        rarity = math.log(1 + (len(texts) - len(holding) + 0.5) / (len(holding) + 0.5))
        for at in holding:
            count = texts[at][word]
            scores[at] += (
                rarity * count * 2.2 / (count + 1.2 * (0.25 + 0.75 * lengths[at] / average))
            )
    first = sorted(range(len(texts)), key=lambda at: -scores[at])[:most]
    return [at for at in first if scores[at] > 0]
