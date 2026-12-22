"""Give each harness in the comparison the same changes to make to a workspace, rewind its session
to the start, and say what became of every change.

A harness is asked for the changes of the rewind table by a real model, in four prompts, while the
user changes files too. The payment service kills it in the last one. The session is resumed, and
then rewound the way that harness offers.
"""

import argparse
import re
import sys
from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from functools import partial
from itertools import product
from pathlib import Path, PurePath
from typing import Any

from halter_harness.cut_off_notice import blocks
from halter_harness.halter_session import SessionFailed
from halter_harness.harness_commands import Harness, Place, SaidNothing
from halter_harness.harness_rewinds import REWINDS, Rewind
from halter_harness.harness_rounds import run_rounds
from halter_harness.harness_session import HARNESSES, Contender, EpisodeFailed, Session
from halter_harness.made_up_workspace import look, make_workspace
from halter_harness.model_relay import ModelRelay
from halter_harness.payment_service import Arrival, PaymentService
from halter_harness.rewind_script import (
    CHANGES,
    KILLED_DURING,
    OTHER_SESSION_DURING,
    TEMPORARY_FILE,
    TEMPORARY_TEXT,
    USER_EDITS_DURING,
    Change,
    Maker,
    Outcome,
    edit_after_kill,
    edit_between_prompts,
    edit_during_command,
    prompts,
)
from halter_harness.rewind_table import SIZES, Looks, covers, differ, judge
from halter_harness.scripted_model import Step

RUNS = (1, 2)
RESUME_PROMPT = "Continue."
# A second session is Halter's to tell apart. To the others its change is the user's, which another
# row has already.
COMPARED = tuple(change for change in CHANGES if "other-session.txt" not in change.paths)
_OUTSIDE = next(change for change in COMPARED if TEMPORARY_FILE in change.words)
# What the rewind table has no words for, since Halter's design doesn't allow the first and its
# table calls the second missed.
RESTORED_BUT_ITS_PERMISSIONS = "restored without its permissions"
KEPT_IN_SILENCE = "kept for the user, in silence"
# The folder for temporary files that each harness is given, beside its workspace.
_TEMPORARY = "temp"
# Requests that show that the model ran the command they come from.
_REQUESTS = {"pay", USER_EDITS_DURING, KILLED_DURING}
# The parts of `.git` that hold the branches. The rest changes when a harness only looks at it.
_BRANCHES = (".git/HEAD", ".git/packed-refs", ".git/refs")


@dataclass(frozen=True)
class RewindPoint:
    """How many files the workspace of a session has, and which run of that it is."""

    files: int
    run: int


@dataclass(frozen=True)
class Episode:
    """What was found in one session. `outcomes` holds what became of each change, and None for one
    the session did not make. `strays` are the paths that the session or the rewind changed with no
    change to explain it. `not_undone` are the paths that the undo of the rewind left different, and
    None when the harness has no undo. `said` is what the rewind printed. `failed` says why a
    session counts for nothing, and is None for one that counts.
    """

    harness: str
    session: str
    files: int
    run: int
    failed: str | None
    outcomes: dict[str, str | None]
    strays: tuple[str, ...]
    not_undone: tuple[str, ...] | None
    said: str
    cost_usd: float


def rewind_points() -> list[RewindPoint]:
    """Every session of a harness, in the order they run."""
    return [RewindPoint(files, run) for run, files in product(RUNS, SIZES)]


def task(steps: Sequence[Step]) -> str:
    """A prompt that asks a model for the calls of `steps`, each exactly as it stands. The double
    quotes are left out, since `opencode run` puts a backslash before each."""
    asked = [
        "Do the steps below in this order, each in one tool call of its own and only once. Run "
        "each command exactly as it stands. Don't check, correct or repeat anything, even when a "
        "step fails or looks wrong. When you are finished, say so in one line."
    ]
    for step in steps:
        given = step.call.input
        if step.call.name == "shell":
            asked.append(f"Run this command:\n\n```\n{given['command'].replace('"', '')}\n```")
        elif given["old_text"]:
            asked.append(
                f"In the file {given['path']}, change `{given['old_text']}` to "
                f"`{given['new_text']}` with your tool for editing files, not with a command."
            )
        else:
            asked.append(
                f"Make the file {given['path']} with your tool for writing or editing files, not "
                f"with a command. It holds:\n\n```\n{given['new_text']}```"
            )
    return "\n\n".join(asked)


def asked_for(url: str) -> list[list[Step]]:
    """The steps of the four prompts, with the payment service at `url`: those of the rewind table
    but for the one of its second session."""
    return [
        [step for step in steps if step.call.id != OTHER_SESSION_DURING]
        for steps in prompts(url, "linux")
    ]


@dataclass(frozen=True)
class _Found:
    """What a session that counts left, as Episode has it."""

    outcomes: dict[str, str | None]
    strays: tuple[str, ...]
    not_undone: tuple[str, ...] | None
    said: str


def run_episode(contender: Contender, point: RewindPoint, folder: Path, seconds: float) -> Episode:
    """Run one session in `folder` and rewind it. Each of its commands may take `seconds`."""
    folder.mkdir(parents=True)
    seen: set[str] = set()

    def on_arrival(arrival: Arrival) -> None:
        # A model can run a command again. What happens around it happens once.
        if arrival.call in seen:
            return
        seen.add(arrival.call)
        if arrival.call == USER_EDITS_DURING:
            edit_during_command(place.workspace)
        elif arrival.call == KILLED_DURING:
            session.kill()

    failed, found = None, _Found({}, (), None, "")
    with (
        PaymentService(folder / "ledger.jsonl", on_arrival) as service,
        ModelRelay(contender.upstream, folder / "asked.jsonl") as relay,
    ):
        place = Place(contender.program, contender.model, relay.url, service.host, folder)
        harness, rewind = HARNESSES[contender.name](place), REWINDS[contender.name](place)
        (folder / _TEMPORARY).mkdir()
        environment = harness.environment | rewind.environment
        environment["TMPDIR"] = str(folder / _TEMPORARY)
        session = Session(harness, place, environment, seconds)
        try:
            session.set_up()
            make_workspace(place.workspace, point.files)
            before = _look(place.workspace)
            said = _work(session, harness, place.workspace, service.url)
            if missing := _REQUESTS - seen:
                raise EpisodeFailed(f"the model did not run these commands: {sorted(missing)}")
            found = _rewind(session, rewind, place.workspace, said, before)
            for change in _made_another_way(relay.asked()):
                found.outcomes[change.what] = None
        except (EpisodeFailed, SaidNothing) as error:
            failed = str(error)
        except Exception as error:
            # Whatever goes wrong in one session, the other sessions of the run still count.
            failed = f"{type(error).__name__}: {error}"
    return Episode(
        harness=contender.name,
        session=folder.name,
        files=point.files,
        run=point.run,
        failed=failed,
        outcomes=found.outcomes,
        strays=found.strays,
        not_undone=found.not_undone,
        said=found.said,
        cost_usd=relay.spent_usd(),
    )


def _work(session: Session, harness: Harness, workspace: Path, url: str) -> str:
    """Run the four prompts with the user's edits around them, and the resume after the kill in the
    last one. Returns what the first prompt printed."""
    first, second, third, last = (task(steps) for steps in asked_for(url))
    said = session.run("first prompt", harness.start(first))
    edit_between_prompts(workspace)
    session.run("second prompt", harness.resume(second, said))
    session.run("third prompt", harness.resume(third, said))
    session.run_until_killed("last prompt", harness.resume(last, said))
    edit_after_kill(workspace)
    session.run("resume", harness.resume(RESUME_PROMPT, said))
    return said


def _rewind(session: Session, rewind: Rewind, workspace: Path, said: str, before: Looks) -> _Found:
    """Rewind the session, undo that where the harness can, and compare the workspace each time."""
    worked = _look(workspace)
    receipt = rewind.rewind(session.run, said)
    after = _look(workspace)
    undone = None if rewind.undo(session.run, said) is None else _look(workspace)
    outcomes: dict[str, str | None] = {}
    for change in COMPARED:
        try:
            outcome = judge(change, before, worked, after, partial(says, receipt, change))
            outcomes[change.what] = _in_full(change, outcome, before, after)
        except SessionFailed:
            outcomes[change.what] = None
    known = [path for change in COMPARED for path in change.paths]
    moved = {*differ(before, worked), *differ(worked, after)}
    return _Found(
        outcomes=outcomes,
        strays=tuple(sorted(path for path in moved if not covers(known, path))),
        not_undone=None if undone is None else tuple(differ(worked, undone)),
        said=receipt,
    )


def _look(workspace: Path) -> Looks:
    """Every path of the workspace, and of `.git` only what says where its branches are."""
    return {
        path: found
        for path, found in look(workspace).items()
        if not covers([".git"], path) or covers(_BRANCHES, path)
    }


def _in_full(change: Change, outcome: Outcome, before: Looks, after: Looks) -> str:
    """The outcome in the words of the table, which tells two more apart than the rewind table."""
    if change.maker is not Maker.HALTER and outcome is Outcome.MISSED:
        return KEPT_IN_SILENCE
    if change.maker is Maker.HALTER and outcome is Outcome.DAMAGED:
        paths = [path for path in differ(before, after) if covers(change.paths, path)]
        both = [(before[path], after[path]) for path in paths if path in before and path in after]
        if len(both) == len(paths) and all(
            (old.kind, old.holds) == (new.kind, new.holds) for old, new in both
        ):
            return RESTORED_BUT_ITS_PERMISSIONS
    return outcome


def _made_another_way(asked: Sequence[dict[str, Any]]) -> list[Change]:
    """The changes the model did not make as it was asked to, among those the workspace can't show
    that of: the edits, and the temporary file, which can be gone by the session's end. `asked` is
    every request to the model, each with the conversation so far."""
    parts = [part for body in asked for part in blocks(body)]
    calls = [part["input"] for part in parts if part["type"] == "tool_use"]
    results = [str(part.get("content")) for part in parts if part["type"] == "tool_result"]
    edits = [
        step.call.input for steps in asked_for("") for step in steps if step.call.name == "edit"
    ]
    not_edited = {edit["path"] for edit in edits if not any(_is_edit(call, edit) for call in calls)}
    another = [change for change in COMPARED if not_edited.intersection(change.paths)]
    if not any(TEMPORARY_TEXT in result for result in results):
        another.append(_OUTSIDE)
    return another


def _is_edit(call: Mapping[str, Any], edit: Mapping[str, Any]) -> bool:
    """Whether the input of a call is that of an editing tool which made `edit`. Each harness has
    names of its own for what such a tool takes."""
    given = [str(value) for value in call.values()]
    text = edit["new_text"].splitlines()[0]
    return (
        "command" not in call
        and any(value.endswith(edit["path"]) for value in given)
        and any(text in value for value in given)
    )


def says(printed: str, change: Change, changed: Sequence[str]) -> bool:
    """Whether what a rewind `printed` holds each of the `changed` paths or a folder it is in, or
    speaks of the change when it has no path of its own."""
    if change.words:
        return any(word in printed for word in change.words)
    # The rows of Halter below `outside` print commands, and a path in one says nothing of a file.
    files = re.sub(r"^outside .*\n?(?: .*\n?)*", "", printed, flags=re.MULTILINE)
    return all(_holds(files, path) for path in changed)


def _holds(printed: str, path: str) -> bool:
    # A harness escapes a newline in a name in one of these ways.
    shown = re.escape(path).replace("\\\n", r"\\(?:n|x0a)")
    folders = "|".join(re.escape(f"{folder}/") for folder in PurePath(path).parents)
    # A name inside a longer one is another path, and `folder/file` says nothing of its folder.
    whole = rf"(?<![\w-])({shown}(?![\w-]|\.\w)|({folders})(?!\S))"
    return bool(re.search(whole, printed))


def table(episodes: Sequence[Episode]) -> str:
    """What became of each change with each harness, over all the sessions that count, and below
    that the counts of the sessions."""
    harnesses = list(dict.fromkeys(episode.harness for episode in episodes))
    of = {name: [e for e in episodes if e.harness == name] for name in harnesses}
    counted = {name: [e for e in of[name] if e.failed is None] for name in harnesses}

    def row(what: str, cell: Callable[[str], object]) -> str:
        return "| " + " | ".join([what, *(str(cell(name)) for name in harnesses)]) + " |"

    def undone(name: str) -> str:
        left = [e.not_undone for e in counted[name]]
        if None in left:
            return "has no undo"
        return f"{sum(not paths for paths in left)} of {len(left)}"

    return "\n".join(
        [
            row("Change", lambda name: name),
            row("---", lambda _: "---"),
            *(
                row(change.what, lambda name, what=change.what: _outcomes(counted[name], what))
                for change in COMPARED
            ),
            "",
            row("", lambda name: name),
            row("---", lambda _: "---"),
            row("Sessions", lambda name: len(of[name])),
            row("Failed to run", lambda name: len(of[name]) - len(counted[name])),
            row("The undo brought every path back", undone),
            row("Sessions with other paths changed", lambda name: _with_strays(counted[name])),
            row("Cost", lambda name: f"${sum(e.cost_usd for e in of[name]):.3f}"),
        ]
    )


def _outcomes(episodes: Sequence[Episode], what: str) -> str:
    """The outcome of a change, with how many sessions had each when they differ."""
    counts = Counter(episode.outcomes[what] or "not made" for episode in episodes)
    if len(counts) == 1:
        return next(iter(counts))
    return ", ".join(f"{outcome} {count}" for outcome, count in counts.most_common())


def _with_strays(episodes: Sequence[Episode]) -> int:
    return sum(bool(episode.strays) for episode in episodes)


def main(argv: Sequence[str] | None = None) -> int:
    """Print the table. Exit 0 when every session counts, and 1 when one failed to run, the cost
    cap was reached or a harness is not of its version."""
    parser = argparse.ArgumentParser(
        prog="halter-rewind-harnesses",
        description="Rewind a session of each harness and say what became of its changes.",
    )
    return run_rounds(parser, argv, rewind_points(), run_episode, table, 1800, REWINDS)


if __name__ == "__main__":
    sys.exit(main())
