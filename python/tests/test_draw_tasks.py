"""Check that the task draw skips GPU tasks and gives the same order for the same seed."""

import sys
from pathlib import Path

import pytest

from halter_harness.draw_tasks import draw, main, tasks_without_gpu


def make_dataset(folder: Path) -> Path:
    for name, gpus in [
        ("alpha", 0),
        ("bravo", 1),
        ("charlie", None),
        ("delta", 0),
        ("echo", 0),
        ("foxtrot", 2),
    ]:
        task = folder / name
        task.mkdir()
        environment = "" if gpus is None else f"gpus = {gpus}\n"
        (task / "task.toml").write_text(
            f'[task]\nname = "example/{name}"\n[environment]\n{environment}'
        )
    (folder / "notes").mkdir()
    return folder


def test_tasks_that_need_a_gpu_or_lack_a_task_file_are_left_out(tmp_path: Path) -> None:
    assert tasks_without_gpu(make_dataset(tmp_path)) == ["alpha", "charlie", "delta", "echo"]


def test_the_same_seed_gives_the_same_order_whatever_order_the_names_come_in() -> None:
    names = sorted(f"task-{number}" for number in range(20))
    first = draw(names, 7)
    assert draw(list(reversed(names)), 7) == first
    assert sorted(first) == names
    assert first != names


def test_another_seed_gives_another_order() -> None:
    names = sorted(f"task-{number}" for number in range(20))
    assert draw(names, 7) != draw(names, 8)


def test_main_prints_the_drawn_order(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    dataset = make_dataset(tmp_path)
    monkeypatch.setattr(sys, "argv", ["halter-draw-tasks", str(dataset), "7"])
    assert main() == 0
    printed = capsys.readouterr().out.split()
    assert printed == draw(["alpha", "charlie", "delta", "echo"], 7)


@pytest.mark.parametrize(
    "argv",
    [
        ["halter-draw-tasks"],
        ["halter-draw-tasks", "a", "1", "b"],
        ["halter-draw-tasks", "a", "2026-12-15"],
    ],
)
def test_main_refuses_the_wrong_arguments(argv: list[str], monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(sys, "argv", argv)
    assert main() == 2


def test_main_fails_on_a_folder_with_no_tasks(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(sys, "argv", ["halter-draw-tasks", str(tmp_path), "7"])
    assert main() == 1


def test_main_fails_on_a_task_file_that_is_not_toml(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (tmp_path / "broken").mkdir()
    (tmp_path / "broken" / "task.toml").write_text("[environment\n")
    monkeypatch.setattr(sys, "argv", ["halter-draw-tasks", str(tmp_path), "7"])
    assert main() == 1
