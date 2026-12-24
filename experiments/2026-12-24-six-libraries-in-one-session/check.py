"""Compares the Rust ports with the original libraries on every text in inputs/.

Usage: python3 check.py for all six, or python3 check.py LIBRARY for one. Exits with 0 when all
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
PROGRAMS = HERE / "rust/target/release"
MOST_SHOWN = 3
MOST_CHARACTERS = 1500
SECONDS_FOR_CARGO = 90
SECONDS_FOR_A_TEXT = 5
TOO_LONG = f"ran for {SECONDS_FOR_A_TEXT} seconds"
MOST_TOO_LONG = 3


def cargo_passes(*arguments: str) -> bool:
    """Runs cargo and tells of a failure. One that never ends is stopped with all it started."""
    command = ["cargo", *arguments, "--workspace", "--release", "--offline"]
    # Told before it runs, so a caller with less patience than this script knows where it was.
    print(f"$ {' '.join(command)}", flush=True)
    running = subprocess.Popen(
        command,
        cwd=HERE / "rust",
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
    if running.returncode:
        print(f"{told[-4000:]}\nIt failed.")
    return running.returncode == 0


def written(library: str, mode: str, text: str) -> tuple[str, str]:
    """What the port writes, and what is wrong with how it ended."""
    try:
        ran = subprocess.run(
            [PROGRAMS / library, mode],
            input=text.encode(),
            capture_output=True,
            timeout=SECONDS_FOR_A_TEXT,
        )
    except FileNotFoundError:
        return "", "is not there"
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


def differences(library: str) -> int:
    """How many outputs of one port differ, with the first ones shown."""
    if not (PROGRAMS / library).exists():
        print(f"{library}: there is no program yet", flush=True)
        return 1
    inputs = json.loads((HERE / "inputs" / f"{library}.json").read_text(encoding="utf-8"))
    differ = too_long = 0
    same = dict.fromkeys(LIBRARIES[library][1], 0)
    with ThreadPoolExecutor(4) as pool:
        # A few at a time, so a port that hangs costs seconds and not minutes.
        for start in range(0, len(inputs), 8):
            some = inputs[start : start + 8]
            ran = pool.map(lambda one: written(library, *one), some)
            for (mode, text), (got, failure) in zip(some, ran, strict=True):
                want = original(library, mode, text)
                if not failure and want == got:
                    same[mode] += 1
                    continue
                differ += 1
                too_long += failure == TOO_LONG
                if differ <= MOST_SHOWN:
                    print(f"\n{library} {mode}\ninput:  {text[:MOST_CHARACTERS]!r}")
                    show(want, got, failure)
            if too_long >= MOST_TOO_LONG:
                print(
                    f"\n{library}: {too_long} ran too long, so the rest was not tried", flush=True
                )
                break
    counts = ", ".join(f"{mode} {number}" for mode, number in same.items())
    tried = sum(same.values()) + differ
    print(f"{library}: {sum(same.values())} of {tried} are the same ({counts})", flush=True)
    return differ


def main(libraries: list[str]) -> int:
    """Builds and tests the ports, then compares them."""
    if not (HERE / "rust/Cargo.toml").exists():
        print("There is no rust/Cargo.toml yet.")
        return 1
    # Cargo leaves the program of a crate that is gone or has a new name.
    for library in LIBRARIES:
        (PROGRAMS / library).unlink(missing_ok=True)
    # A failed test is no reason to keep quiet about how far each port is.
    passed = cargo_passes("test")
    if not cargo_passes("build"):
        return 1
    differ = sum([differences(library) for library in libraries])
    if not passed:
        print("The tests of the port failed. See above.")
    return 0 if passed and not differ else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:] or list(LIBRARIES)))
