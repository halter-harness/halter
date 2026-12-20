"""Find job files that hold a secret, so a batch never uploads a key to Harbor Hub.

An agent is handed the model key, and an agent's log, trace or command output can echo it back.
The batch uploads every job folder before it deletes the server, so each name and each file is
searched for each key first. A link is named too and never read: Harbor uploads a trial's
trajectory by opening its path, so a link a sandbox planted there would send a host file, such as
the key file, to Harbor Hub. A gzip file is searched as it unpacks, since Harbor uploads an
archive it packed earlier as it is.

A key in a plain text file can be replaced with `<key>` first, since a model that read the key
in its sandbox can print it in a log, and refusing the upload for that would keep a paid server
waiting for a person. A key in a name, a packed archive or a file that is not text, a link and an
unreadable file are still only named, for the batch to refuse.
"""

import codecs
import gzip
import os
import stat
import tempfile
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


# A shorter value could be ordinary text, such as a model's name, which masking would change in
# every result. It is left for the search to refuse instead.
SHORTEST_MASKED_KEY = 16


class _NotText(Exception):
    """A file holds a NUL byte or bytes that are not UTF-8, so a shorter key would break it."""


def _write_masked(source: BinaryIO, target: BinaryIO, secrets: Sequence[bytes]) -> None:
    # The longest key goes first, so a key inside a longer one can't leave part of the longer one.
    longest_first = sorted(secrets, key=len, reverse=True)
    # The last bytes of each part wait for the next one, since a key can lie across two parts.
    overlap = len(longest_first[0]) - 1
    decoder = codecs.getincrementaldecoder("utf-8")()
    tail = b""
    try:
        while part := source.read(CHUNK_BYTES):
            if b"\0" in part:
                raise _NotText
            decoder.decode(part)
            window = tail + part
            for secret in longest_first:
                window = window.replace(secret, MASK.encode())
            kept = min(overlap, len(window))
            target.write(window[: len(window) - kept])
            tail = window[len(window) - kept :]
        decoder.decode(b"", final=True)
    except UnicodeDecodeError:
        raise _NotText from None
    target.write(tail)


def _mask_file(path: Path, secrets: Sequence[str]) -> bool:
    """Replace each secret in a text file with `<key>` and say whether it was replaced.

    The masked copy is written beside the file under a new name and renamed over it, so a cut
    leaves the whole old file. The copy keeps the file's mode. A file removed before it was opened,
    and a file that is not UTF-8 text, are left as they are. Raise `Unreadable` when the file
    can't be read or rewritten, or changed while it was copied.
    """
    if not _holds(path, secrets):
        return False
    wanted = [secret.encode() for secret in secrets]
    try:
        source_descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return False
    except OSError as error:
        raise _unreadable(path, error, secrets) from None
    masking: Path | None = None
    try:
        with os.fdopen(source_descriptor, "rb") as source:
            opened = os.fstat(source.fileno())
            target_descriptor, name = tempfile.mkstemp(
                dir=path.parent, prefix=f".{path.name}.", suffix=".masking"
            )
            masking = Path(name)
            with os.fdopen(target_descriptor, "wb") as target:
                os.fchmod(target.fileno(), stat.S_IMODE(opened.st_mode))
                _write_masked(source, target, wanted)
        now = os.lstat(path)
        if (now.st_ino, now.st_size, now.st_mtime_ns) != (
            opened.st_ino,
            opened.st_size,
            opened.st_mtime_ns,
        ):
            masking.unlink()
            raise Unreadable(f"{_masked(str(path), secrets)} changed while its key was replaced")
        os.replace(masking, path)
    except _NotText:
        if masking is not None:
            masking.unlink(missing_ok=True)
        return False
    except OSError as error:
        if masking is not None:
            masking.unlink(missing_ok=True)
        raise _unreadable(path, error, secrets) from None
    return True


def mask_secrets(folder: Path, secrets: Sequence[str]) -> list[str]:
    """Replace each secret with `<key>` in every plain text file under `folder`, and name them.

    Names are relative to `folder` and sorted. Only secrets of `SHORTEST_MASKED_KEY` characters or
    more are replaced. A shorter secret, a file whose name holds a secret, a gzip file, a file
    that is not UTF-8 text and a link are left as they are, for `files_holding` to name. A folder
    that can't be listed is passed over for the same reason. Raise `Unreadable` for a file that
    can't be read or rewritten, or that changed while it was copied, naming it with each secret
    masked.
    """
    wanted = [secret for secret in secrets if len(secret) >= SHORTEST_MASKED_KEY]
    if not wanted:
        return []
    masked = []
    for root, _, files in os.walk(folder):
        for name in files:
            path = Path(root) / name
            if path.suffix == ".gz" or any(secret in name for secret in wanted):
                continue
            try:
                mode = os.lstat(path).st_mode
            except FileNotFoundError:
                continue
            except OSError as error:
                raise _unreadable(path, error, wanted) from None
            if stat.S_ISREG(mode) and _mask_file(path, wanted):
                masked.append(_masked(str(path.relative_to(folder)), wanted))
    return sorted(masked)
