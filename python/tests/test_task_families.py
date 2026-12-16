"""Tests for the reader of the task family map, on made-up maps."""

from pathlib import Path

import pytest

from halter_harness.task_families import FamiliesRefused, read_families

FAMILY = """
[[family]]
benchmark = "example-bench"
name = "{name}"
reason = "Both tasks work on the same made-up repository."
tasks = [{tasks}]
"""


def write_map(tmp_path: Path, text: str) -> Path:
    """Write a family map and return its path."""
    path = tmp_path / "families.toml"
    path.write_text(text)
    return path


def family(name: str = "parser", tasks: str = '"example/a", "example/b"') -> str:
    """One [[family]] table as TOML."""
    return FAMILY.format(name=name, tasks=tasks)


def reasons_for(tmp_path: Path, text: str) -> str:
    """Read a map that must be refused, and return its reasons as one text."""
    refused = read_families(write_map(tmp_path, text))
    assert isinstance(refused, FamiliesRefused), refused
    return "\n".join(refused.reasons)


def test_each_task_of_a_family_maps_to_the_family(tmp_path: Path):
    text = family() + family("shell", '"example/c", "example/d", "example/e"')
    assert read_families(write_map(tmp_path, text)) == {
        ("example-bench", "example/a"): "parser",
        ("example-bench", "example/b"): "parser",
        ("example-bench", "example/c"): "shell",
        ("example-bench", "example/d"): "shell",
        ("example-bench", "example/e"): "shell",
    }


def test_a_map_with_no_family_maps_nothing(tmp_path: Path):
    assert read_families(write_map(tmp_path, "# No families yet.\n")) == {}


def test_one_family_name_may_be_used_in_two_benchmarks(tmp_path: Path):
    text = family() + family().replace("example-bench", "other-bench")
    family_of = read_families(write_map(tmp_path, text))
    assert isinstance(family_of, dict) and len(family_of) == 4


def test_a_task_in_two_families_is_refused(tmp_path: Path):
    text = family() + family("shell", '"example/b", "example/c"')
    assert "example/b is in both 'parser' and 'shell'" in reasons_for(tmp_path, text)


def test_a_family_named_twice_is_refused(tmp_path: Path):
    text = family() + family(tasks='"example/c", "example/d"')
    assert "family 'parser' of example-bench is named twice" in reasons_for(tmp_path, text)


@pytest.mark.parametrize("tasks", ['"example/a"', '"example/a", "example/a"', ""])
def test_a_family_of_fewer_than_two_tasks_is_refused(tmp_path: Path, tasks: str):
    reasons = reasons_for(tmp_path, family(tasks=tasks))
    assert "family 1: needs at least two different tasks" in reasons


@pytest.mark.parametrize("key", ["benchmark", "name", "reason"])
def test_a_family_without_its_text_fields_is_refused(tmp_path: Path, key: str):
    text = "\n".join(line for line in family().splitlines() if not line.startswith(key))
    assert f"family 1: needs a non-empty text `{key}`" in reasons_for(tmp_path, text)


def test_a_family_with_an_empty_reason_is_refused(tmp_path: Path):
    text = family().replace(
        'reason = "Both tasks work on the same made-up repository."', 'reason = ""'
    )
    assert "needs a non-empty text `reason`" in reasons_for(tmp_path, text)


@pytest.mark.parametrize("tasks", ['tasks = "example/a"', "tasks = [1, 2]"])
def test_tasks_that_are_not_a_list_of_names_are_refused(tmp_path: Path, tasks: str):
    text = family().replace('tasks = ["example/a", "example/b"]', tasks)
    assert "family 1: needs `tasks`, a list of task names" in reasons_for(tmp_path, text)


def test_a_family_key_that_is_not_a_list_of_tables_is_refused(tmp_path: Path):
    assert "must be a list of [[family]] tables" in reasons_for(tmp_path, 'family = "x"\n')


def test_a_family_entry_that_is_not_a_table_is_refused(tmp_path: Path):
    assert "family 1: is not a table" in reasons_for(tmp_path, 'family = ["x"]\n')


def test_a_map_that_is_not_toml_is_refused(tmp_path: Path):
    assert "can't be read" in reasons_for(tmp_path, "[[family]\n")


def test_a_missing_map_is_refused(tmp_path: Path):
    refused = read_families(tmp_path / "missing.toml")
    assert isinstance(refused, FamiliesRefused)
    assert "can't be read" in refused.reasons[0]


def test_every_bad_family_is_reported_at_once(tmp_path: Path):
    reasons = reasons_for(tmp_path, family(tasks='"example/a"') + family("shell", ""))
    assert "family 1:" in reasons and "family 2:" in reasons


@pytest.mark.parametrize("table", ["families", "Family"])
def test_a_misspelt_table_name_is_refused(tmp_path: Path, table: str):
    text = family().replace("[[family]]", f"[[{table}]]")
    assert f"only [[family]] tables belong here, not ['{table}']" in reasons_for(tmp_path, text)


def test_a_family_with_an_unknown_key_is_refused(tmp_path: Path):
    text = family().replace("tasks = [", 'task = "example/c"\ntasks = [')
    assert "family 1: has keys a family doesn't have: ['task']" in reasons_for(tmp_path, text)


def test_the_committed_map_reads_with_every_family_in_terminal_bench():
    path = Path(__file__).parents[2] / "experiments" / "splits" / "harness-board-families.toml"

    family_of = read_families(path)

    assert not isinstance(family_of, FamiliesRefused), family_of
    assert {benchmark for benchmark, _ in family_of} == {"terminal-bench"}
    assert all(task.startswith("terminal-bench/") for _, task in family_of)
    assert len(set(family_of.values())) == 8
