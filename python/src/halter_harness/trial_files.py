"""Guard the files read and written in a trial's folder, which the sandbox could write to."""

import os
import stat
from pathlib import Path

# Far above the longest record a real trial writes, and far below the memory of the machine.
MOST_RECORD_BYTES = 1 << 30


def stays_inside(path: Path, folder: Path) -> bool:
    """Whether a path, with every link followed, stays inside a folder.

    The agent's folder is shared with the sandbox, so a link planted there could point at any
    file on the machine that reads the job.
    """
    return path.resolve().is_relative_to(folder.resolve())


def unreadable_reason(path: Path, folder: Path, most_bytes: int) -> str | None:
    """Say why a file in a trial's folder must not be read, or None when it may be.

    A file must stay inside the folder, be a plain file and hold at most `most_bytes`, so that
    a planted link, a pipe that never ends or a huge file can't reach outside the trial, hang
    the reader or fill its memory.
    """
    if not stays_inside(path, folder):
        return "links outside the trial's folder"
    try:
        found = os.stat(path)
    except OSError as error:
        return f"can't be read: {error.strerror}"
    if not stat.S_ISREG(found.st_mode):
        return "is not a plain file"
    if found.st_size > most_bytes:
        return f"holds more than {most_bytes} bytes"
    return None


def write_new_file(path: Path, content: bytes) -> None:
    """Write a file in a folder the sandbox can also write, never through a link it planted.

    The task's commands can write the agent's logs folder, which is the host's own folder for
    a local sandbox, so an entry already at `path` is removed and the file is made anew. A link
    made again between the two steps makes the write fail with FileExistsError, an OSError.
    """
    if path.is_symlink() or path.is_file():
        path.unlink()
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    with os.fdopen(descriptor, "wb") as file:
        file.write(content)
