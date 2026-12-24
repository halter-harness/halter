"""Tests for the reader of a benchmark's task folders, on made-up tasks."""

import hashlib
from pathlib import Path

import pytest

from halter_harness.task_pool import (
    Dataset,
    PoolRefused,
    PoolTask,
    dataset_content_digest,
    read_pool,
)

INSTRUCTION = "Make the made-up parser accept empty input.\n"


def write_task(tasks_folder: Path, folder: str, name: str, repository: str | None = None) -> Path:
    """Write a task folder with a task.toml and an instruction, as a benchmark would."""
    task = tasks_folder / folder
    task.mkdir(parents=True)
    metadata = f'\n[metadata]\nrepository_url = "{repository}"\n' if repository else ""
    (task / "task.toml").write_text(f'[task]\nname = "{name}"\n{metadata}')
    (task / "instruction.md").write_text(INSTRUCTION)
    return task


def dataset(tasks_folder: Path) -> Dataset:
    """A made-up dataset over the folder."""
    return Dataset("example-bench", "example/example-bench", "1.0", tasks_folder)


def read(
    tasks_folder: Path, family_of: dict[tuple[str, str], str] | None = None
) -> tuple[PoolTask, ...]:
    """Read a pool that must be readable."""
    pool = read_pool(dataset(tasks_folder), family_of or {})
    assert isinstance(pool, tuple), pool
    return pool


def harbor_digest(task: Path) -> str:
    """Harbor's content hash of a task folder, worked out by hand from its files."""
    outer = hashlib.sha256()
    files = [path for path in task.rglob("*") if path.is_file()]
    for name in sorted(path.relative_to(task).as_posix() for path in files):
        inner = hashlib.sha256((task / name).read_bytes()).hexdigest()
        outer.update(f"{name}\0{inner}\n".encode())
    return f"sha256:{outer.hexdigest()}"


def test_a_task_is_read_with_its_name_digest_and_repository(tmp_path: Path):
    folder = write_task(tmp_path, "parser", "example/fix-the-parser", "https://example.com/parser")
    assert read(tmp_path) == (
        PoolTask(
            benchmark="example-bench",
            name="example/fix-the-parser",
            digest=harbor_digest(folder),
            project="example.com/parser",
        ),
    )


def test_tasks_come_sorted_by_name_not_by_folder(tmp_path: Path):
    write_task(tmp_path, "a", "example/zeta")
    write_task(tmp_path, "b", "example/alpha")
    assert [task.name for task in read(tmp_path)] == ["example/alpha", "example/zeta"]


@pytest.mark.parametrize(
    "url",
    [
        "https://example.com/Team/Parser",
        "https://example.com/team/parser.git",
        "http://example.com/team/parser/",
        " example.com/team/parser ",
    ],
)
def test_spellings_of_one_repository_give_one_project(tmp_path: Path, url: str):
    write_task(tmp_path, "t", "example/t", url)
    assert read(tmp_path)[0].project == "example.com/team/parser"


def test_a_task_without_a_repository_is_its_own_project(tmp_path: Path):
    write_task(tmp_path, "t", "example/fix-the-parser")
    assert read(tmp_path)[0].project == "example/fix-the-parser"


def test_a_family_names_the_project_with_its_repository(tmp_path: Path):
    write_task(tmp_path, "t", "example/t", "https://example.com/parser")
    family_of = {("example-bench", "example/t"): "parsers"}
    assert read(tmp_path, family_of)[0].project == "example.com/parser + parsers"


def test_a_family_of_another_benchmark_does_not_apply(tmp_path: Path):
    write_task(tmp_path, "t", "example/t")
    family_of = {("other-bench", "example/t"): "parsers"}
    assert read(tmp_path, family_of)[0].project == "example/t"


def test_a_folder_without_a_task_toml_is_not_a_task(tmp_path: Path):
    write_task(tmp_path, "t", "example/t")
    (tmp_path / "docs").mkdir()
    (tmp_path / "README.md").write_text("Made-up readme.\n")
    assert len(read(tmp_path)) == 1


def test_a_folder_with_no_task_is_refused(tmp_path: Path):
    refused = read_pool(dataset(tmp_path), {})
    assert isinstance(refused, PoolRefused)
    assert refused.reasons == (f"{tmp_path}: holds no folder with a task.toml",)


def test_a_task_harbor_cant_load_is_refused(tmp_path: Path):
    write_task(tmp_path, "t", "example/t")
    (tmp_path / "t" / "instruction.md").unlink()
    refused = read_pool(dataset(tmp_path), {})
    assert isinstance(refused, PoolRefused)
    assert "Harbor can't load the task" in refused.reasons[0]


def test_a_task_toml_that_does_not_fit_harbor_is_refused(tmp_path: Path):
    write_task(tmp_path, "t", "example/t")
    (tmp_path / "t" / "task.toml").write_text("[task]\nname = 7\n")
    refused = read_pool(dataset(tmp_path), {})
    assert isinstance(refused, PoolRefused)
    assert "Harbor can't load the task" in refused.reasons[0]


def test_two_folders_with_one_task_name_are_refused(tmp_path: Path):
    write_task(tmp_path, "a", "example/t")
    write_task(tmp_path, "b", "example/t")
    refused = read_pool(dataset(tmp_path), {})
    assert isinstance(refused, PoolRefused)
    assert refused.reasons == (f"{tmp_path / 'b'}: a second folder for example/t",)


def test_the_dataset_digest_is_harbors_hash_of_the_sorted_task_digests(tmp_path: Path):
    write_task(tmp_path, "a", "example/zeta")
    write_task(tmp_path, "b", "example/alpha")
    pool = read(tmp_path)
    joined = ",".join(sorted(task.digest.removeprefix("sha256:") for task in pool))
    expected = "sha256:" + hashlib.sha256(joined.encode()).hexdigest()
    assert dataset_content_digest(dataset(tmp_path), pool) == expected


def test_a_family_over_part_of_a_repository_joins_the_whole_repository(tmp_path: Path):
    write_task(tmp_path, "a", "example/a", "https://example.com/x")
    write_task(tmp_path, "b", "example/b", "https://example.com/x")
    write_task(tmp_path, "c", "example/c", "https://example.com/y")
    write_task(tmp_path, "d", "example/d", "https://example.com/z")
    family_of = {("example-bench", "example/a"): "f", ("example-bench", "example/c"): "f"}
    projects = {task.name: task.project for task in read(tmp_path, family_of)}
    joined = "example.com/x + example.com/y + f"
    assert projects == {
        "example/a": joined,
        "example/b": joined,
        "example/c": joined,
        "example/d": "example.com/z",
    }


def test_two_families_joined_by_a_repository_are_one_project(tmp_path: Path):
    write_task(tmp_path, "a", "example/a", "https://example.com/x")
    write_task(tmp_path, "b", "example/b", "https://example.com/x")
    write_task(tmp_path, "c", "example/c")
    write_task(tmp_path, "d", "example/d")
    family_of = {
        ("example-bench", "example/a"): "f",
        ("example-bench", "example/c"): "f",
        ("example-bench", "example/b"): "g",
        ("example-bench", "example/d"): "g",
    }
    projects = {task.project for task in read(tmp_path, family_of)}
    assert projects == {"example.com/x + f + g"}


def test_a_family_named_before_its_repository_still_joins_the_repository(tmp_path: Path):
    write_task(tmp_path, "a", "example/a", "https://example.com/x")
    write_task(tmp_path, "b", "example/b", "https://example.com/x")
    write_task(tmp_path, "c", "example/c")
    family_of = {
        ("example-bench", "example/a"): "a-family",
        ("example-bench", "example/c"): "a-family",
    }
    projects = {task.project for task in read(tmp_path, family_of)}
    assert projects == {"a-family + example.com/x"}


def test_every_task_harbor_cant_load_is_reported(tmp_path: Path):
    for folder in ("a", "b"):
        write_task(tmp_path, folder, f"example/{folder}")
        (tmp_path / folder / "instruction.md").unlink()
    write_task(tmp_path, "c", "example/c")
    write_task(tmp_path, "d", "example/c")
    write_task(tmp_path, "e", "example/c")
    refused = read_pool(dataset(tmp_path), {})
    assert isinstance(refused, PoolRefused)
    assert len(refused.reasons) == 4
