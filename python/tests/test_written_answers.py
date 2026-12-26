"""Tests for reading the short values at the end of a reply."""

import pytest

from halter_harness.written_answers import is_right_as_a_set, is_right_in_order, values_in


@pytest.mark.parametrize(
    ("reply", "values"),
    [
        ("ANSWER: 4; 30", ["4", "30"]),
        ("It is so.\n\n**ANSWER:** `4`; **30**.\n", ["4", "30"]),
        ("ANSWER: 5\nNo, wait.\nAnswer: 4", ["4"]),
        ("- ANSWER: A: no; B = yes; (C) No.", ["no", "yes", "no"]),
        ("ANSWER: 114,688; lib/a.rb", ["114688", "lib/a.rb"]),
        ("ANSWER: one, two", ["one", "two"]),
        ("ANSWER: none (closed; no answer); run()", ["none", "run"]),
        ("ANSWER: 114688 (112 * 1024 (the most)); (none)", ["114688", "none"]),
        ("ANSWER: A. 501; **B** - 400; C no; case D: yes", ["501", "400", "no", "yes"]),
        ("ANSWER: 501,400,none", ["501", "400", "none"]),
        ("ANSWER: 114,688, lib/a.rb", ["114688", "lib/a.rb"]),
        ("ANSWER: one, two, and three", ["one", "two", "three"]),
        ("ANSWER: one and two", ["one", "two"]),
        ("ANSWER: one; two; and three", ["one", "two", "three"]),
        ("ANSWER:", []),
        ("The answer is 4", None),
    ],
)
def test_the_values_are_read_without_what_is_around_them(
    reply: str, values: list[str] | None
) -> None:
    assert values_in(reply) == values


@pytest.mark.parametrize(
    ("said", "is_right"),
    [
        ("22.5; src/mod.rs", True),
        ("22.50 minutes; ./src/mod.rs:12", True),
        ("22.5; `Src/mod.rs:12-14`", True),
        ("22.5", False),
        ("22.5; src/mod.rs; 3", False),
        ("src/mod.rs; 22.5", False),
        ("2; src/mod.rs", False),
        ("22.5; other/src/mod.rs", False),
        ("22.5; tests/mod.rs", False),
        ("22.5 to 30; src/mod.rs", False),
        ("about 22.5; src/mod.rs", False),
    ],
)
def test_each_value_has_to_be_right_at_its_place(said: str, is_right: bool) -> None:
    assert is_right_in_order(f"ANSWER: {said}", [["22.5"], ["src/mod.rs"]]) is is_right


@pytest.mark.parametrize(
    ("said", "is_right"),
    [
        ("40", True),
        ("40 s", True),
        ("40secs", True),
        ("40.0 seconds in all", True),
        ("40 ms", False),
        ("40 minutes", False),
        ("41 seconds", False),
    ],
)
def test_a_unit_that_the_answer_names_can_be_left_out_but_not_be_another(
    said: str, is_right: bool
) -> None:
    assert is_right_in_order(f"ANSWER: {said}", [["40 [seconds]"]]) is is_right


def test_any_way_of_writing_a_value_that_is_listed_is_right() -> None:
    ways = [["1 month", "one month"]]
    assert is_right_in_order("ANSWER: One month", ways)
    assert is_right_in_order("ANSWER: 1 month", ways)
    assert not is_right_in_order("ANSWER: 1 day", ways)


@pytest.mark.parametrize(
    ("said", "is_right"),
    [
        ("tag; `check`", True),
        ("check, tag", True),
        ("check; tag; tag", True),
        ("check", False),
        ("check; tag; copy", False),
    ],
)
def test_a_set_has_to_be_whole_and_hold_nothing_else(said: str, is_right: bool) -> None:
    assert is_right_as_a_set(f"ANSWER: {said}", ["check", "tag"]) is is_right


def test_a_reply_with_no_answer_line_is_wrong() -> None:
    assert not is_right_in_order("4", [["4"]])
    assert not is_right_as_a_set("check", ["check"])
