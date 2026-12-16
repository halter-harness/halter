"""Check that seeded draws stay in range and repeat exactly for the same seed."""

import random

import pytest

from halter_harness.seeded_random import random_index, shuffled


class FixedGenerator(random.Random):
    """A generator whose random() always gives the same number."""

    def __init__(self, value: float) -> None:
        super().__init__(0)
        self.value = value

    def random(self) -> float:
        return self.value


@pytest.mark.parametrize("count", [1, 2, 3, 7, 10, 1_000_003, 2**52 + 1])
def test_the_largest_random_number_gives_the_last_index_and_never_the_count(count: int) -> None:
    assert random_index(FixedGenerator(1.0 - 2.0**-53), count) == count - 1


def test_zero_gives_the_first_index_and_a_middle_number_a_middle_index() -> None:
    assert random_index(FixedGenerator(0.0), 10) == 0
    assert random_index(FixedGenerator(0.55), 10) == 5


@pytest.mark.parametrize("count", [0, -1])
def test_drawing_from_no_numbers_is_refused(count: int) -> None:
    with pytest.raises(ValueError):
        random_index(random.Random(1), count)


def test_every_index_is_drawn_about_equally_often() -> None:
    generator = random.Random(3)
    counts = [0] * 4
    for _ in range(4000):
        counts[random_index(generator, 4)] += 1
    assert all(900 <= count <= 1100 for count in counts), counts


def test_shuffles_are_pinned_by_their_seed() -> None:
    # Built from random() alone, so these orders hold on every Python version. The second shuffle
    # shows that the first took exactly one draw per swap.
    generator = random.Random(7)
    assert shuffled(list("abcdefgh"), generator) == ["f", "e", "g", "h", "a", "d", "b", "c"]
    assert shuffled(list("abcd"), generator) == ["b", "d", "a", "c"]


def test_a_shuffle_keeps_every_value_and_leaves_its_input_alone() -> None:
    values = list(range(50))
    order = shuffled(values, random.Random(11))
    assert values == list(range(50))
    assert sorted(order) == values
    assert order != values


def test_a_shuffle_puts_each_value_first_about_equally_often() -> None:
    generator = random.Random(5)
    firsts = [0] * 3
    for _ in range(3000):
        firsts[shuffled([0, 1, 2], generator)[0]] += 1
    assert all(900 <= count <= 1100 for count in firsts), firsts


def test_a_shuffle_of_no_values_or_one_value_gives_the_same_list() -> None:
    assert shuffled([], random.Random(1)) == []
    assert shuffled(["only"], random.Random(1)) == ["only"]
