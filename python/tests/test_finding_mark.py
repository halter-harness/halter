"""Tests of the mark that says how sure an inspector is of a finding."""

import pytest

from halter_harness.finding_mark import is_sure, without_mark


@pytest.mark.parametrize(
    ("mark", "sure"),
    [
        ("SURE, HIGH. ", True),
        ("NOT SURE, LOW. ", False),
        ("LOW, NOT SURE: ", False),
        ('"[NOT SURE, LOW]" ', False),
        ("**NOT_SURE** - ", False),
        ("_NOT SURE_, LOW. ", False),
        ("NOT SURE, MEDIUM-HIGH. ", False),
        ("SURE, HIGH severity. ", True),
        ("SURE | HIGH | ", True),
        ("NOT SURE. LOW. ", False),
        ("Medium / not sure: ", False),
        ("HIGH. ", True),
        ("", True),
    ],
)
@pytest.mark.parametrize(
    "words",
    [
        "The export is empty.",
        "`export` prints nothing.",
        "--export prints nothing.",
        "Low stock items are missing. NOT SURE why.",
        "High load, not sure how high, empties the export.",
        "HIGH_LOAD empties the export.",
    ],
)
def test_a_mark_is_read_and_only_the_mark_is_taken_off(mark: str, sure: bool, words: str) -> None:
    """A finding without a mark is a sure one."""
    assert is_sure(mark + words) == sure
    assert without_mark(mark + words) == words


@pytest.mark.parametrize("mark", ["", "SURE. ", "NOT SURE, HIGH. "])
def test_words_after_a_full_stop_that_look_like_a_mark_are_kept(mark: str) -> None:
    words = "LOW severity issues are not counted."
    assert without_mark(mark + words) == words
