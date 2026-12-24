"""Read the copy of a file that the repository's main branch holds, to prove a plan merged first."""

import hashlib
import json
import subprocess
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator

from halter_harness.check_experiments import schema_errors
from halter_harness.split_rules import split_file_problems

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


def merged_file(repo_root: Path, path_in_repo: str) -> bytes | str:
    """Return a file's bytes when the working copy is the main branch's, or why it is not."""
    try:
        working = (repo_root / path_in_repo).read_bytes()
    except OSError as error:
        return f"{path_in_repo} can't be read: {error}"
    merged = merged_copy(repo_root, path_in_repo)
    if isinstance(merged, str):
        return merged
    if merged != working:
        return f"{path_in_repo} differs from the copy on {MAIN_BRANCH}, so it is not the merged one"
    return working


def merged_split(
    repo_root: Path, path_in_repo: str, validator: Draft202012Validator
) -> tuple[dict[str, Any], str] | list[str]:
    """Read a merged split file that fits its schema and rules, with the hash of its bytes."""
    split_bytes = merged_file(repo_root, path_in_repo)
    if isinstance(split_bytes, str):
        return [split_bytes]
    try:
        split = json.loads(split_bytes)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        return [f"{path_in_repo} can't be read: {error}"]
    problems = schema_errors(validator, split, path_in_repo)
    problems = problems or split_file_problems(split, path_in_repo)
    return problems or (split, hashlib.sha256(split_bytes).hexdigest())
