"""Find job files that hold a secret, so a batch never uploads a key to Harbor Hub.

An agent is handed the model key, and an agent's log, trace or command output can echo it back.
The batch uploads every job folder before it deletes the server, so each name and each file is
searched for each key first. A link is named too and never read: Harbor uploads a trial's
trajectory by opening its path, so a link a sandbox planted there would send a host file, such as
the key file, to Harbor Hub. A gzip file is searched as it unpacks, since Harbor uploads an
archive it packed earlier as it is.
"""

import gzip
import os
import stat
import zlib
from collections.abc import Sequence
from pathlib import Path
from typing import BinaryIO

# Read in parts, so a large log is never held whole.
CHUNK_BYTES = 1 << 20

# Stands in for a key inside a name that is printed.
MASK = "<key>"


class Unreadable(Exception):
    """A settings file or a job file could not be read. The message names it, never a value."""


def _unquoted(value: str) -> str:
    # systemd and sh both drop one pair of quotes around a value before the agent sees it.
    if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
        return value[1:-1]
    return value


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
        value = _unquoted(stripped.split("=", 1)[1].strip())
        if value:
            values.append(value)
    return values


def _masked(text: str, secrets: Sequence[str]) -> str:
    for secret in secrets:
        text = text.replace(secret, MASK)
    return text


def _unreadable(
    path: object, error: OSError | EOFError | zlib.error, secrets: Sequence[str]
) -> Unreadable:
    return Unreadable(f"{_masked(str(path), secrets)} could not be read: {type(error).__name__}")


def _search(file: BinaryIO, secrets: Sequence[bytes]) -> bool:
    # A secret can lie across two parts, so each part is searched with the tail of the last.
    overlap = max(len(secret) for secret in secrets) - 1
    tail = b""
    while part := file.read(CHUNK_BYTES):
        window = tail + part
        if any(secret in window for secret in secrets):
            return True
        tail = window[-overlap:] if overlap else b""
    return False


def _holds(path: Path, secrets: Sequence[str]) -> bool:
    """Say whether the file holds a secret. A file removed before it was opened holds none."""
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return False
    except OSError as error:
        raise _unreadable(path, error, secrets) from None
    wanted = [secret.encode() for secret in secrets]
    try:
        with os.fdopen(descriptor, "rb") as file:
            if path.suffix != ".gz":
                return _search(file, wanted)
            with gzip.GzipFile(fileobj=file) as unpacked:
                return _search(unpacked, wanted)
    except (OSError, EOFError, zlib.error) as error:
        raise _unreadable(path, error, secrets) from None


def files_holding(folder: Path, secrets: Sequence[str]) -> list[str]:
    """Return each name under `folder` that is a link or holds, or whose file holds, a secret.

    Names are relative to `folder`, sorted, with each secret in them replaced by `<key>`. Links
    are named, since an upload may follow one, and are never followed or read here. A file or
    folder removed during the search is passed over, since nothing is left of it to upload. Raise
    `Unreadable` for one that can't be read, since a file that was not searched may hold a secret.
    """
    wanted = [secret for secret in secrets if secret]
    if not wanted:
        return []

    def refuse_unreadable_folder(error: OSError) -> None:
        if not isinstance(error, FileNotFoundError):
            raise _unreadable(error.filename, error, wanted)

    found = []
    for root, folders, files in os.walk(folder, onerror=refuse_unreadable_folder):
        folders.sort()
        for name in [*folders, *sorted(files)]:
            path = Path(root) / name
            relative = str(path.relative_to(folder))
            try:
                mode = os.lstat(path).st_mode
            except FileNotFoundError:
                continue
            except OSError as error:
                raise _unreadable(path, error, wanted) from None
            in_name = any(secret in name for secret in wanted)
            if in_name or stat.S_ISLNK(mode) or (stat.S_ISREG(mode) and _holds(path, wanted)):
                found.append(_masked(relative, wanted))
    return sorted(found)
