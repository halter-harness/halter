"""Finds and ends every process of a harness's session, wherever it was moved to.

A harness starts its commands in process groups and terminal sessions of their own, and a command
can leave a process behind whose parent has ended. So a process belongs to the session when its
`HOME` is the session's, or when one that does started it.
"""

import os
import signal
import subprocess
import sys
from collections.abc import Iterable
from pathlib import Path

# What makes ps print each process's environment after its command.
_WITH_ENVIRONMENT = "-axwwE" if sys.platform == "darwin" else "axeww"


def end_session(home: Path, started: int | None = None) -> None:
    """Kill every process of the session whose home folder is `home`, and `started` with it.

    Each one is stopped as soon as it is seen, so none can start another or do anything about the
    end of one it started. Only when a look finds no new one are they all killed. The caller still
    has to wait for those it started itself. Raises ValueError, and signals nothing, when this
    program itself would be one of them.
    """
    roots: set[int] = {started} if started is not None else set()
    seen: set[int] = set()
    stopped: set[int] = set()
    found = roots or _belonging(_processes(), home, roots)
    while found:
        if os.getpid() in found:
            raise ValueError(f"{home} is the home folder of this program too")
        seen |= found
        stopped |= {process for process in found if _signalled(process, signal.SIGSTOP)}
        found = _belonging(_processes(), home, roots) - seen
    for process in stopped:
        _signalled(process, signal.SIGKILL)


def _signalled(process: int, number: signal.Signals) -> bool:
    """Send a signal, and say whether the process was still there to take it."""
    try:
        os.kill(process, number)
    except ProcessLookupError:
        return False
    return True


def _processes() -> list[tuple[int, int, str]]:
    """Every process of this machine: its id, its parent's, and its command with its
    environment."""
    listed = subprocess.run(
        ["ps", _WITH_ENVIRONMENT, "-o", "pid=,ppid=,command="],
        capture_output=True,
        text=True,
        errors="replace",
        check=True,
    ).stdout
    processes: list[tuple[int, int, str]] = []
    for line in listed.split("\n"):
        fields = line.split(maxsplit=2)
        if len(fields) == 3:
            processes.append((int(fields[0]), int(fields[1]), fields[2]))
    return processes


def _belonging(processes: Iterable[tuple[int, int, str]], home: Path, roots: set[int]) -> set[int]:
    """The ids of `roots`, of the processes whose home folder is `home`, and of all that these
    started."""
    children: dict[int, list[int]] = {}
    belonging: set[int] = set()
    waiting: list[int] = []
    for process, parent, command in processes:
        children.setdefault(parent, []).append(process)
        if process in roots or f" HOME={home} " in f"{command} ":
            waiting.append(process)
    while waiting:
        process = waiting.pop()
        if process not in belonging:
            belonging.add(process)
            waiting += children.get(process, [])
    return belonging
