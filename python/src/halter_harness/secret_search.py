"""Find job files that hold a secret, so a batch never uploads a key to Harbor Hub.

An agent is handed the model key, and an agent's log, trace or command output can echo it back.
The batch uploads every job folder before it deletes the server, so each file is searched for each
key first. Only regular files are read: Harbor stores a link in its archive as a link, without
what it points to, and opening one could read a file outside the job.
"""

import os
import stat
from collections.abc import Sequence
from pathlib import Path

# Read in parts, so a large log is never held whole.
CHUNK_BYTES = 1 << 20


class Unreadable(Exception):
    """A settings file or a job file could not be read. The message names it, never a value."""


def secrets_from_settings(settings: Path) -> list[str]:
    """Return the values of a `NAME=value` settings file, skipping blank and `#` lines."""
    try:
        text = settings.read_text()
    except (OSError, UnicodeDecodeError) as error:
        raise Unreadable(f"{settings} could not be read: {type(error).__name__}") from None
    values = []
    for line in text.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#") or "=" not in stripped:
            continue
        value = stripped.split("=", 1)[1].strip()
        if value:
            values.append(value)
    return values


def _holds(path: Path, secrets: Sequence[bytes]) -> bool:
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except OSError as error:
        raise Unreadable(f"{path} could not be read: {type(error).__name__}") from None
    # A secret can lie across two parts, so each part is searched with the tail of the last.
    overlap = max(len(secret) for secret in secrets) - 1
    tail = b""
    with os.fdopen(descriptor, "rb") as file:
        while part := file.read(CHUNK_BYTES):
            window = tail + part
            if any(secret in window for secret in secrets):
                return True
            tail = window[-overlap:] if overlap else b""
    return False


def _refuse_unreadable_folder(error: OSError) -> None:
    raise Unreadable(f"{error.filename} could not be read: {type(error).__name__}")


def files_holding(folder: Path, secrets: Sequence[str]) -> list[str]:
    """Return each regular file under `folder` that holds any of `secrets`, relative and sorted.

    Links are neither followed nor read. Raise `Unreadable` for a file or folder that can't be
    read, since a file that was not searched may hold a secret.
    """
    wanted = [secret.encode() for secret in secrets if secret]
    if not wanted:
        return []
    found = []
    for root, folders, files in os.walk(folder, onerror=_refuse_unreadable_folder):
        folders.sort()
        for name in sorted(files):
            path = Path(root) / name
            try:
                mode = path.lstat().st_mode
            except OSError as error:
                raise Unreadable(f"{path} could not be read: {type(error).__name__}") from None
            if stat.S_ISREG(mode) and _holds(path, wanted):
                found.append(str(path.relative_to(folder)))
    return found
