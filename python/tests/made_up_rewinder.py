"""A small stand-in for the halter binary, for tests of the rewind table.

It runs the commands it is asked for with no sandbox, and a rewind puts back a fixed list of paths
from a copy of the workspace. `behaviour.json` beside it holds that list, the receipt each rewind
leaves, a file it `litters` the workspace with, how many calls it makes `before_the_copy` of the
workspace is whole, a call it `asks` about first, whether it `loses_track` of the workspace in each
call, and a `fault`: `never-dies` lives through a kill by not sending the request that brings it,
`second-fails` ends every session but the first at once, `call-fails` ends one command badly,
`many-files-fail` the one that writes many files,
`snapshot-fails` says that one could not be taken,
`undo-forgets` puts nothing back the second time and `then-forgets` nothing the third time.
"""

import json
import os
import shutil
import subprocess
import sys
import threading
import tomllib
from pathlib import Path
from typing import Any

from made_up_halter import UNKNOWN, Session, asked_next

BEHAVIOUR = json.loads(Path(__file__).with_name("behaviour.json").read_text())
FAULT = BEHAVIOUR["fault"]
WORKSPACE = Path()


def copy_of(session: Session, line: int) -> Path:
    """Where the workspace is kept as it was at this line of the record."""
    return session.path.parent / "copies" / str(line)


def keep_copy(session: Session, line: int) -> None:
    # Nobody may read the last one once the session has changed it, and no rewind puts it back.
    left_out = shutil.ignore_patterns(".git", "data", "unreadable.txt")
    shutil.copytree(WORKSPACE, copy_of(session, line), symlinks=True, ignore=left_out)


def git(*arguments: str, said: str = "") -> str:
    """What git answers to `said` about the only checkpoint store of the home folder."""
    who = ["-c", "user.name=example", "-c", "user.email=example"]
    store = Path.home() / ".halter" / "checkpoints" / "store"
    command = ["git", f"--git-dir={store}", *who, *arguments]
    ended = subprocess.run(command, input=said, check=True, capture_output=True, text=True)
    return ended.stdout.strip()


def snapshot(files: int, **note: Any) -> str:
    """A new snapshot of so many empty files, with `note`."""
    empty = git("hash-object", "-w", "/dev/null")
    names = "".join(f"100644 blob {empty}\t{number}\n" for number in range(files))
    tree = git("mktree", said=names)
    return git("commit-tree", tree, "-m", json.dumps(note))


def remove(path: Path) -> None:
    if path.is_dir() and not path.is_symlink():
        shutil.rmtree(path)
    else:
        path.unlink(missing_ok=True)


def put_back(kept: Path, name: str) -> None:
    remove(WORKSPACE / name)
    if (kept / name).is_dir():
        shutil.copytree(kept / name, WORKSPACE / name, symlinks=True)
    elif (kept / name).is_symlink() or (kept / name).exists():
        shutil.copy2(kept / name, WORKSPACE / name, follow_symlinks=False)


def do(session: Session, call: dict[str, Any]) -> int:
    """Do what a call asks and return its exit status."""
    asked = call["input"]
    if call["name"] == "edit":
        path = Path(asked["path"])
        text = path.read_text() if path.exists() else ""
        path.write_text(text.replace(asked["old_text"], asked["new_text"]))
        return 0
    if FAULT == "never-dies" and call["call_id"] == "killed_during":
        return 0
    if FAULT == "call-fails" and call["call_id"] == "rename":
        return 3
    if FAULT == "many-files-fail" and call["call_id"] == "many_files":
        return 3
    environment = {**os.environ, "TMPDIR": str(session.path.parent)}
    return subprocess.run(["sh", "-c", asked["command"]], env=environment).returncode


def play(session: Session, base_url: str, allowed: str | None = None) -> int:
    """Go on until the model asks for nothing more, or a call has to be allowed first. Returns the
    exit status."""
    # Each run of the session copies one file more.
    files = len(session.of_kind("session_resumed")) + 1
    partial, whole = snapshot(0, not_known=["src"]), snapshot(files)
    copy = f"refs/programs/{session.path.parent.name}"
    git("update-ref", copy, partial)
    # The model may wait for the whole copy, so that comes while the first request is on its way.
    copying = threading.Thread(target=git, args=("update-ref", copy, whole))
    copying.start()
    while call := asked_next(session, base_url):
        # The call may bring the kill, and the copy has to be there by then.
        copying.join()
        session.add("assistant_message")
        if call["call_id"] == BEHAVIOUR["asks"] != allowed:
            session.add("approval_requested", call_id=call["call_id"])
            return 5
        is_early = len(session.of_kind("tool_call_started")) < BEHAVIOUR["before_the_copy"]
        session.add("tool_call_started", **call, workspace_before=partial if is_early else whole)
        if FAULT == "snapshot-fails" and call["call_id"] == "rename":
            session.add("checkpoint_failed", reason="made up")
        status = do(session, call)
        session.add(
            "tool_call_finished",
            call_id=call["call_id"],
            status="completed",
            output=f"exit code {status}",
            exit_code=status,
            duration_ms=0,
            workspace_after=partial if BEHAVIOUR["loses_track"] else whole,
        )
    session.add("prompt_ended")
    return 0


def rewind(session: Session, target: int) -> None:
    left = len(session.lines) - 1
    keep_copy(session, left)
    session.add("rewind_started", target=target)
    earlier = len(session.of_kind("rewound"))
    if (FAULT, earlier) not in (("undo-forgets", 1), ("then-forgets", 2)):
        for name in BEHAVIOUR["restores"]:
            put_back(copy_of(session, target), name)
    session.add("rewound", receipt=BEHAVIOUR["receipt"])


def main() -> int:
    """Run, resume or rewind a session in the folder `--session-dir` names."""
    command, *arguments = sys.argv[1:]
    sessions = Path(arguments[arguments.index("--session-dir") + 1])
    allowed = None
    if command == "run":
        if FAULT == "second-fails" and sessions.exists():
            return 4
        folder = sessions / f"session-{len(list(sessions.glob('*')))}"
        folder.mkdir(parents=True)
        if folder.name == "session-0":
            (Path.home() / ".halter" / "checkpoints" / "store").mkdir(parents=True)
            git("init", "--quiet", "--bare")
        session = Session(folder)
        profile = tomllib.loads(Path(arguments[arguments.index("--profile") + 1]).read_text())
        session.add("session_started", schema_version=3, base_url=profile["model"]["base_url"])
        keep_copy(session, 0)
        session.add("prompt_started", text=arguments[0])
        if BEHAVIOUR["litters"]:
            Path(BEHAVIOUR["litters"]).write_text("litter")
    else:
        session = Session(sessions / arguments[0])
        if command == "rewind":
            rewind(session, int(arguments[arguments.index("--to") + 1]))
            return 0
        session.add("session_resumed")
        if arguments[1] == "--allow":
            allowed = arguments[2]
        elif arguments[1] != "--session-dir":
            session.add("prompt_started", text=arguments[1])
        elif session.lines[-2]["type"] == "tool_call_started":
            call = session.lines[-2]["call_id"]
            session.add("tool_call_finished", call_id=call, status="unknown", output=UNKNOWN)
    return play(session, session.lines[0]["base_url"], allowed)


if __name__ == "__main__":
    sys.exit(main())
