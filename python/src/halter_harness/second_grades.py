"""halter-second-grades: grade a finished job's tries again, at the first "done" and at the end.

It writes two folders for Harbor. One holds every graded try as it ended, so the
same state is graded twice and shows how far a grade can be trusted. The other holds the tries
whose work changed after the first "done", as it stood then. Both are made the same way and graded
by the same command, so the two grades of a try differ only by its work. A task that is graded
in its own container has copies of that container in place of patches, on the machine that ran it.
"""

import argparse
import json
import shlex
import shutil
import subprocess
import sys
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path

from harbor.models.task.task import Task

from halter_harness.container_copies import (
    GRADINGS_OF_AN_END,
    ContainerCopy,
    copies_job,
    write_copy_tasks,
)
from halter_harness.first_state import (
    GRADED_PATCH,
    MOST_PATCH_BYTES,
    RESULT,
    Changed,
    Copied,
    NotSaved,
    first_state,
)
from halter_harness.held_tasks import graded_by, held_tasks
from halter_harness.job_files import TRIALS_AT_ONCE, run_command
from halter_harness.job_folder import JobRefused, Trial, read_job
from halter_harness.kept_work import KeptAs
from halter_harness.trial_files import unreadable_reason, write_new_file

END_JOB = "{job}-end"
FIRST_JOB = "{job}-first"

# The folder beside the jobs folder for what is graded again, and the two parts of each job's.
SOURCES = "second-grades"
END = "end"
FIRST = "first"

CONFIG = "config.json"
MANIFEST = Path("artifacts", "manifest.json")
MOST_BYTES = {GRADED_PATCH: MOST_PATCH_BYTES, MANIFEST: 1 << 20}


class Refused(Exception):
    """The job can't be graded again."""


class _Unusable(Exception):
    """A try lacks a file the grader needs."""


@dataclass(frozen=True)
class SecondGrading:
    """One folder of tries to grade again, with the Harbor command that does it."""

    source: Path
    tries: int
    command: list[str]


@dataclass(frozen=True)
class Prepared:
    """What there is to grade again, and why each other graded try is left out of a part of it."""

    gradings: list[SecondGrading]
    left_out: list[str]


@dataclass(frozen=True)
class _Again:
    """A finished job whose tries are to be graded again."""

    job_folder: Path
    tasks: Path
    held: Mapping[str, Task]
    """The tasks of its graded tries, by name."""
    unfinished: Path
    """Where everything is written, before the folder gets its name `sources`."""
    sources: Path
    graded: Sequence[Trial]

    def regraded(self, part: str) -> str:
        """The name of the job that grades one part."""
        return {END: END_JOB, FIRST: FIRST_JOB}[part].format(job=self.job_folder.name)


def prepare_second_grades(job_folder: Path, tasks: Path) -> Prepared:
    """Write the folders to grade again, in `second-grades/<job>` beside the jobs folder.

    Both folders appear there at once and whole, or neither does. Raises Refused for a job that
    hasn't finished, one that was prepared before, one without a graded try, and for a tasks
    folder that doesn't hold the tasks as the job ran them.
    """
    job = read_job(job_folder)
    if isinstance(job, JobRefused):
        raise Refused("\n".join(job.reasons))
    graded = [trial for trial in job.trials if trial.reward is not None]
    if not graded:
        raise Refused(f"{job_folder}: holds no graded try")
    held, unusable = held_tasks(tasks, {trial.task_name: trial.task_digest for trial in graded})
    if unusable:
        raise Refused("\n".join(unusable))
    ways = {graded_by(task) for task in held.values()}
    if len(ways) != 1 or None in ways:
        raise Refused(f"{job_folder}: not every task is graded by its patch or by its container")
    sources = job_folder.parent.parent / SOURCES / job.name
    if sources.exists():
        raise Refused(f"{sources} exists, so this job was prepared before")
    # Not in the jobs folder, where everything is taken for a job that Harbor ran.
    unfinished = sources.with_name(f"{job.name}-unfinished")
    again = _Again(job_folder, tasks, held, unfinished, sources, graded)
    try:
        if unfinished.exists():
            shutil.rmtree(unfinished)
        if ways == {KeptAs.PATCH}:
            prepared = _prepare_patches(again)
        else:
            prepared = _prepare_copies(again)
        unfinished.rename(sources)
    except OSError as error:
        raise Refused(f"{unfinished} can't be written: {error}") from error
    except ValueError as error:
        raise Refused(f"{job_folder / CONFIG} is not one Harbor takes: {error}") from error
    return prepared


def _prepare_patches(again: _Again) -> Prepared:
    """Write each try for Harbor's regrade, once with its last patch and once with its first."""
    written = {END: 0, FIRST: 0}
    left_out = []
    for part in written:
        (again.unfinished / part).mkdir(parents=True)
        shutil.copyfile(again.job_folder / CONFIG, again.unfinished / part / CONFIG)
    for trial in again.graded:
        trial_folder = trial.agent_dir.parent
        state = first_state(trial_folder)
        try:
            _write_try(trial_folder, again.unfinished / END / trial.trial_name, None)
            written[END] += 1
            if isinstance(state, Changed):
                _write_try(trial_folder, again.unfinished / FIRST / trial.trial_name, state.patch)
                written[FIRST] += 1
        except _Unusable as error:
            left_out.append(f"{trial.trial_name}: {error}")
            continue
        if isinstance(state, NotSaved):
            left_out.append(f"{trial.trial_name}: no first grade: {state.reason}")
    gradings = [
        SecondGrading(
            source=again.sources / part,
            tries=tries,
            command=[
                "harbor", "job", "regrade", str(again.sources / part),
                "--task-path", str(again.tasks), "--job-name", again.regraded(part),
                "--jobs-dir", str(again.job_folder.parent),
                "--env", "docker", "--n-concurrent", str(TRIALS_AT_ONCE["docker"]),
            ],
        )
        for part, tries in written.items()
        if tries
    ]  # fmt: skip
    return Prepared(gradings, left_out)


def _prepare_copies(again: _Again) -> Prepared:
    """Write a task for each copy of a try's container, and a job file for each part."""
    copies: dict[str, list[tuple[ContainerCopy, Task]]] = {END: [], FIRST: []}
    left_out = []
    for trial in again.graded:
        state = first_state(trial.agent_dir.parent)
        if not isinstance(state, Copied):
            reason = state.reason if isinstance(state, NotSaved) else "it kept no container"
            left_out.append(f"{trial.trial_name}: {reason}")
            continue
        task = again.held[trial.task_name]
        copies[END].append((ContainerCopy(trial.trial_name, state.end), task))
        if state.changed:
            copies[FIRST].append((ContainerCopy(trial.trial_name, state.first), task))
    gradings = []
    again.unfinished.mkdir(parents=True)
    for part, times in ((END, GRADINGS_OF_AN_END), (FIRST, 1)):
        if not copies[part]:
            continue
        source = again.sources / part
        write_copy_tasks(again.unfinished / part, copies[part])
        only_copies = [copy for copy, _ in copies[part]]
        job = copies_job(
            again.job_folder / CONFIG, again.regraded(part), source, only_copies, times
        )
        (again.unfinished / f"{part}.json").write_text(job)
        command = run_command(again.sources / f"{part}.json")
        gradings.append(SecondGrading(source, len(copies[part]), command))
    return Prepared(gradings, left_out)


def _write_try(trial_folder: Path, copy: Path, patch: bytes | None) -> None:
    """Copy what Harbor's regrade reads of a try, without its logs, and put `patch` in its place.

    A try that lacks a file raises `_Unusable`, and nothing of it is copied.
    """
    for path, most_bytes in MOST_BYTES.items():
        reason = unreadable_reason(trial_folder / path, trial_folder, most_bytes)
        if reason is not None:
            raise _Unusable(f"{path.name} {reason}")
    try:
        manifest = json.loads((trial_folder / MANIFEST).read_text())
        # Harbor collects the folder the patch is in and then skips the patch, which it has
        # already. Its regrade takes that for a missing file.
        for entry in manifest:
            if entry["destination"] == GRADED_PATCH.as_posix():
                entry["status"] = "ok"
    except (ValueError, KeyError, TypeError) as error:
        raise _Unusable(f"{MANIFEST.name} can't be read: {error!r}") from error
    copy.mkdir()
    for name in (CONFIG, RESULT):
        shutil.copyfile(trial_folder / name, copy / name)
    shutil.copytree(trial_folder / "artifacts", copy / "artifacts", symlinks=True)
    if patch is not None:
        write_new_file(copy / GRADED_PATCH, patch)
    write_new_file(copy / MANIFEST, json.dumps(manifest, indent=2).encode())


def main(
    argv: Sequence[str] | None = None, run: Callable[[list[str]], int] = subprocess.call
) -> int:
    """Grade a finished job's tries again. The exit status says whether every grading ran."""
    parser = argparse.ArgumentParser(prog="halter-second-grades", description=__doc__)
    parser.add_argument("job", type=Path, help="a finished job whose tries saved their first done")
    parser.add_argument("--tasks", type=Path, required=True, help="the folder of the job's tasks")
    arguments = parser.parse_args(argv)
    try:
        prepared = prepare_second_grades(arguments.job.resolve(), arguments.tasks.resolve())
    except Refused as refusal:
        print(f"nothing was graded again:\n{refusal}", file=sys.stderr)
        return 1
    if prepared.left_out:
        print(f"{len(prepared.left_out)} tries are left out:", *prepared.left_out, sep="\n  ")
    failed = 0
    for grading in prepared.gradings:
        # Shown before it runs, so a grading that fails can be started again by hand.
        print(f"{grading.source} ({grading.tries} tries)\n  {shlex.join(grading.command)}")
        sys.stdout.flush()
        failed += run(grading.command) != 0
    if failed:
        print(f"{failed} of {len(prepared.gradings)} gradings failed", file=sys.stderr)
    return 1 if failed else 0
