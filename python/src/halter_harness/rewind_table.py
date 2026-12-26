"""Rewind one scripted session with the real Halter binary, undo that and rewind again, and say
what became of every change made meanwhile, at several sizes of workspace.

The session runs twice at each size: once with every command after Halter's first copy of the
workspace, and once with the first ones while the copy is made. After each resume Halter goes over
its copy again, and neither session waits for that. The model is a script, so nothing is
paid for. Every path is compared with what it held before.
"""

import argparse
import itertools
import json
import math
import statistics
import sys
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from halter_harness.halter_session import SessionFailed
from halter_harness.made_up_workspace import FEWEST_FILES, MEBIBYTE, Look, look
from halter_harness.rewind_script import (
    MANY_FILES,
    MANY_FILES_FOLDER,
    Change,
    Maker,
    Outcome,
    changes,
)
from halter_harness.rewound_session import RewoundSession, Session, Waits, snapshot_waits

SIZES = (300, 15_000, 150_000)
# The size at which one command more writes many files at once.
MANY_FILES_AT = 100_000

type Looks = Mapping[str, Look]


@dataclass(frozen=True)
class Row:
    """What became of one change, and what the design expects. A change made before the workspace
    was copied may also be named as not restored."""

    change: str
    outcome: Outcome
    expected: Outcome
    before_the_copy: bool = False

    def is_as_designed(self) -> bool:
        """Whether the design allows the outcome."""
        may_be_named = self.before_the_copy and self.outcome is Outcome.NAMED
        return self.outcome is self.expected or may_be_named


@dataclass(frozen=True)
class ManyFiles:
    """What a rewind did about the files that one command wrote at once: how many it removed,
    named as not removed and missed. One that the receipt only counts is missed. `lost_track` says
    whether the snapshot after the command holds only a part of the workspace, since the system
    dropped reports of them. Where it is false, reports can have been dropped too: a snapshot waits
    a while until Halter knows the whole workspace again."""

    removed: int
    named: int
    missed: int
    lost_track: bool


@dataclass(frozen=True)
class SizeResult:
    """What was found at one size of workspace in one of the two sessions. `copy_seconds` is the
    time from Halter's start until the workspace was copied, in the whole session, and
    `files_copied` how many files the copy held as each run of Halter ended, in the early one. The
    three before `many_files` name the paths that changed with no change of the session to explain
    it, and the ones that the undo and the second rewind left different from what they should be.
    `many_files_failure` says why there is nothing in `many_files` when that step went wrong."""

    files: int
    session: Session
    rows: tuple[Row, ...]
    waits: Waits
    copy_seconds: float | None
    files_copied: tuple[int, ...]
    store_bytes: int
    rewind_seconds: float
    strays: tuple[str, ...]
    not_undone: tuple[str, ...]
    not_rewound_again: tuple[str, ...]
    many_files: ManyFiles | None = None
    many_files_failure: str | None = None

    def is_as_designed(self) -> bool:
        """Whether every change ended as the design allows and every path is accounted for."""
        missed = self.many_files is not None and self.many_files.missed > 0
        return all(row.is_as_designed() for row in self.rows) and not (
            missed
            or self.many_files_failure
            or self.strays
            or self.not_undone
            or self.not_rewound_again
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
    told = is_named(_without_their_folders(changed))
    match change.maker:
        case Maker.HALTER:
            rest = [path for path in differ(before, after) if covers(change.paths, path)]
            if changed and not rest:
                return Outcome.RESTORED
            # A folder that was only partly saved comes back in part, with the rest named.
            is_rest_left = all(worked.get(path) == after.get(path) for path in rest)
            is_kept = not _lost(change, before, worked, after)
            if is_rest_left and is_kept and is_named(_without_their_folders(rest)):
                return Outcome.NAMED
            return Outcome.MISSED if is_left else Outcome.DAMAGED
        case Maker.USER:
            kept = Outcome.NAMED if told else Outcome.KEPT
            return kept if is_left else Outcome.DAMAGED
        case Maker.USER_NEAR_HALTER:
            kept = Outcome.KEPT if told else Outcome.MISSED
            return kept if is_left else Outcome.DAMAGED


def _lost(change: Change, before: Looks, worked: Looks, after: Looks) -> set[Look]:
    """The files that were in the paths of `change` before it and after it, under any name, and are
    in none of them now."""

    def files(looks: Looks) -> set[Look]:
        found = (looks[path] for path in looks if covers(change.paths, path))
        return {look for look in found if look.kind == "file"}

    return (files(before) & files(worked)) - files(after)


def differ(one: Looks, other: Looks) -> list[str]:
    """The paths that are not the same in both, in order."""
    return sorted(path for path in one.keys() | other.keys() if one.get(path) != other.get(path))


def covers(paths: Sequence[str], path: str) -> bool:
    """Whether `path` is one of `paths` or below one."""
    return any(path == covered or path.startswith(f"{covered}/") for covered in paths)


def _without_their_folders(changed: Sequence[str]) -> list[str]:
    """The `changed` paths without the folders that hold others of them, which a receipt names."""
    return [path for path in changed if not any(it.startswith(f"{path}/") for it in changed)]


def _names(receipt: Mapping[str, Any], path: str) -> bool:
    """Whether the receipt says that `path`, or a folder it is in, was not put back."""
    # A receipt writes a newline in a name in this way.
    return covers(_left_out(receipt), path.replace("\n", "\\x0a"))


def _left_out(receipt: Mapping[str, Any]) -> tuple[str, ...]:
    """The files and folders that the receipt says were not put back."""
    not_tracked = receipt["not_tracked"]
    return (
        *(left["path"] for left in receipt["left_alone"]),
        *not_tracked["ignored_folders"],
        *not_tracked["changed_large_files"],
        *not_tracked["unreadable_files"],
        *not_tracked["nested_repositories"],
        *not_tracked.get("not_known", ()),
    )


def measure(halter: Path, folder: Path, files: int, kind: Session) -> SizeResult:
    """Run the session in a workspace of `files` files in `folder`, rewind it to before the first
    prompt, undo that and rewind it again. At one size, a command that writes many files at once
    then follows the session that waits for the copy, and is rewound too.

    Raises SessionFailed when Halter fails, or a call of the session doesn't do its work.
    """
    folder.mkdir(parents=True)
    session = RewoundSession(halter, folder, files, kind)
    before = look(session.workspace)
    session.work()
    worked = look(session.workspace)
    record = session.record()
    early_calls = _calls_before_the_copy(session, record) if kind is Session.EARLY else frozenset()
    start = _before_first_prompt(record)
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
    many, failure = None, None
    if files == MANY_FILES_AT and kind is Session.WHOLE:
        # What was found so far is worth keeping when this step goes wrong.
        try:
            many = _rewind_many_files(session)
        except SessionFailed as error:
            failure = str(error)
    return SizeResult(
        files=files,
        session=kind,
        rows=tuple(
            Row(
                change.what,
                outcome(change, before, worked, after, receipt),
                change.expected,
                change.call in early_calls,
            )
            for change in made
        ),
        waits=snapshot_waits(record),
        copy_seconds=session.copy_seconds,
        files_copied=tuple(session.files_copied),
        store_bytes=session.store.bytes_used(),
        rewind_seconds=seconds,
        strays=tuple(sorted(path for path in moved if not covers(known, path))),
        not_undone=tuple(differ(worked, undone)),
        not_rewound_again=tuple(differ(after, again)),
        many_files=many,
        many_files_failure=failure,
    )


def _before_first_prompt(record: Sequence[Mapping[str, Any]]) -> int:
    return next(line["parent"] for line in record if line["type"] == "prompt_started")


def _calls_before_the_copy(
    session: RewoundSession, record: Sequence[Mapping[str, Any]]
) -> frozenset[str]:
    """The ids of the calls that started before Halter knew the whole workspace."""
    return frozenset(
        line["call_id"]
        for line in record
        if line["type"] == "tool_call_started"
        and "workspace_before" in line
        and not session.store.is_whole(line["workspace_before"])
    )


def _rewind_many_files(session: RewoundSession) -> ManyFiles:
    session.write_many_files()
    record = session.record()
    [ended] = [line for line in record if line["type"] == "tool_call_finished"]
    lost_track = not session.store.is_whole(ended["workspace_after"])
    receipt, _seconds = session.rewind(_before_first_prompt(record), "rewind-many-files.log")
    return count_many_files(session.workspace / MANY_FILES_FOLDER, receipt, lost_track)


def count_many_files(folder: Path, receipt: Mapping[str, Any], lost_track: bool) -> ManyFiles:
    """What the rewind that left `receipt` did about the files that a command wrote in `folder`."""
    left = [f"{folder.name}/{path.name}" for path in folder.glob("*")]
    left_out = set(_left_out(receipt))
    named = len(left) if folder.name in left_out else sum(path in left_out for path in left)
    return ManyFiles(MANY_FILES - len(left), named, len(left) - named, lost_track)


def table(results: Sequence[SizeResult]) -> str:
    """The results as two Markdown tables: what became of each change, then the counts and times."""
    columns = [f"{result.files:,} files, {result.session}" for result in results]
    by_change = zip(*(result.rows for result in results), strict=True)
    outcomes = [
        _line(["Change", "Expected", *columns]),
        _line(["---"] * (len(columns) + 2)),
        *(
            _line([rows[0].change, rows[0].expected, *map(_outcome_cell, rows)])
            for rows in by_change
        ),
    ]
    numbers = [
        _line(["", *columns]),
        _line(["---"] * (len(columns) + 1)),
        *(
            _line([kind.capitalize(), *(_count(result, kind) for result in results)])
            for kind in Outcome
        ),
        *(_line([name, *map(cell, results)]) for name, cell in _MEASURED.items()),
    ]
    return "\n".join([*outcomes, "", *numbers])


def _outcome_cell(row: Row) -> str:
    return f"{row.outcome}, before the copy" if row.before_the_copy else row.outcome


def _copied_after(result: SizeResult) -> str:
    return "" if result.copy_seconds is None else f"{result.copy_seconds:.1f} s"


def _many_files_cell(result: SizeResult) -> str:
    many = result.many_files
    if many is None:
        return result.many_files_failure or ""
    held = "a part of the" if many.lost_track else "the whole"
    return (
        f"{many.removed:,} removed, {many.named:,} named, {many.missed:,} missed, "
        f"snapshot of {held} workspace"
    )


# The table's rows of what was measured, each with what it says about one session.
_MEASURED: Mapping[str, Callable[[SizeResult], str]] = {
    "First command waited for": lambda result: f"{result.waits.first:.2f} s",
    "First command after a resume, longest": lambda result: (
        f"{max(result.waits.after_resume):.2f} s"
    ),
    "Later wait before a call, median": lambda result: (
        f"{statistics.median(result.waits.before):.3f} s"
    ),
    "Later wait before a call, 95th percentile": lambda result: (
        f"{_percentile_95(result.waits.before):.3f} s"
    ),
    "Wait after a call, median": lambda result: f"{statistics.median(result.waits.after):.3f} s",
    "Wait after a call, 95th percentile": lambda result: (
        f"{_percentile_95(result.waits.after):.3f} s"
    ),
    "Workspace copied after": _copied_after,
    "Files copied at the end of each run": lambda result: ", ".join(
        f"{files:,}" for files in result.files_copied
    ),
    "Store": lambda result: f"{result.store_bytes / MEBIBYTE:.1f} MiB",
    "Rewind": lambda result: f"{result.rewind_seconds:.2f} s",
    f"{MANY_FILES:,} files written at once": _many_files_cell,
}


def _line(cells: Sequence[object]) -> str:
    return "| " + " | ".join(map(str, cells)) + " |"


def _count(result: SizeResult, kind: Outcome) -> int:
    return sum(row.outcome == kind for row in result.rows)


def _percentile_95(waits: Sequence[float]) -> float:
    """The smallest wait that at least 95 in 100 of `waits` don't pass."""
    return sorted(waits)[math.ceil(len(waits) * 0.95) - 1]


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
    parser.add_argument(
        "--sessions",
        type=Session,
        nargs="+",
        choices=list(Session),
        default=list(Session),
        help="whether commands wait for Halter's first copy of the workspace, or start at once",
    )
    arguments = parser.parse_args(argv)
    if arguments.out.exists():
        parser.error(f"{arguments.out} is there already")
    if min(arguments.files) < FEWEST_FILES:
        parser.error(f"a workspace has at least {FEWEST_FILES} files")
    halter, out = arguments.halter.resolve(), arguments.out.resolve()
    results: list[SizeResult] = []
    try:
        for files, kind in itertools.product(arguments.files, arguments.sessions):
            results.append(measure(halter, out / f"{files}-{kind}", files, kind))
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
                print(f"{result.files} files, {result.session}: {problem}: {path!r}")
    as_designed = all(result.is_as_designed() for result in results)
    print(f"\n{'Everything' if as_designed else 'Not everything'} went as the design says.")
    return 0 if as_designed else 1


if __name__ == "__main__":
    sys.exit(main())
