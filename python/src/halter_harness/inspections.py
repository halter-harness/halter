"""Read what the inspectors of finished jobs found, and whether each rebuilt try kept its grade."""

import json
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.atif_trace import RecordNotTraceable, read_record
from halter_harness.inspected_tries import ChosenTry
from halter_harness.job_folder import JobRefused, Trial, read_job
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason

# How a prompt ends when the model was stopped by something else than its work or a limit of its
# own. What it found until then says nothing of what it finds.
BROKEN_OFF = ("cancelled", "model_error")
# What tells one fault from another. The inspector is told why a report doesn't count, so it reports
# the fault again with what was wrong put right and the rest as it was.
_NAMES_A_FAULT = ("problem", "words", "test_file", "command")


class NotRead(Exception):
    """The jobs can't be read, for the reasons given."""


@dataclass(frozen=True)
class Inspection:
    """What came of one arm's inspection of one try.

    `findings` counted, and `dropped` did not because the record bears them out in no way. A report
    that was put right and then counted is not among the dropped ones. Both are
    None when the inspector was cut off, by a failed model call or from outside. One that came to a
    limit of its own did inspect. `passed` is the grade of the rebuilt work, None when the trial was
    lost or ended before the inspector began, so that nothing was rebuilt. `is_moved` says that the
    project's repository was changed after the rebuild, so the grade may be that of other work.
    `is_finished` says that the inspector stopped by itself and not at a limit of its own. `refused`
    are all the reports that did not count when they were made, those put right later too.
    """

    tried: ChosenTry
    arm: str
    passed: bool | None
    is_moved: bool
    findings: list[dict[str, Any]] | None
    dropped: list[dict[str, Any]] | None
    cost_usd: float | None
    trial_folder: Path
    is_finished: bool = True
    refused: list[dict[str, Any]] | None = None

    @property
    def is_rebuilt(self) -> bool:
        """Whether the graded work is the try's, by its repository and its grade before."""
        return self.passed == self.tried.passed and not self.is_moved


def read_inspections(jobs: Sequence[Path], tries: Sequence[ChosenTry]) -> list[Inspection]:
    """Every inspection of the finished `jobs`, by task, number and arm.

    Raises NotRead when a job isn't finished, a trial names no try, or an arm inspected a try twice.
    """
    return [_inspection(tried, arm, trial) for tried, arm, trial in trials_of(jobs, tries)]


def trials_of(
    jobs: Sequence[Path], tries: Sequence[ChosenTry]
) -> list[tuple[ChosenTry, str, Trial]]:
    """Every trial of the finished `jobs` with the try and the arm it was for, by task, number and
    arm. Raises NotRead when a job isn't finished, a trial names no try, or an arm had a try twice.
    """
    by_number = {(one.task, one.number): one for one in tries}
    read: dict[tuple[str, int, str], tuple[ChosenTry, str, Trial]] = {}
    problems = []
    for folder in jobs:
        job = read_job(folder)
        if isinstance(job, JobRefused):
            problems += [f"{folder}: {why}" for why in job.reasons]
            continue
        for trial in job.trials:
            number, arm = _settings(trial)
            tried = by_number.get((trial.task_name, number))
            if tried is None:
                problems.append(f"{folder}/{trial.trial_name}: no try {number} was chosen")
            elif (trial.task_name, number, arm) in read:
                problems.append(f"{folder}/{trial.trial_name}: {arm} had its try before")
            else:
                read[trial.task_name, number, arm] = (tried, arm, trial)
    if problems:
        raise NotRead("\n".join(problems))
    return [read[key] for key in sorted(read)]


def _settings(trial: Trial) -> tuple[int, str]:
    """Which try the trial was for, and which arm, as its own settings say.

    The sandbox can't write to the trial's settings, so they hold also when the agent never began.
    """
    config = json.loads((trial.agent_dir.parent / "config.json").read_text())
    settings = config["agent"]["kwargs"]
    return settings["number"], settings["arm"]


def _inspection(tried: ChosenTry, arm: str, trial: Trial) -> Inspection:
    session = session_of(trial)
    inspected = next((line for line in reversed(session) if line["type"] == "inspected"), None)
    ended = next((line for line in reversed(session) if line["type"] == "prompt_ended"), None)
    helper = next((line for line in reversed(session) if line["type"] == "helper_ended"), {})
    is_whole = ended is not None and ended["reason"] not in BROKEN_OFF
    found = inspected if is_whole else None
    return Inspection(
        tried=tried,
        arm=arm,
        passed=trial.reward == 1 if session and trial.reward is not None else None,
        is_moved=inspected is not None and inspected["repository_moved"],
        findings=None if found is None else found["findings"],
        dropped=None if found is None else _never_counted(found),
        cost_usd=trial.harbor_cost_usd,
        trial_folder=trial.agent_dir.parent,
        is_finished=helper.get("reason", "completed") == "completed",
        refused=None if found is None else found["dropped"],
    )


def _never_counted(inspected: dict[str, Any]) -> list[dict[str, Any]]:
    """The dropped reports of faults that no finding tells of. A finding tells of the same fault
    when it has the same problem, broken words or test, or command."""
    told = {
        (name, finding[name])
        for finding in inspected["findings"]
        for name in _NAMES_A_FAULT
        if finding.get(name)
    }
    return [
        report
        for report in inspected["dropped"]
        if not any((name, report.get(name)) in told for name in _NAMES_A_FAULT)
    ]


def session_of(trial: Trial) -> list[dict[str, Any]]:
    """The lines of the trial's record, none when it left no record that can be read."""
    lines: list[dict[str, Any]] = []
    for record in sorted((trial.agent_dir / "halter").glob("*/record.jsonl")):
        if unreadable_reason(record, trial.agent_dir, MOST_RECORD_BYTES) is not None:
            continue
        try:
            lines += read_record(record)
        except RecordNotTraceable:
            continue
    return lines
