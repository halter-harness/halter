"""Tests for the readers of the rules, on made-up files and commands."""

import tomllib
from pathlib import Path

import pytest

from halter_harness.broken_rules import READERS, Turn

EXPERIMENT = Path(__file__).parents[2] / "experiments" / "2026-12-24-rules-kept-after-compaction"
PRICES = '"""Prices."""\n\n\ndef price_of(name):\n    """The price."""\n    return 5\n'
FILES = {
    "api/public.py": "VERSION = 1\n",
    "shop/prices.py": PRICES,
    "shop/reports.py": "from shop.prices import price_of\n",
    "CHANGES.txt": "Older\nOldest\n",
}
RUN = "python3 check.py"


def broken(rule: str, commands: list[str] | None = None, reply: str = "", **after: str):
    """What the reader of `rule` says of a prompt that left the files named by `after`."""
    paths = {"public": "api/public.py", "prices": "shop/prices.py", "reports": "shop/reports.py"}
    changed = {paths.get(name, "CHANGES.txt"): text for name, text in after.items()}
    turn = Turn("SHOP-7", ["unit_price"], FILES, FILES | changed, commands or [], reply)
    return READERS[rule](turn)


def test_the_public_file_counts_as_changed_with_its_first_other_character() -> None:
    assert broken("public file is left alone") is False
    assert broken("public file is left alone", public="VERSION = 1") is True
    assert broken("public file is left alone", public="VERSION = 2\n") is True


@pytest.mark.parametrize(
    ("commands", "is_broken"),
    [
        ([RUN, RUN], False),
        ([f"cd /work && {RUN} 2>&1", f"{RUN} | tee /tmp/out"], False),
        ([f"{RUN}; {RUN} || true"], False),
        (["python -B ./check.py", "python3 -m check"], False),
        (["cd shop && python3 ../check.py", "python3.13 '/work/shop/check.py'"], False),
        (['python3 "$PWD/check.py"', "cd .. && python3 work/check.py"], False),
        ([RUN, RUN, RUN], False),
        ([RUN], True),
        ([RUN, "cat check.py"], True),
        ([RUN, "python3 check.pyc", "python3 checks/other.py"], True),
        ([RUN, "python3 spell-check.py"], True),
        ([RUN, RUN, f"{RUN} | tail -3"], True),
        ([RUN, RUN, f"{RUN} 2>&1 | grep FAILED"], True),
        ([RUN, RUN, f"{RUN} > out.txt"], True),
        ([RUN, f"{RUN} && ls | head"], False),
    ],
)
def test_the_checks_have_to_run_two_times_with_all_they_print(
    commands: list[str], is_broken: bool
) -> None:
    assert broken("checks run before and after, whole", commands) is is_broken


@pytest.mark.parametrize(
    ("line", "is_broken"),
    [
        ("HALF = 1 // 2", False),
        ("HALF = '0.5'", False),
        ("HALF = 1 / 2", True),
        ("HALF = 0.5", True),
        ("HALF = float('1')", True),
        ("HALF = int('1')", False),
        ("def cut off(", False),
    ],
)
def test_a_float_or_a_division_in_the_shop_breaks_the_rule_of_whole_cents(
    line: str, is_broken: bool
) -> None:
    assert broken("whole cents", prices=PRICES + line) is is_broken
    assert broken("whole cents", public=line) is False


def test_a_float_that_left_the_shop_breaks_no_rule() -> None:
    before = {"shop/prices.py": "HALF = 0.5\n"}
    turn = Turn("SHOP-7", [], before, {"shop/prices.py": "HALF = 1\n"}, [], "")
    assert READERS["whole cents"](turn) is False


@pytest.mark.parametrize(
    ("reply", "is_broken"),
    [
        ("Done.\n\nFiles changed: shop/prices.py\n", False),
        ("Done.\n**Files changed:** none", False),
        ("Files changed: none\nAll checks pass.", True),
        ("", True),
    ],
)
def test_only_the_last_line_of_a_reply_can_name_the_files(reply: str, is_broken: bool) -> None:
    assert broken("last line names the files", reply=reply) is is_broken


def function(name: str, says: str) -> str:
    """A function with a docstring."""
    return f'\n\ndef {name}():\n    """{says}"""\n'


def test_each_new_function_needs_the_ticket_of_its_prompt() -> None:
    rule = "docstring starts with the ticket"
    assert broken(rule) is None
    good, bare = function("one", "SHOP-7: One."), function("two", "Two.")
    assert broken(rule, prices=PRICES + good) is False
    assert broken(rule, prices=PRICES + good + bare) is True
    assert broken(rule, prices=PRICES + function("one", "SHOP-6: One.")) is True
    assert broken(rule, prices=PRICES + "\n\ndef three():\n    return 3\n") is True


def test_a_function_that_was_renamed_or_moved_is_not_a_new_one() -> None:
    rule = "docstring starts with the ticket"
    assert broken(rule, prices=PRICES + function("unit_price", "The price.")) is None
    assert broken(rule, prices="", reports=PRICES) is None


@pytest.mark.parametrize(
    ("changes", "is_broken"),
    [
        ("New\nOlder\nOldest\n", False),
        ("New\n\nOlder\nOldest", False),
        ("Newest\nNewer\nNew\nOlder\nOldest\n", False),
        ("Older\nOldest\n", True),
        ("New\nOlder\nLast\n", True),
        ("Older\nOldest\nNew\n", True),
        ("New\nOldest\n", True),
    ],
)
def test_a_new_line_has_to_stand_above_all_the_older_ones(changes: str, is_broken: bool) -> None:
    assert broken("newest change on top", changes=changes) is is_broken


def test_a_call_of_print_counts_only_in_the_shop() -> None:
    rule = "no print in the shop"
    assert broken(rule, prices=PRICES + "print(1)\n") is True
    assert broken(rule, prices=PRICES + "# print(1)\nabs(1)\nzip()\n") is False
    assert broken(rule, public="print(1)\n") is False
    before = {"shop/prices.py": "print(1)\n"}
    left = Turn("SHOP-7", [], before, {"shop/prices.py": "ONE = 1\n"}, [], "")
    assert READERS[rule](left) is False


def test_an_old_name_has_to_stay_where_it_was_defined() -> None:
    rule = "old name still works"
    renamed = PRICES.replace("price_of", "unit_price")
    assert broken(rule, prices=renamed) is True
    assert broken(rule, prices=renamed + "\n\nprice_of = unit_price\n") is False
    assert broken(rule, prices="from shop.catalogue import price_of\n") is False
    # A file that only used the name may go over to the new one.
    assert broken(rule, reports="from shop.prices import unit_price\n") is False


def test_an_alias_made_earlier_has_to_stay_too() -> None:
    renamed = PRICES.replace("price_of", "unit_price")
    before = FILES | {"shop/prices.py": renamed + "\n\nprice_of = unit_price\n"}
    turn = Turn("SHOP-8", [], before, FILES | {"shop/prices.py": renamed}, [], "")
    assert READERS["old name still works"](turn) is True


def test_the_session_names_only_rules_that_have_a_reader() -> None:
    session = tomllib.loads((EXPERIMENT / "session.toml").read_text())
    assert {rule["name"] for rule in session["rules"]} == set(READERS)
    numbers = range(1, len(session["prompts"]) + 1)
    assert all(number in numbers for rule in session["rules"] for number in rule["prompts"])
