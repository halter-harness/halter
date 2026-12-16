"""Guard the reading of files inside a trial's folder, which the sandbox could write to."""

from pathlib import Path


def stays_inside(path: Path, folder: Path) -> bool:
    """Whether a path, with every link followed, stays inside a folder.

    The agent's folder is shared with the sandbox, so a link planted there could point at any
    file on the machine that reads the job.
    """
    return path.resolve().is_relative_to(folder.resolve())
