"""Draw benchmark tasks in a fixed random order, so a smoke run's tasks can be drawn again."""

import random
import sys
import tomllib
from pathlib import Path


def tasks_without_gpu(dataset: Path) -> list[str]:
    """Name every task folder in the dataset whose task.toml asks for no GPU, in sorted order."""
    names = []
    for task_file in sorted(dataset.glob("*/task.toml")):
        config = tomllib.loads(task_file.read_text())
        if config.get("environment", {}).get("gpus", 0) == 0:
            names.append(task_file.parent.name)
    return names


def draw(names: list[str], seed: int) -> list[str]:
    """Shuffle the names with the seed. The same names and seed always give the same order."""
    order = sorted(names)
    random.Random(seed).shuffle(order)
    return order


def main() -> int:
    """Print the dataset's tasks without a GPU in drawn order, one per line.

    A run takes the first tasks it needs. A task that fails a check is swapped for the next one
    not yet used, so the swaps can be drawn again too.
    """
    if len(sys.argv) != 3 or not sys.argv[2].isdigit():
        print("usage: halter-draw-tasks <dataset folder> <seed, a whole number>", file=sys.stderr)
        return 2
    try:
        names = tasks_without_gpu(Path(sys.argv[1]))
    except tomllib.TOMLDecodeError as error:
        print(f"a task.toml is not valid TOML: {error}", file=sys.stderr)
        return 1
    if not names:
        print(f"no tasks without a GPU in {sys.argv[1]}", file=sys.stderr)
        return 1
    for name in draw(names, int(sys.argv[2])):
        print(name)
    return 0


if __name__ == "__main__":
    sys.exit(main())
