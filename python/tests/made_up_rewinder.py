"""A small stand-in for the halter binary, for tests of the rewind table.

It runs the commands it is asked for with no sandbox, and a rewind puts back a fixed list of paths
from a copy of the workspace. `behaviour.json` beside it holds that list, the receipt each rewind
leaves, a file it `litters` the workspace with, and a `fault`: `never-dies` lives through a kill by
not sending the request that brings it, `second-fails` ends every session but the first at once,
`call-fails` ends one command badly, `snapshot-fails` says that one could not be taken,
`undo-forgets` puts nothing back the second time and `then-forgets` nothing the third time.
"""

import json
import os
import shutil
import subprocess
import sys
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
    environment = {**os.environ, "TMPDIR": str(session.path.parent)}
    return subprocess.run(["sh", "-c", asked["command"]], env=environment).returncode


def play(session: Session, base_url: str) -> None:
    """Go on until the model asks for nothing more."""
    while call := asked_next(session, base_url):
        session.add("assistant_message")
        session.add("tool_call_started", **call)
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
        )
    session.add("prompt_ended")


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
    if command == "run":
        if FAULT == "second-fails" and sessions.exists():
            return 4
        folder = sessions / f"session-{len(list(sessions.glob('*')))}"
        folder.mkdir(parents=True)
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
        if arguments[1] != "--session-dir":
            session.add("prompt_started", text=arguments[1])
        elif session.lines[-2]["type"] == "tool_call_started":
            call = session.lines[-2]["call_id"]
            session.add("tool_call_finished", call_id=call, status="unknown", output=UNKNOWN)
    play(session, session.lines[0]["base_url"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
