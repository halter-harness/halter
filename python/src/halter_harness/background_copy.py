"""Reads in Halter's checkpoint store how much of the workspace is copied, which each running Halter
does in the background.
"""

import json
import subprocess
from pathlib import Path

from halter_harness.halter_session import SessionFailed

# Each Halter keeps the newest state of its copy under a name of its own here.
_COPIES = "refs/programs"


class CheckpointStore:
    """The checkpoint store of the only workspace that a Halter with the home folder `home` ever
    worked in."""

    def __init__(self, home: Path) -> None:
        self._stores = home / ".halter" / "checkpoints"
        self._whole: dict[str, bool] = {}

    def copies(self) -> dict[str, str]:
        """The newest snapshot of each copy, by the copy's name. None before Halter has made the
        store."""
        listed = self._git("for-each-ref", "--format=%(refname) %(objectname)", _COPIES)
        if listed is None:
            return {}
        pairs = (line.split(" ") for line in listed.splitlines())
        return {name: snapshot for name, snapshot in pairs}

    def is_whole(self, snapshot: str) -> bool:
        """Whether Halter knew every folder of the workspace when it took `snapshot`."""
        if snapshot not in self._whole:
            commit = self._must_git("cat-file", "commit", snapshot)
            note = json.loads(commit.split("\n\n", 1)[1])
            self._whole[snapshot] = not note.get("not_known")
        return self._whole[snapshot]

    def files_in(self, snapshot: str) -> int:
        """How many files `snapshot` holds."""
        return self._must_git("ls-tree", "-r", "-z", "--name-only", snapshot).count("\0")

    def bytes_used(self) -> int:
        """How many bytes the store takes on disk."""
        files = self._stores.rglob("*")
        return sum(path.lstat().st_size for path in files if path.is_file())

    def _must_git(self, *arguments: str) -> str:
        said = self._git(*arguments)
        if said is None:
            raise SessionFailed(f"the checkpoint store can't be read: git {' '.join(arguments)}")
        return said

    def _git(self, *arguments: str) -> str | None:
        """What git prints, or None when there is no store or git fails."""
        stores = [head.parent for head in self._stores.glob("*/HEAD")]
        if not stores:
            return None
        command = ["git", f"--git-dir={stores[0]}", *arguments]
        ended = subprocess.run(command, capture_output=True, check=False)
        return ended.stdout.decode(errors="surrogateescape") if ended.returncode == 0 else None
