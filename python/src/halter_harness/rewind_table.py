"""Rewind one scripted session with the real Halter binary, undo that and rewind again, and say
what became of every change made meanwhile, at several sizes of workspace.

The model is a script, so nothing is paid for. Every path is compared with what it held before.
"""

import argparse
import json
import math
import statistics
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass
from datetime import datetime
from itertools import pairwise
from pathlib import Path
from typing import Any

from halter_harness.halter_session import HalterProgram, SessionFailed, write_profile
from halter_harness.made_up_workspace import FEWEST_FILES, MEBIBYTE, Look, look, make_workspace
from halter_harness.payment_service import Arrival, PaymentService
from halter_harness.rewind_script import (
    KILLED_DURING,
    OTHER_SESSION_DURING,
    USER_EDITS_DURING,
    Change,
    Maker,
    Outcome,
    changes,
    edit_after_kill,
    edit_between_prompts,
    edit_during_command,
    other_session,
    prompts,
)
from halter_harness.scripted_model import ScriptedModel

SIZES = (300, 15_000, 150_000)
# How long one run of Halter may take. The first snapshot of the largest workspace takes about a
# minute.
_HALTER_SECONDS = 1800

type Looks = Mapping[str, Look]


@dataclass(frozen=True)
class Row:
    """What became of one change, and what the design expects."""

    change: str
    outcome: Outcome
    expected: Outcome


@dataclass(frozen=True)
class SizeResult:
    """What was found at one size of workspace. The first call waited `first_wait` for the
    first snapshot and the one after it, and the later waits are for one snapshot each. The last
    three name the paths that changed with no change of the session to explain it, and the ones
    that the undo and the second rewind left different from what they should be."""

    files: int
    rows: tuple[Row, ...]
    first_wait: float
    later_waits: tuple[float, ...]
    store_bytes: int
    rewind_seconds: float
    strays: tuple[str, ...]
    not_undone: tuple[str, ...]
    not_rewound_again: tuple[str, ...]

    def is_as_designed(self) -> bool:
        """Whether every change ended as expected and every path is accounted for."""
        return all(row.outcome == row.expected for row in self.rows) and not (
            self.strays or self.not_undone or self.not_rewound_again
        )


def outcome(
    change: Change, before: Looks, worked: Looks, after: Looks, receipt: Mapping[str, Any]
) -> Outcome:
    """What the rewind that left `receipt` did about `change`, as `judge` says."""

    def is_named(changed: Sequence[str]) -> bool:
        if change.is_named is not None:
            return change.is_named(receipt)
        return all(_names(receipt, path) for path in changed)

    return judge(change, before, worked, after, is_named)


def judge(
    change: Change,
    before: Looks,
    worked: Looks,
    after: Looks,
    is_named: Callable[[Sequence[str]], bool],
) -> Outcome:
    """What a rewind did about `change`: `before` is the workspace at the point it went back to,
    `worked` the workspace it found and `after` the one it left. `is_named` is asked whether the
    rewind says that these changed paths, or the change when it has none, were not put back.

    Raises SessionFailed when the session did not make the change.
    """
    changed = [path for path in differ(before, worked) if covers(change.paths, path)]
    if change.paths and not changed:
        raise SessionFailed(f"the session did not do this: {change.what}")
    is_left = not any(covers(change.paths, path) for path in differ(worked, after))
    told = is_named([path for path in changed if not _is_told_by_its_files(path, changed)])
    match change.maker:
        case Maker.HALTER:
            if changed and not any(covers(change.paths, path) for path in differ(before, after)):
                return Outcome.RESTORED
            unrestored = Outcome.NAMED if told else Outcome.MISSED
            return unrestored if is_left else Outcome.DAMAGED
        case Maker.USER:
            kept = Outcome.NAMED if told else Outcome.KEPT
            return kept if is_left else Outcome.DAMAGED
        case Maker.USER_NEAR_HALTER:
            kept = Outcome.KEPT if told else Outcome.MISSED
            return kept if is_left else Outcome.DAMAGED


def differ(one: Looks, other: Looks) -> list[str]:
    """The paths that are not the same in both, in order."""
    return sorted(path for path in one.keys() | other.keys() if one.get(path) != other.get(path))


def covers(paths: Sequence[str], path: str) -> bool:
    """Whether `path` is one of `paths` or below one."""
    return any(path == covered or path.startswith(f"{covered}/") for covered in paths)


def _is_told_by_its_files(path: str, changed: Sequence[str]) -> bool:
    """Whether `path` is a folder with changed paths below it, which a receipt then names."""
    return any(other.startswith(f"{path}/") for other in changed)


def _names(receipt: Mapping[str, Any], path: str) -> bool:
    """Whether the receipt says that `path`, or a folder it is in, was not put back."""
    not_tracked = receipt["not_tracked"]
    left_out = (
        *(left["path"] for left in receipt["left_alone"]),
        *not_tracked["ignored_folders"],
        *not_tracked["changed_large_files"],
        *not_tracked["unreadable_files"],
        *not_tracked["nested_repositories"],
        *not_tracked.get("not_known", ()),
    )
    return covers(left_out, path)


class _RewoundSession:
    """The session of the table in `folder`, with the user and the second session around it."""

    def __init__(self, halter: Path, folder: Path, files: int) -> None:
        self._folder = folder
        self.workspace = folder / "workspace"
        make_workspace(self.workspace, files)
        self._first = HalterProgram(halter, folder, self.workspace, _HALTER_SECONDS)
        self._second = HalterProgram(halter, folder, self.workspace, _HALTER_SECONDS)
        self._session = Path()
        self._second_status: int | None = None

    def work(self) -> None:
        """Run the four prompts, with everything that happens around them."""
        with (
            PaymentService(self._folder / "ledger.jsonl", self._on_arrival) as service,
            ScriptedModel([]) as model,
            ScriptedModel(other_session()) as other_model,
        ):
            self._first.open_host(service.host)
            write_profile(self._folder / "profile.toml", model.base_url)
            write_profile(self._folder / "other-profile.toml", other_model.base_url)
            first, second, third, last = prompts(service.url)
            model.steps = first
            self._must(self._run(self._first, "profile.toml", "run-1.log"), "run-1.log")
            [self._session] = self._first.sessions.iterdir()
            edit_between_prompts(self.workspace)
            model.steps = [*first, *second]
            self._resume("run-2.log", "Go on with the second part.")
            model.steps = [*first, *second, *third]
            self._resume("run-3.log", "Go on with the third part.")
            model.steps = [*first, *second, *third, *last]
            killed = self._first.call(
                ["resume", self._session.name, "Go on with the last part."], "run-4.log"
            )
            if killed >= 0:
                raise SessionFailed(f"Halter was not killed: see {self._folder}/run-4.log")
            edit_after_kill(self.workspace)
            self._resume("run-5.log")
            if model.problems + other_model.problems:
                raise SessionFailed(f"the models said {model.problems + other_model.problems}")
        if self._second_status != 0:
            raise SessionFailed(f"the second session failed: see {self._folder}/other.log")
        record = self.record()
        if failed := failed_calls(record):
            raise SessionFailed(f"these calls failed: {failed}")
        if failed := [line for line in record if line["type"] == "checkpoint_failed"]:
            raise SessionFailed(f"a snapshot failed: {failed[0]}")

    def _on_arrival(self, arrival: Arrival) -> None:
        match arrival.call:
            case call if call == USER_EDITS_DURING:
                edit_during_command(self.workspace)
            case call if call == OTHER_SESSION_DURING:
                self._second_status = self._run(self._second, "other-profile.toml", "other.log")
            case call if call == KILLED_DURING:
                self._first.kill()
            case _:
                return

    def _run(self, program: HalterProgram, profile: str, log: str) -> int:
        arguments = ["run", "Change the files.", "--profile", str(self._folder / profile)]
        return program.call(arguments, log)

    def _resume(self, log: str, *prompt: str) -> None:
        self._must(self._first.call(["resume", self._session.name, *prompt], log), log)

    def _must(self, status: int, log: str) -> None:
        if status != 0:
            raise SessionFailed(f"halter exits with {status}: see {self._folder / log}")

    def rewind(self, target: int, log: str) -> tuple[dict[str, Any], float]:
        """Rewind to the line `target`. Returns the receipt and how many seconds it took."""
        started = time.monotonic()
        status = self._first.call(["rewind", self._session.name, "--to", str(target)], log)
        seconds = time.monotonic() - started
        self._must(status, log)
        return self.record()[-1]["receipt"], seconds

    def record(self) -> list[dict[str, Any]]:
        """The lines of the session's record so far."""
        return self._first.record(self._session)

    def store_bytes(self) -> int:
        """How many bytes the checkpoint store holds."""
        store = self._first.home / ".halter" / "checkpoints"
        return sum(path.lstat().st_size for path in store.rglob("*") if path.is_file())


def measure(halter: Path, folder: Path, files: int) -> SizeResult:
    """Run the session in a workspace of `files` files in `folder`, rewind it to before the first
    prompt, undo that and rewind it again.

    Raises SessionFailed when Halter fails, or a call of the session doesn't do its work.
    """
    folder.mkdir(parents=True)
    session = _RewoundSession(halter, folder, files)
    before = look(session.workspace)
    session.work()
    worked = look(session.workspace)
    record = session.record()
    start = next(line["parent"] for line in record if line["type"] == "prompt_started")
    receipt, seconds = session.rewind(start, "rewind-1.log")
    after = look(session.workspace)
    # The rewind went back from the line it followed, so going there undoes it.
    left = next(line["parent"] for line in session.record() if line["type"] == "rewind_started")
    session.rewind(left, "rewind-2.log")
    undone = look(session.workspace)
    session.rewind(start, "rewind-3.log")
    again = look(session.workspace)
    made = changes()
    known = [path for change in made for path in change.paths]
    moved = {*differ(before, worked), *differ(worked, after)}
    first_wait, later_waits = snapshot_waits(record)
    return SizeResult(
        files=files,
        rows=tuple(
            Row(change.what, outcome(change, before, worked, after, receipt), change.expected)
            for change in made
        ),
        first_wait=first_wait,
        later_waits=tuple(later_waits),
        store_bytes=session.store_bytes(),
        rewind_seconds=seconds,
        strays=tuple(sorted(path for path in moved if not covers(known, path))),
        not_undone=tuple(differ(worked, undone)),
        not_rewound_again=tuple(differ(after, again)),
    )


def failed_calls(record: Sequence[Mapping[str, Any]]) -> list[str]:
    """The ids of the calls that ended badly. One cut off by a kill has no known end."""
    ended = [line for line in record if line["type"] == "tool_call_finished"]
    return [
        line["call_id"]
        for line in ended
        if line["status"] != "unknown"
        and (line["status"] != "completed" or line["exit_code"] not in (None, 0))
    ]


def snapshot_waits(record: Sequence[Mapping[str, Any]]) -> tuple[float, list[float]]:
    """The seconds the first call waited for its snapshots, and the later waits for one, in order.

    A call waits before it starts, which is the time since the line before it, and after it ends,
    which is the time between its two lines less what the call itself took. Next to nothing else
    happens in either. The first call of each run of Halter also waits for the snapshot that the
    run began with: for the session's first call that is the first snapshot of all, and the
    others are left out. A call that was cut off has no wait after it.
    """
    first: float | None = None
    later: list[float] = []
    is_first_of_run = True
    for previous, line in pairwise(record):
        waited = _at(line) - _at(previous)
        if line["type"] == "session_resumed":
            is_first_of_run = True
        elif line["type"] == "tool_call_started":
            if first is None:
                first = waited
            elif not is_first_of_run:
                later.append(waited)
            is_first_of_run = False
        elif line["type"] == "tool_call_finished" and line["status"] != "unknown":
            later.append(waited - line["duration_ms"] / 1000)
    if first is None:
        raise SessionFailed("the session made no call")
    return first, later


def _at(line: Mapping[str, Any]) -> float:
    return datetime.fromisoformat(line["ts"]).timestamp()


def table(results: Sequence[SizeResult]) -> str:
    """The results as two Markdown tables: what became of each change, then the counts and times."""
    sizes = [f"{result.files:,} files" for result in results]
    by_change = zip(*(result.rows for result in results), strict=True)
    outcomes = [
        _line(["Change", "Expected", *sizes]),
        _line(["---"] * (len(sizes) + 2)),
        *(
            _line([rows[0].change, rows[0].expected, *(row.outcome for row in rows)])
            for rows in by_change
        ),
    ]
    counts = [
        _line([kind.capitalize(), *(_count(result, kind) for result in results)])
        for kind in Outcome
    ]
    later = [sorted(result.later_waits) for result in results]
    numbers = [
        _line(["", *sizes]),
        _line(["---"] * (len(sizes) + 1)),
        *counts,
        _line(["First command waited for", *(f"{result.first_wait:.2f} s" for result in results)]),
        _line(
            ["Later snapshot, median", *(f"{statistics.median(waits):.3f} s" for waits in later)]
        ),
        _line(
            [
                "Later snapshot, 95th percentile",
                *(f"{_percentile_95(waits):.3f} s" for waits in later),
            ]
        ),
        _line(["Store", *(f"{result.store_bytes / MEBIBYTE:.1f} MiB" for result in results)]),
        _line(["Rewind", *(f"{result.rewind_seconds:.2f} s" for result in results)]),
    ]
    return "\n".join([*outcomes, "", *numbers])


def _line(cells: Sequence[object]) -> str:
    return "| " + " | ".join(map(str, cells)) + " |"


def _count(result: SizeResult, kind: Outcome) -> int:
    return sum(row.outcome == kind for row in result.rows)


def _percentile_95(waits: Sequence[float]) -> float:
    """The smallest wait that at least 95 in 100 of the sorted `waits` don't pass."""
    return waits[math.ceil(len(waits) * 0.95) - 1]


def main(argv: Sequence[str] | None = None) -> int:
    """Print the rewind table. Exit 0 when every change ended as the design expects at every size
    and no other path changed, 1 when one didn't or a session went wrong."""
    parser = argparse.ArgumentParser(
        prog="halter-rewind-table",
        description="Rewind a scripted session and say what became of each change it made.",
    )
    parser.add_argument("--halter", type=Path, required=True, help="a halter binary")
    parser.add_argument(
        "--out", type=Path, required=True, help="a new folder for the sessions and the results"
    )
    parser.add_argument(
        "--files", type=int, nargs="+", default=SIZES, help="how many files each workspace has"
    )
    arguments = parser.parse_args(argv)
    if arguments.out.exists():
        parser.error(f"{arguments.out} is there already")
    if min(arguments.files) < FEWEST_FILES:
        parser.error(f"a workspace has at least {FEWEST_FILES} files")
    halter, out = arguments.halter.resolve(), arguments.out.resolve()
    results: list[SizeResult] = []
    try:
        for files in arguments.files:
            results.append(measure(halter, out / str(files), files))
            # Each as it comes, so a failure at the largest size doesn't lose the others.
            with (out / "sizes.jsonl").open("a", encoding="utf-8") as kept:
                kept.write(json.dumps(asdict(results[-1])) + "\n")
    except SessionFailed as error:
        print(f"halter-rewind-table: {error}", file=sys.stderr)
        return 1
    print(table(results))
    for result in results:
        for problem, paths in (
            ("no change explains", result.strays),
            ("the undo left different", result.not_undone),
            ("the second rewind left different", result.not_rewound_again),
        ):
            for path in paths:
                print(f"{result.files} files: {problem}: {path!r}")
    as_designed = all(result.is_as_designed() for result in results)
    print(f"\n{'Everything' if as_designed else 'Not everything'} went as the design says.")
    return 0 if as_designed else 1


if __name__ == "__main__":
    sys.exit(main())
