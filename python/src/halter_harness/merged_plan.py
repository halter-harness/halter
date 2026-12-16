"""Read the copy of a file that the repository's main branch holds, to prove a plan merged first."""

import subprocess
from pathlib import Path

# The main branch as the last fetch saw it. The tool never fetches, since it stays off the network.
MAIN_BRANCH = "origin/main"


def merged_copy(repo_root: Path, path_in_repo: str) -> bytes | str:
    """Return the bytes of a file on the main branch, or why they can't be read.

    The file is named by its path from the repository's root, with forward slashes.
    """
    try:
        shown = subprocess.run(
            ["git", "-C", str(repo_root), "show", f"{MAIN_BRANCH}:{path_in_repo}"],
            capture_output=True,
            check=False,
            timeout=60,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        return f"git could not be run: {error}"
    if shown.returncode != 0:
        reason = shown.stderr.decode(errors="replace").strip()
        return f"{path_in_repo} can't be read from {MAIN_BRANCH} (fetch first?): {reason}"
    return shown.stdout
