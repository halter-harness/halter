"""Choose finished tries for the inspector, and put what it needs to know of each in a folder.

Every failed try that left work is taken, and as many tries that passed, of the same tasks and as
far as possible as many of each task. Half of the tasks is for choosing the inspector's
instructions and the other half for reading how good it is, so no task is in both.
"""

import argparse
import json
import random
import shutil
import sys
from collections import Counter, defaultdict
from collections.abc import Sequence
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from halter_harness.job_folder import Job, JobRefused, Trial, read_job
from halter_harness.mini_swe_record import NotConverted, record_lines
from halter_harness.seeded_random import shuffled
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason

# The halves of the tasks.
CHOOSE, READ = "choose", "read"
# The file that names the tries, and the files of one try beside it.
TRIES_FILE = "tries.json"
RECORD_FILE = "record.jsonl"
CHANGES_FILE = "changes.patch"
# What inspectors reported of a try before, where someone put it there for a check.
REPORTS_FILE = "reports.json"
# Where DeepSWE leaves the work of a try, inside its trial's folder.
_PATCH = Path("artifacts/logs/artifacts/model.patch")
_MINI_SWE = "mini-swe-agent"


class NotChosen(Exception):
    """The tries can't be chosen or read, for the reasons given."""


@dataclass(frozen=True)
class ChosenTry:
    """One finished try: the work of the trial `trial` of the job `job`. `number` counts the tries
    of its task from 1, the failed ones first. `half` says what the task is used for, and `digest`
    which version of it."""

    task: str
    digest: str
    number: int
    half: str
    job: str
    trial: str
    agent: str
    passed: bool

    def folder(self, tries: Path) -> Path:
        """The folder of the try's files below `tries`."""
        return folder_of(tries, self.task.rsplit("/", 1)[-1], self.number)


def folder_of(tries: Path, short_task: str, number: int) -> Path:
    """The folder below `tries` of try `number` of the task that Harbor calls `short_task`."""
    return tries / short_task / str(number)


def choose(trials: Sequence[Trial], seed: str) -> list[tuple[ChosenTry, Trial]]:
    """The tries to inspect, by task and number. The same trials and seed give the same tries.

    Raises NotChosen when there are fewer passed tries than failed ones, or when a task comes in
    two versions, since one image could not hold both.
    """
    by_task: defaultdict[str, list[Trial]] = defaultdict(list)
    for trial in sorted(trials, key=lambda trial: (trial.job_name, trial.trial_name)):
        if trial.reward is not None and _patch(trial).is_file() and _patch(trial).stat().st_size:
            by_task[trial.task_name].append(trial)
    failed = {
        task: [trial for trial in of_task if trial.reward == 0]
        for task, of_task in sorted(by_task.items())
    }
    failed = {task: of_task for task, of_task in failed.items() if of_task}
    mixed = [task for task in failed if len({trial.task_digest for trial in by_task[task]}) > 1]
    if mixed:
        raise NotChosen(f"tasks that come in two versions: {', '.join(mixed)}")
    draw = random.Random(seed)
    passed: dict[str, list[Trial]] = {}
    left = []
    for task, of_task in failed.items():
        order = shuffled([trial for trial in by_task[task] if trial.reward == 1], draw)
        passed[task] = order[: len(of_task)]
        left += order[len(of_task) :]
    short = sum(map(len, failed.values())) - sum(map(len, passed.values()))
    if short > len(left):
        raise NotChosen(f"{short - len(left)} passed tries too few")
    for trial in shuffled(left, draw)[:short]:
        passed[trial.task_name].append(trial)
    halves = _halves({task: len(of_task) for task, of_task in failed.items()}, draw)
    return [
        (_chosen(trial, number, halves[task]), trial)
        for task in failed
        for number, trial in enumerate(failed[task] + passed[task], start=1)
    ]


def _chosen(trial: Trial, number: int, half: str) -> ChosenTry:
    return ChosenTry(
        task=trial.task_name,
        digest=trial.task_digest,
        number=number,
        half=half,
        job=trial.job_name,
        trial=trial.trial_name,
        agent=trial.agent_name,
        passed=trial.reward == 1,
    )


def _halves(failed: dict[str, int], draw: random.Random) -> dict[str, str]:
    """Which half each task is in. Tasks next to each other in failed tries go to different halves,
    so both halves get about as many."""
    order = sorted(failed, key=lambda task: (-failed[task], task))
    halves = {}
    for place in range(0, len(order), 2):
        halves |= dict(zip(order[place : place + 2], shuffled([CHOOSE, READ], draw), strict=False))
    return halves


def _patch(trial: Trial) -> Path:
    return trial.agent_dir.parent / _PATCH


def write_tries(chosen: Sequence[tuple[ChosenTry, Trial]], out: Path) -> None:
    """Write each try's record and changes to its folder in `out`, and the list of them last.

    Raises NotChosen when `out` exists or a try can't be read, and then leaves no `out`.
    """
    try:
        out.mkdir(parents=True)
    except FileExistsError:
        raise NotChosen(f"{out} exists already") from None
    problems = []
    for one, trial in chosen:
        folder = one.folder(out)
        folder.mkdir(parents=True)
        problem = _write_try(trial, folder)
        if problem is not None:
            problems.append(f"{one.job}/{one.trial}: {problem}")
    if problems:
        shutil.rmtree(out)
        raise NotChosen("\n".join(problems))
    listed = json.dumps([asdict(one) for one, _ in chosen], indent=2)
    (out / TRIES_FILE).write_text(listed + "\n")


def _write_try(trial: Trial, folder: Path) -> str | None:
    """Write one try's two files, or say why they can't be read."""
    trial_folder = trial.agent_dir.parent
    if trial.agent_name == _MINI_SWE:
        record = trial.agent_dir / "trajectory.json"
    else:
        records = sorted((trial.agent_dir / "halter").glob("*/record.jsonl"))
        if len(records) != 1:
            return f"it left {len(records)} records, not one"
        [record] = records
    for path in (record, _patch(trial)):
        reason = unreadable_reason(path, trial_folder, MOST_RECORD_BYTES)
        if reason is not None:
            return f"{path.name} {reason}"
    shutil.copyfile(_patch(trial), folder / CHANGES_FILE)
    if trial.agent_name != _MINI_SWE:
        shutil.copyfile(record, folder / RECORD_FILE)
        return None
    try:
        lines = record_lines(json.loads(record.read_text()))
    except (ValueError, NotConverted) as error:
        return f"{record.name}: {error}"
    (folder / RECORD_FILE).write_text("".join(json.dumps(line) + "\n" for line in lines))
    return None


def read_tries(folder: Path) -> list[ChosenTry]:
    """The tries that `write_tries` listed in `folder`. Raises NotChosen when it holds no list."""
    try:
        listed: list[dict[str, Any]] = json.loads((folder / TRIES_FILE).read_text())
        return [ChosenTry(**one) for one in listed]
    except (OSError, ValueError, TypeError) as error:
        raise NotChosen(f"{folder} holds no list of tries: {error}") from error


def main(argv: Sequence[str] | None = None) -> int:
    """Choose the tries of finished jobs and write them. Exit 1 with the reason when it can't."""
    parser = argparse.ArgumentParser(prog="halter-inspected-tries", description=__doc__)
    parser.add_argument("jobs", type=Path, nargs="+", help="a finished DeepSWE job folder")
    parser.add_argument("--seed", required=True, help="the seed of the draws")
    parser.add_argument("--out", type=Path, required=True, help="a new folder for the tries")
    given = parser.parse_args(argv)
    read = [read_job(folder) for folder in given.jobs]
    try:
        refused = [job for job in read if isinstance(job, JobRefused)]
        if refused:
            reasons = (f"{job.folder}: {why}" for job in refused for why in job.reasons)
            raise NotChosen("\n".join(reasons))
        jobs = [job for job in read if isinstance(job, Job)]
        twice = sorted(
            name for name, count in Counter(job.name for job in jobs).items() if count > 1
        )
        if twice:
            raise NotChosen(f"named twice: {', '.join(twice)}")
        trials = [trial for job in jobs for trial in job.trials]
        chosen = choose(trials, given.seed)
        write_tries(chosen, given.out)
    except (NotChosen, OSError) as error:
        print(f"halter-inspected-tries: {error}", file=sys.stderr)
        return 1
    failed = sum(not one.passed for one, _ in chosen)
    tasks = {one.task: one.half for one, _ in chosen}
    halves = ", ".join(f"{list(tasks.values()).count(half)} to {half}" for half in (CHOOSE, READ))
    print(
        f"{failed} failed and {len(chosen) - failed} passed tries of {len(tasks)} tasks: {halves}"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
