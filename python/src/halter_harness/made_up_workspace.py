"""Makes a workspace of a chosen size with made-up files, and looks at every path in one.

The workspace is a git repository with one commit. Besides plain source files it holds what makes
a rewind hard: ignored files, big files, a repository of its own inside, links and odd modes.
"""

import hashlib
import os
import random
import stat
import subprocess
from pathlib import Path
from typing import NamedTuple

MEBIBYTE = 1024 * 1024
# Plain text files at the root, each for one change of the session. Their names say which.
TEXT_FILES = (
    "edited.txt",
    "sed.txt",
    "deleted.txt",
    "old-name.txt",
    "swapped",
    "link-before.txt",
    "link-after.txt",
    "script.sh",
    "unreadable.txt",
    "user-only.txt",
    "halter-then-user.txt",
    "user-then-halter.txt",
    "during.txt",
    "other-session.txt",
    "cut-command.txt",
    "cut-user-1.txt",
    "cut-user-2.txt",
    "letter-case.txt",
)
TEXT = "first line\nsecond line\n"
WINDOWS_TEXT = TEXT.replace("\n", "\r\n")
NESTED_REPOSITORY = "vendor/library"
_FILES = {name: TEXT for name in TEXT_FILES} | {
    ".gitignore": "build/\ndist/\n.env\n",
    ".gitattributes": "windows.txt text eol=crlf\n",
    ".env": "MADE_UP_SETTING=1\n",
    "windows.txt": WINDOWS_TEXT,
    "folder/one.txt": TEXT,
    "folder/deep/two.txt": TEXT,
    "build/one.o": TEXT,
    "build/two.o": TEXT,
    "dist/package.txt": TEXT,
    f"{NESTED_REPOSITORY}/library.py": TEXT,
}
_KEY_FILES = ("keys/deleted.pem", "keys/opened.pem")
_BIG_FILES = ("data/first.bin", "data/second.bin")
_KIBIBYTES_IN_A_BIG_FILE = 12 * 1024
_FILES_IN_A_FOLDER = 100
# The fewest files a workspace can have.
FEWEST_FILES = len(_FILES) + len(_KEY_FILES) + len(_BIG_FILES)


class Look(NamedTuple):
    """What one path is: its kind, its permission bits, and a file's hash or a link's target. A
    file that can't be read has no hash."""

    kind: str
    mode: int
    holds: str


def make_workspace(root: Path, files: int) -> None:
    """Make a workspace of `files` files at `root`, the same one each time for the same number."""
    made_up = random.Random(files)
    for name, text in _FILES.items():
        _write(root / name, text.encode())
    for name in _KEY_FILES:
        _write(root / name, b"a made-up key, not a real one\n")
        (root / name).chmod(0o600)
    for name in _BIG_FILES:
        _write(root / name, made_up.randbytes(1024) * _KIBIBYTES_IN_A_BIG_FILE)
    for number in range(files - FEWEST_FILES):
        folder = root / "source" / f"part-{number // _FILES_IN_A_FOLDER:04}"
        text = made_up.randbytes(made_up.randrange(50, 2000)).hex()
        _write(folder / f"file-{number % _FILES_IN_A_FOLDER:02}.txt", f"{text}\n".encode())
    (root / "link").symlink_to("link-before.txt")
    (root / "empty").mkdir()
    for repository in (root / NESTED_REPOSITORY, root):
        _commit_all(repository)
    _git(root, "branch", "spare")


def _write(path: Path, contents: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(contents)


def _commit_all(repository: Path) -> None:
    _git(repository, "init", "--quiet", "--initial-branch=main")
    # Else git packs a large repository in the background while the table measures.
    _git(repository, "config", "gc.auto", "0")
    _git(repository, "config", "maintenance.auto", "false")
    # A nested repository would be added as a link to it, with advice about that.
    _git(repository, "add", "--all", ":!vendor")
    _git(repository, "commit", "--quiet", "--message", "Add the files")


def _git(repository: Path, *arguments: str) -> None:
    """Run git with none of the settings of the person who runs the table."""
    who = {"NAME": "Example Person", "EMAIL": "person@example.com"}
    environment = {
        "PATH": os.environ.get("PATH", os.defpath),
        "GIT_CONFIG_GLOBAL": os.devnull,
        "GIT_CONFIG_NOSYSTEM": "1",
        **{f"GIT_{role}_{key}": who[key] for role in ("AUTHOR", "COMMITTER") for key in who},
    }
    subprocess.run(["git", "-C", str(repository), *arguments], env=environment, check=True)


def look(root: Path) -> dict[str, Look]:
    """What every path below `root` is, the repository's own files and the folders too."""
    found: dict[str, Look] = {}
    for folder, folders, files in os.walk(root):
        for name in folders + files:
            path = os.path.join(folder, name)
            found[os.path.relpath(path, root)] = _look_at(path)
    return found


def _look_at(path: str) -> Look:
    status = os.lstat(path)
    mode = stat.S_IMODE(status.st_mode)
    if stat.S_ISLNK(status.st_mode):
        # The bits of a link mean nothing, and systems differ in what they say of them.
        return Look("link", 0, os.readlink(path))
    if stat.S_ISDIR(status.st_mode):
        return Look("folder", mode, "")
    if not stat.S_ISREG(status.st_mode):
        return Look("other", mode, "")
    try:
        with open(path, "rb") as file:
            return Look("file", mode, hashlib.file_digest(file, "sha256").hexdigest())
    except PermissionError:
        return Look("file", mode, "")
