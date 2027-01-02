"""Read a Harbor job folder into one plain record per trial, once it ends or while it runs.

This is the only module that reads Harbor's own files for the eval tool. What it returns holds
no Harbor type, so the rest of the tool depends on the records alone.
"""

import hashlib
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Literal

from harbor.models.job.lock import LOCK_FILENAME, JobLock, TaskLock, TrialLock
from harbor.models.job.result import JobResult
from harbor.models.trial.result import TrialResult
from pydantic import ValidationError

from halter_harness.container_copies import copy_of
from halter_harness.error_classes import (
    COUNTED_FOR_CLASS,
    GRADER_CRASH,
    GRADER_GAVE_NO_REWARD,
    Counted,
)

RESULT_FILENAME = "result.json"

# The name of the number a grader writes for pass or fail. DeepSWE's grader writes several
# numbers, and this is the one that decides.
REWARD_KEY = "reward"


@dataclass(frozen=True)
class Tokens:
    """A trial's tokens as Harbor counted them."""

    uncached_input: int
    cached_input: int
    output: int


@dataclass(frozen=True)
class Trial:
    """One finished trial: a try of one task by one agent.

    A graded try has a reward of 0 or 1 and no lost class. A lost try has no reward, and its
    lost class says why. The exception class is whatever Harbor recorded, on either kind.
    """

    job_name: str
    trial_name: str
    task_name: str
    task_digest: str
    agent_name: str
    agent_version: str
    model_name: str | None
    reward: Literal[0, 1] | None
    lost_class: str | None
    exception_class: str | None
    harbor_tokens: Tokens | None
    harbor_cost_usd: float | None
    started_at: datetime
    finished_at: datetime
    minutes: float
    result_sha256: str
    agent_dir: Path
    # The name of the trial whose saved work this one graded again, or None for a trial of its own.
    graded_again: str | None = None
    # The copy of a container that such a trial graded, by its image, or None when it was a patch.
    graded_image: str | None = None


@dataclass(frozen=True)
class Job:
    """A finished job: the hash that ties a result to it, and every trial it ran."""

    name: str
    lock_sha256: str
    harbor_version: str | None
    trials: tuple[Trial, ...]


@dataclass(frozen=True)
class JobRefused:
    """A job folder that can't be counted yet, with every reason found."""

    folder: Path
    reasons: tuple[str, ...]


@dataclass(frozen=True)
class _Outcome:
    """How one trial counts: its reward, or the class that lost it."""

    reward: Literal[0, 1] | None
    lost_class: str | None


@dataclass(frozen=True)
class CheckTry:
    """One try of a task check: the reward the grader wrote, or the class the trial ended with.

    Exactly one of reward and error is set. A check keeps any reward, so a task check can say
    which unexpected number removed a task.
    """

    trial_name: str
    task_name: str
    task_digest: str
    agent_name: str
    reward: float | None
    error: str | None


def read_job(folder: Path) -> Job | JobRefused:
    """Read every trial of a finished job, or say why the job can't be counted.

    A job is refused while any planned trial has no result or was cancelled, when a trial ended
    with a class the eval tool's table does not list, and when a reward is anything but pass,
    fail or a crashed grader's -1.
    """
    read = _read_folder(folder, lambda trial_folder: read_trial(folder.name, trial_folder))
    if isinstance(read, JobRefused):
        return read
    lock, trials = read
    return Job(
        name=folder.name,
        lock_sha256=_sha256_of(folder / LOCK_FILENAME),
        harbor_version=lock.harbor.version,
        trials=tuple(sorted(trials, key=lambda trial: trial.trial_name)),
    )


def read_check_job(folder: Path) -> tuple[CheckTry, ...] | JobRefused:
    """Read every try of a finished task-check job, in order of trial name.

    A check job is refused while any planned trial has no result or was cancelled. Any other
    class and any reward are kept as they are, since each one is an outcome of the check.
    """
    read = _read_folder(folder, _read_check_try)
    if isinstance(read, JobRefused):
        return read
    _, tries = read
    return tuple(sorted(tries, key=lambda check: check.trial_name))


def _read_folder[T](
    folder: Path, read_one: Callable[[Path], T | str]
) -> tuple[JobLock, list[T]] | JobRefused:
    """Read each trial of a finished job with `read_one`, or say why the job can't be read."""
    try:
        lock = JobLock.model_validate_json((folder / LOCK_FILENAME).read_text())
        job_result = JobResult.model_validate_json((folder / RESULT_FILENAME).read_text())
    except (OSError, ValidationError) as error:
        return JobRefused(folder, (f"not a Harbor job folder: {error}",))

    reasons: list[str] = []
    trials: list[T] = []
    trial_count = 0
    for trial_folder in _trial_folders(folder):
        trial_count += 1
        read = read_one(trial_folder)
        if isinstance(read, str):
            reasons.append(read)
        else:
            trials.append(read)

    # A run is never read early, so it can't be stopped because it is winning.
    if job_result.finished_at is None:
        reasons.append("the job has not finished")
    if trial_count != len(lock.trials):
        reasons.append(f"{len(lock.trials)} trials were planned and {trial_count} have a result")
    if reasons:
        return JobRefused(folder, tuple(reasons))
    return lock, trials


def _trial_folders(job_folder: Path) -> Iterator[Path]:
    """Every folder of the job that holds a trial's result file."""
    for path in sorted(job_folder.iterdir()):
        if path.is_dir() and (path / RESULT_FILENAME).is_file():
            yield path


def _load_trial(folder: Path) -> tuple[TrialResult, TaskLock] | str:
    """Load a trial's result and the lock of its task, or say why they can't be read."""
    try:
        result = TrialResult.model_validate_json((folder / RESULT_FILENAME).read_text())
        # The trial's lock holds the digest of the task's content as the trial ran it.
        task_lock = TrialLock.model_validate_json((folder / LOCK_FILENAME).read_text()).task
    # A file read part way through a character is as torn as one that does not parse.
    except (OSError, UnicodeDecodeError, ValidationError) as error:
        return f"{folder.name}: not a Harbor trial folder: {error}"
    if result.step_results:
        return f"{folder.name}: a trial in several steps is not one this tool can count"
    return result, task_lock


def _read_check_try(folder: Path) -> CheckTry | str:
    """Read one trial of a task-check job, or say why it can't be read."""
    loaded = _load_trial(folder)
    if isinstance(loaded, str):
        return loaded
    result, task_lock = loaded
    reward: float | None = None
    error = _exception_class(result)
    if error is not None and COUNTED_FOR_CLASS.get(error) is Counted.UNFINISHED:
        return f"{folder.name}: ended with {error}, so the job has not finished"
    if error is None:
        reward = _rewards(result).get(REWARD_KEY)
        if reward is None:
            error = GRADER_GAVE_NO_REWARD
    return CheckTry(
        trial_name=result.trial_name,
        task_name=result.task_name,
        task_digest=task_lock.digest,
        agent_name=result.agent_info.name,
        reward=reward,
        error=error,
    )


@dataclass(frozen=True)
class Planned:
    """What a job's lock plans: how many trials, and how many arms share them."""

    trials: int
    arms: int


def planned_trials(folder: Path) -> Planned | None:
    """What a job's lock plans, or None while the lock can't be read.

    Each arm of a job is an agent with settings of its own.
    """
    try:
        trials = JobLock.model_validate_json((folder / LOCK_FILENAME).read_text()).trials
    except (OSError, UnicodeDecodeError, ValidationError):
        return None
    return Planned(len(trials), len({trial.agent.model_dump_json() for trial in trials}))


@dataclass(frozen=True)
class TrialEnd:
    """How an ended trial ended, before it is counted: its agent and its exception class."""

    agent_name: str | None
    exception_class: str | None


def trial_end(folder: Path) -> TrialEnd | None:
    """Read how a trial ended, or None while its result can't be read.

    Harbor writes a result in place and deletes a trial's folder before running it again, so on a
    running job None means the result is being written or the trial is starting over.
    """
    try:
        result = TrialResult.model_validate_json((folder / RESULT_FILENAME).read_text())
    except (OSError, UnicodeDecodeError, ValidationError):
        return None
    return TrialEnd(agent_name=result.config.agent.name, exception_class=_exception_class(result))


def read_trial(job_name: str, folder: Path) -> Trial | str:
    """Read one ended trial's folder into a record, or say why it can't be counted.

    The job around it may still be running.
    """
    loaded = _load_trial(folder)
    if isinstance(loaded, str):
        return loaded
    result, task_lock = loaded
    if result.started_at is None or result.finished_at is None:
        return f"{folder.name}: the trial has no start or end time"
    outcome = _outcome(result)
    if isinstance(outcome, str):
        return f"{folder.name}: {outcome}"
    task_folder = result.config.task.path
    again = copy_of(task_folder.name) if task_folder is not None else None
    return Trial(
        job_name=job_name,
        trial_name=result.trial_name,
        task_name=result.task_name,
        task_digest=task_lock.digest,
        agent_name=result.agent_info.name,
        agent_version=result.agent_info.version,
        model_name=_model_name(result),
        reward=outcome.reward,
        lost_class=outcome.lost_class,
        exception_class=_exception_class(result),
        harbor_tokens=_tokens(result),
        harbor_cost_usd=result.agent_result.cost_usd if result.agent_result else None,
        started_at=result.started_at,
        finished_at=result.finished_at,
        minutes=(result.finished_at - result.started_at).total_seconds() / 60,
        result_sha256=_sha256_of(folder / RESULT_FILENAME),
        agent_dir=folder / "agent",
        graded_again=again.trial_name if again else _regraded(result),
        graded_image=again.image if again else None,
    )


def _regraded(result: TrialResult) -> str | None:
    """The name of the trial a regrade took its files from, by the folder it read them in."""
    source = result.config.source_trial
    return source.path.name if source is not None and source.path is not None else None


def _model_name(result: TrialResult) -> str | None:
    """The model as Harbor's -m was given it. Harbor keeps a `provider/` prefix apart."""
    info = result.agent_info.model_info
    if info is None:
        return None
    return f"{info.provider}/{info.name}" if info.provider else info.name


def _exception_class(result: TrialResult) -> str | None:
    """The class of the exception the trial ended with, if any."""
    return result.exception_info.exception_type if result.exception_info else None


def _outcome(result: TrialResult) -> _Outcome | str:
    """How the trial counts, by the eval tool's table, or why it can't be counted."""
    exception_class = _exception_class(result)
    if exception_class is not None:
        counted = COUNTED_FOR_CLASS.get(exception_class)
        if counted is None:
            return f"ended with {exception_class}, which the eval tool's table does not list"
        if counted is Counted.UNFINISHED:
            return f"ended with {exception_class}, so the job has not finished"
        if counted is Counted.LOST:
            return _Outcome(reward=None, lost_class=exception_class)
        if counted is Counted.FAILED:
            return _Outcome(reward=0, lost_class=None)
        if not _rewards(result):
            return _Outcome(reward=None, lost_class=GRADER_GAVE_NO_REWARD)
    return _graded_outcome(result)


def _rewards(result: TrialResult) -> dict[str, float | int]:
    """Every number the grader wrote, empty when it wrote none."""
    if result.verifier_result is None or result.verifier_result.rewards is None:
        return {}
    return result.verifier_result.rewards


def _graded_outcome(result: TrialResult) -> _Outcome | str:
    """Read the reward of a trial whose grade counts."""
    rewards = _rewards(result)
    if REWARD_KEY not in rewards:
        return f"the grader wrote no number named {REWARD_KEY!r}"
    reward = rewards[REWARD_KEY]
    if reward == -1:
        return _Outcome(reward=None, lost_class=GRADER_CRASH)
    if reward == 0:
        return _Outcome(reward=0, lost_class=None)
    if reward == 1:
        return _Outcome(reward=1, lost_class=None)
    return f"reward {reward} is neither pass, fail nor a crashed grader's -1"


def _tokens(result: TrialResult) -> Tokens | None:
    """Harbor's token counts, which hold the cached tokens inside the input count."""
    context = result.agent_result
    if context is None:
        return None
    input_tokens, cached, output = (
        context.n_input_tokens,
        context.n_cache_tokens,
        context.n_output_tokens,
    )
    if input_tokens is None or cached is None or output is None:
        return None
    return Tokens(uncached_input=input_tokens - cached, cached_input=cached, output=output)


def _sha256_of(path: Path) -> str:
    """The hex sha256 of a file's bytes."""
    return hashlib.sha256(path.read_bytes()).hexdigest()
