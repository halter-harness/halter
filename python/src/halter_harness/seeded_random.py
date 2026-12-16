"""Random draws that a seed repeats on any Python version.

Python promises that `random()` gives the same sequence for the same seed from version to
version, and makes no such promise for `randrange`, `choice` or `shuffle`. Every draw here is
built from `random()` alone, so a recorded seed gives the same result on another machine.
"""

import random
from collections.abc import Sequence


def random_index(generator: random.Random, count: int) -> int:
    """Return a whole number from 0 to count - 1, each equally likely.

    `random()` is at most 1 - 2**-53, and its product with a whole number below 2**53 never
    rounds up to that number, so the result is always below `count`. Raises ValueError when
    count is below 1.
    """
    if count < 1:
        raise ValueError(f"there must be at least one number to draw from, not {count}")
    return int(generator.random() * count)


def shuffled[T](values: Sequence[T], generator: random.Random) -> list[T]:
    """Return a new list holding the values in a random order, by the Fisher-Yates shuffle."""
    order = list(values)
    for last in range(len(order) - 1, 0, -1):
        pick = random_index(generator, last + 1)
        order[last], order[pick] = order[pick], order[last]
    return order
