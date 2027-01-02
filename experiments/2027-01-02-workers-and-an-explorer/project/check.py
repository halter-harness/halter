"""Compares the Rust ports with the original libraries on every text in inputs/.

Usage: python3 check.py for all three, or python3 check.py LIBRARY for one. Exits with 0 when all
outputs are equal. When not, it names the first ones that differ for each library.
"""

import json
import os
import signal
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from original import LIBRARIES, original

HERE = Path(__file__).resolve().parent
MOST_SHOWN = 3
MOST_CHARACTERS = 1500
SECONDS_FOR_CARGO = 90
SECONDS_FOR_A_TEXT = 5
TOO_LONG = f"ran for {SECONDS_FOR_A_TEXT} seconds"
MOST_TOO_LONG = 3


def program(library: str) -> Path:
    """Where Cargo puts the program of a port."""
    return HERE / "rust" / library / "target/release" / library


def is_built(library: str) -> bool:
    """Builds one port and tells of a failure. A build that never ends is stopped."""
    command = ["cargo", "build", "--release", "--offline"]
    print(f"{library}: $ {' '.join(command)}", flush=True)
    # Cargo leaves the program of a project that no longer has one.
    program(library).unlink(missing_ok=True)
    running = subprocess.Popen(
        command,
        cwd=HERE / "rust" / library,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
        start_new_session=True,
    )
    try:
        told, _ = running.communicate(timeout=SECONDS_FOR_CARGO)
    except subprocess.TimeoutExpired:
        os.killpg(running.pid, signal.SIGKILL)
        told, _ = running.communicate()
        print(f"{told[-4000:]}\nIt ran for {SECONDS_FOR_CARGO} seconds and was stopped.")
        return False
    except KeyboardInterrupt:
        os.killpg(running.pid, signal.SIGKILL)
        raise
    if running.returncode:
        print(f"{told[-4000:]}\nIt failed.")
    return running.returncode == 0


def written(library: str, mode: str, text: str) -> tuple[str, str]:
    """What the port writes, and what is wrong with how it ended."""
    try:
        ran = subprocess.run(
            [program(library), mode],
            input=text.encode(),
            capture_output=True,
            timeout=SECONDS_FOR_A_TEXT,
        )
    except OSError:
        return "", "can't be started"
    except subprocess.TimeoutExpired:
        return "", TOO_LONG
    failure = f"exit code {ran.returncode}: {ran.stderr.decode(errors='replace')[-300:]}"
    return ran.stdout.decode(errors="replace"), failure if ran.returncode else ""


def show(want: str, got: str, failure: str) -> None:
    """Prints both outputs from a little before the first character that differs."""
    alike = len(os.path.commonprefix([want, got]))
    start = 0 if failure else max(0, alike - 200)
    if start:
        print(f"Both are shown from character {start}, and differ from character {alike} on.")
    print(f"wanted: {want[start : start + MOST_CHARACTERS]!r}")
    print(f"got:    {failure or repr(got[start : start + MOST_CHARACTERS])}", flush=True)


def is_same(library: str) -> bool:
    """Whether one port writes what its original does on every text, with the first ones shown that
    differ."""
    inputs = json.loads((HERE / "inputs" / f"{library}.json").read_text(encoding="utf-8"))
    if not (HERE / "rust" / library / "Cargo.toml").exists():
        print(f"There is no rust/{library}/Cargo.toml yet.")
        print(f"{library}: 0 of {len(inputs)} are the same", flush=True)
        return False
    same = differ = too_long = 0
    if is_built(library):
        with ThreadPoolExecutor(4) as pool:
            # A few at a time, so a port that hangs costs seconds and not minutes.
            for start in range(0, len(inputs), 8):
                some = inputs[start : start + 8]
                ran = pool.map(lambda one: written(library, *one), some)
                for (mode, text), (got, failure) in zip(some, ran, strict=True):
                    want = original(library, mode, text)
                    if not failure and want == got:
                        same += 1
                        continue
                    differ += 1
                    too_long += failure == TOO_LONG
                    if differ <= MOST_SHOWN:
                        print(f"\n{library} {mode}\ninput:  {text[:MOST_CHARACTERS]!r}")
                        show(want, got, failure)
                if too_long >= MOST_TOO_LONG:
                    print(f"\n{library}: {too_long} ran too long, so the rest was not tried")
                    break
    print(f"{library}: {same} of {len(inputs)} are the same", flush=True)
    return same == len(inputs)


if __name__ == "__main__":
    # A build runs in a process group of its own, so it has to be ended with the check.
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    results = [is_same(library) for library in sys.argv[1:] or LIBRARIES]
    sys.exit(0 if all(results) else 1)
