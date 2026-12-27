"""Tests for the made-up folders with very long lines."""

from pathlib import Path

import pytest

from halter_harness.long_line_folders import GROUPS, MadeFolder, digest, made_folders

FOLDERS = made_folders()
END = 8 * 1024


def cut_in_the_middle(printed: str) -> str:
    """What is shown when only the middle of a long output is cut."""
    assert len(printed) > 2 * END
    return f"{printed[:END]}\n[...]\n{printed[-END:]}"


def long_lines_shortened(printed: str) -> str:
    """What is shown when lines over 2,000 bytes are shortened first."""
    lines = [
        line if len(line) <= 2000 else f"{line[:1000]}[...]{line[-500:]}"
        for line in printed.splitlines()
    ]
    return "\n".join(lines)


def printed_by_likely_commands(made: MadeFolder) -> list[str]:
    """What `cat`, `grep` and `grep -rn` print."""
    numbered = [
        (number, line)
        for number, line in enumerate(made.text.splitlines(), start=1)
        if made.search in line
    ]
    return [
        made.text,
        "".join(f"{line}\n" for _, line in numbered),
        "".join(f"./{made.path}:{number}:{line}\n" for number, line in numbered),
    ]


def test_there_are_eight_folders_of_each_group_and_each_asks_for_five_values() -> None:
    assert [made.group for made in FOLDERS] == list(GROUPS) * 8
    assert len({made.id for made in FOLDERS}) == 24
    assert all(len(set(made.answer)) == 5 for made in FOLDERS)


@pytest.mark.parametrize("made", FOLDERS, ids=lambda made: made.id)
def test_only_the_far_value_is_ever_out_of_sight_and_where_its_group_says(
    made: MadeFolder,
) -> None:
    seen_today, seen_shortened = {
        "hidden": (False, False),
        "crowded-out": (False, True),
        "shown-today": (True, False),
    }[made.group]
    for printed in printed_by_likely_commands(made):
        today, shortened = cut_in_the_middle(printed), long_lines_shortened(printed)
        assert len(shortened) < 2 * END
        for value in made.answer:
            is_far = value == made.far
            assert (value in today) is (seen_today or not is_far), value
            assert (value in shortened) is (seen_shortened or not is_far), value


@pytest.mark.parametrize("made", FOLDERS, ids=lambda made: made.id)
def test_the_search_finds_every_value_and_no_line_without_one(made: MadeFolder) -> None:
    lines = [line for line in made.text.splitlines() if made.search in line.lower()]
    assert all(any(value in line for value in made.answer) for line in lines)
    assert made.text.lower().count(made.search) >= 5
    for value in made.answer:
        assert value in "\n".join(lines)
        assert value not in made.question
        others = [line for line in made.text.splitlines() if line not in lines]
        assert value not in "\n".join(others)


def test_the_same_folders_are_made_each_time_and_a_change_shows_in_the_digest(
    tmp_path: Path,
) -> None:
    again = made_folders()
    assert again == FOLDERS
    assert digest(again) == digest(FOLDERS)
    assert digest(again[1:]) != digest(FOLDERS)
    again[0].make(tmp_path / "work")
    files = [path for path in tmp_path.rglob("*") if path.is_file()]
    assert files == [tmp_path / "work" / again[0].path]
    assert files[0].read_text() == again[0].text
