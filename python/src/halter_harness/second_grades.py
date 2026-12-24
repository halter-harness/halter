"""halter-second-grades: grade a finished job's tries again, at the first "done" and at the end.

It writes two folders that Harbor's regrade reads. One holds every graded try as it ended, so the
same state is graded twice and shows how far a grade can be trusted. The other holds the tries
whose work changed after the first "done", as it stood then. Both are made the same way and graded
by the same command, so the two grades of a try differ only by its patch.
"""

import argparse
import json
import shlex
import shutil
import subprocess
import sys
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

from halter_harness.first_state import (
    GRADED_PATCH,
    MOST_PATCH_BYTES,
    RESULT,
    Changed,
    NotSaved,
    first_state,
)
from halter_harness.held_tasks import held_tasks
from halter_harness.job_files import TRIALS_AT_ONCE
from halter_harness.job_folder import JobRefused, Trial, read_job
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
    _, unusable = held_tasks(tasks, {trial.task_name: trial.task_digest for trial in graded})
    if unusable:
        raise Refused("\n".join(unusable))
    sources = job_folder.parent.parent / SOURCES / job.name
    if sources.exists():
        raise Refused(f"{sources} exists, so this job was prepared before")
    # Not in the jobs folder, where everything is taken for a job that Harbor ran.
    unfinished = sources.with_name(f"{job.name}-unfinished")
    try:
        if unfinished.exists():
            shutil.rmtree(unfinished)
        written, left_out = _write(job_folder, unfinished, graded)
        unfinished.rename(sources)
    except OSError as error:
        raise Refused(f"{unfinished} can't be written: {error}") from error
    names = {END: END_JOB, FIRST: FIRST_JOB}
    gradings = [
        SecondGrading(
            source=sources / part,
            tries=tries,
            command=_command(sources / part, names[part].format(job=job.name), job_folder, tasks),
        )
        for part, tries in written.items()
        if tries
    ]
    return Prepared(gradings, left_out)


def _write(job_folder: Path, folder: Path, graded: list[Trial]) -> tuple[dict[str, int], list[str]]:
    """Write both parts, and return how many tries each holds and why others are left out."""
    written = {END: 0, FIRST: 0}
    left_out = []
    for part in written:
        (folder / part).mkdir(parents=True)
        shutil.copyfile(job_folder / CONFIG, folder / part / CONFIG)
    for trial in graded:
        trial_folder = trial.agent_dir.parent
        state = first_state(trial_folder)
        try:
            _write_try(trial_folder, folder / END / trial.trial_name, None)
            written[END] += 1
            if isinstance(state, Changed):
                _write_try(trial_folder, folder / FIRST / trial.trial_name, state.patch)
                written[FIRST] += 1
        except _Unusable as error:
            left_out.append(f"{trial.trial_name}: {error}")
            continue
        if isinstance(state, NotSaved):
            left_out.append(f"{trial.trial_name}: no first grade: {state.reason}")
    return written, left_out


def _command(source: Path, regraded: str, job_folder: Path, tasks: Path) -> list[str]:
    """Harbor's command that grades a folder of tries into the job `regraded`."""
    return [
        "harbor", "job", "regrade", str(source), "--task-path", str(tasks),
        "--job-name", regraded, "--jobs-dir", str(job_folder.parent),
        "--env", "docker", "--n-concurrent", str(TRIALS_AT_ONCE["docker"]),
    ]  # fmt: skip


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
