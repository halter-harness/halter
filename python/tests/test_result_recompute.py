"""Tests for how a written result is compared with the one its rows give."""

import pytest

from halter_harness.result_recompute import _differences


@pytest.mark.parametrize(
    ("written", "worked_out"),
    [
        (True, False),
        (False, True),
        (True, 1),
        (0, False),
        (1, "1"),
        ("1", 1),
        ({}, 1.0),
        (1.0, {}),
        ([], 1.0),
        (1.0, []),
        ("keep", "not-proven"),
        ("not-proven", "keep"),
    ],
)
def test_values_of_another_type_or_value_differ(written: object, worked_out: object) -> None:
    assert _differences({"a": written}, {"a": worked_out}, "") == ["a"]


def test_a_list_differs_at_the_item_that_changed() -> None:
    assert _differences({"a": [1.0, 2.0]}, {"a": [1.0, 3.0]}, "") == ["a/1"]


def test_lists_of_another_length_differ_as_a_whole() -> None:
    assert _differences({"a": [1.0]}, {"a": [1.0, 2.0]}, "") == ["a"]


def test_numbers_within_one_part_in_a_billion_match() -> None:
    assert _differences({"a": [1.0, True, "x"]}, {"a": [1.0 + 1e-12, True, "x"]}, "") == []
