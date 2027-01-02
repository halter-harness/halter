"""Tests for the job folder reader and its error class table, on made-up job folders."""

import hashlib
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from uuid import UUID

import pytest
from harbor.models.agent.context import AgentContext
from harbor.models.job.config import RetryConfig
from harbor.models.job.lock import HarborLockInfo, JobLock, TaskLock, TrialLock, VerifierLock
from harbor.models.job.result import JobResult, JobStats
from harbor.models.task.id import LocalTaskId
from harbor.models.trial.config import (
    AgentConfig,
    SourceTrialConfig,
    TaskConfig,
    TrialConfig,
)
from harbor.models.trial.error_policy import ERROR_POLICIES
from harbor.models.trial.result import AgentInfo, ExceptionInfo, ModelInfo, TrialResult
from harbor.models.verifier.result import VerifierResult

from halter_harness.error_classes import (
    COUNTED_FOR_CLASS,
    GRADER_CRASH,
    GRADER_GAVE_NO_REWARD,
    Counted,
)
from halter_harness.job_folder import (
    CheckTry,
    Job,
    JobRefused,
    Tokens,
    Trial,
    read_check_job,
    read_job,
)

START = datetime(2027, 1, 10, 9, 0, tzinfo=UTC)
DIGEST = "sha256:" + "a" * 64


@dataclass
class MadeUpTrial:
    """What a made-up trial ends with. The defaults are a solved try with token counts."""

    name: str = "fix-the-parser__aaaaaaa"
    task: str = "fix-the-parser"
    agent: str = "halter-baseline"
    rewards: dict[str, float | int] | None = field(default_factory=lambda: {"reward": 1})
    exception: str | None = None
    tokens: tuple[int | None, int | None, int | None] | None = (1000, 300, 50)
    minutes: float = 12.5
    with_lock: bool = True
    digest: str = DIGEST
    model_provider: str | None = None
    grades_again: Path | None = None
    task_folder: str | None = None


def write_trial(job: Path, trial: MadeUpTrial) -> None:
    """Write a trial folder as Harbor would, with its result and lock files."""
    config = TrialConfig(
        task=TaskConfig(path=Path("tasks") / (trial.task_folder or trial.task)),
        agent=AgentConfig(name=trial.agent),
        trial_name=trial.name,
        source_trial=None
        if trial.grades_again is None
        else SourceTrialConfig(action="regrade", type="local", path=trial.grades_again),
    )
    context = None
    if trial.tokens is not None:
        context = AgentContext(
            n_input_tokens=trial.tokens[0],
            n_cache_tokens=trial.tokens[1],
            n_output_tokens=trial.tokens[2],
            cost_usd=0.02,
        )
    exception = None
    if trial.exception is not None:
        exception = ExceptionInfo(
            exception_type=trial.exception,
            exception_message="made up",
            exception_traceback="",
            occurred_at=START,
        )
    result = TrialResult(
        task_name=trial.task,
        trial_name=trial.name,
        trial_uri=f"file:///jobs/example/{trial.name}",
        task_id=LocalTaskId(path=Path("tasks") / trial.task),
        task_checksum="unused",
        config=config,
        agent_info=AgentInfo(
            name=trial.agent,
            version="0.1.0",
            model_info=ModelInfo(name="example-model-1", provider=trial.model_provider),
        ),
        agent_result=context,
        verifier_result=VerifierResult(rewards=trial.rewards),
        exception_info=exception,
        started_at=START,
        finished_at=START + timedelta(minutes=trial.minutes),
    )
    folder = job / trial.name
    folder.mkdir(parents=True)
    (folder / "result.json").write_text(result.model_dump_json())
    if trial.with_lock:
        (folder / "lock.json").write_text(trial_lock(trial).model_dump_json())


def trial_lock(trial: MadeUpTrial) -> TrialLock:
    """The lock Harbor writes for a planned trial."""
    agent = AgentConfig(name=trial.agent)
    return TrialLock(
        task=TaskLock(name=trial.task, type="local", digest=trial.digest),
        agent=agent,
        environment=TrialConfig(task=TaskConfig(path=Path("x")), agent=agent).environment,
        verifier=VerifierLock(),
    )


def write_job(
    tmp_path: Path,
    trials: list[MadeUpTrial],
    planned: int | None = None,
    finished: bool = True,
    name: str = "example-job",
    arms: int = 1,
) -> Path:
    """Write a job folder holding the trials, with `planned` trials of `arms` arms in its lock."""
    job = tmp_path / name
    job.mkdir()
    locks = [trial_lock(MadeUpTrial(agent=f"example-agent-{arm}")) for arm in range(arms)]
    count = len(trials) if planned is None else planned
    planned_trials = [locks[index % arms] for index in range(count)]
    lock = JobLock(
        created_at=START,
        harbor=HarborLockInfo(version="0.28.0"),
        n_concurrent_trials=2,
        retry=RetryConfig(),
        trials=planned_trials,
    )
    (job / "lock.json").write_text(lock.model_dump_json())
    result = JobResult(
        id=UUID(int=1),
        started_at=START,
        finished_at=START + timedelta(hours=1) if finished else None,
        n_total_trials=len(planned_trials),
        stats=JobStats(),
    )
    (job / "result.json").write_text(result.model_dump_json())
    for trial in trials:
        write_trial(job, trial)
    return job


def read_one(tmp_path: Path, trial: MadeUpTrial) -> Trial:
    """Read a job of one trial and return that trial's record."""
    job = read_job(write_job(tmp_path, [trial]))
    assert isinstance(job, Job), job
    (only,) = job.trials
    return only


def reasons_for(
    tmp_path: Path, trials: list[MadeUpTrial], planned: int | None = None, finished: bool = True
) -> str:
    """Read a job that must be refused, and return its reasons as one text."""
    refused = read_job(write_job(tmp_path, trials, planned, finished))
    assert isinstance(refused, JobRefused), refused
    return "\n".join(refused.reasons)


def test_a_solved_trial_is_read_with_every_field(tmp_path: Path):
    trial = read_one(tmp_path, MadeUpTrial())
    folder = tmp_path / "example-job" / "fix-the-parser__aaaaaaa"
    assert trial.job_name == "example-job"
    assert trial.trial_name == "fix-the-parser__aaaaaaa"
    assert trial.task_name == "fix-the-parser"
    assert trial.task_digest == DIGEST
    assert trial.agent_name == "halter-baseline"
    assert trial.agent_version == "0.1.0"
    assert trial.model_name == "example-model-1"
    assert (trial.reward, trial.lost_class, trial.exception_class) == (1, None, None)
    assert trial.harbor_tokens == Tokens(uncached_input=700, cached_input=300, output=50)
    assert trial.harbor_cost_usd == 0.02
    assert (trial.started_at, trial.minutes) == (START, 12.5)
    assert trial.finished_at == START + timedelta(minutes=12.5)
    assert trial.result_sha256 == hashlib.sha256((folder / "result.json").read_bytes()).hexdigest()
    assert trial.agent_dir == folder / "agent"


def test_a_trial_that_graded_a_copy_names_its_try_and_the_copy(tmp_path: Path):
    image = "0123456789abcdef" * 4
    trial = read_one(tmp_path, MadeUpTrial(task_folder=f"fix__aaaaaaa@{image}"))
    assert (trial.graded_again, trial.graded_image) == ("fix__aaaaaaa", f"sha256:{image}")


@pytest.mark.parametrize("folder", ["fix-the-parser", "fix@2", f"@{'a' * 64}"])
def test_a_trial_of_a_task_of_its_own_graded_no_copy(tmp_path: Path, folder: str):
    trial = read_one(tmp_path, MadeUpTrial(task_folder=folder))
    assert (trial.graded_again, trial.graded_image) == (None, None)


def test_the_job_carries_its_lock_hash_and_harbor_version(tmp_path: Path):
    folder = write_job(tmp_path, [MadeUpTrial()])
    job = read_job(folder)
    assert isinstance(job, Job)
    assert job.name == "example-job"
    assert job.lock_sha256 == hashlib.sha256((folder / "lock.json").read_bytes()).hexdigest()
    assert job.harbor_version == "0.28.0"


def test_trials_come_in_order_of_their_names(tmp_path: Path):
    names = ["c-task__ccccccc", "a-task__aaaaaaa", "b-task__bbbbbbb"]
    job = read_job(write_job(tmp_path, [MadeUpTrial(name=name) for name in names]))
    assert isinstance(job, Job)
    assert [trial.trial_name for trial in job.trials] == sorted(names)


def test_a_failed_trial_has_reward_zero(tmp_path: Path):
    trial = read_one(tmp_path, MadeUpTrial(rewards={"reward": 0}))
    assert (trial.reward, trial.lost_class) == (0, None)


def test_a_model_with_a_provider_is_read_as_harbor_was_given_it(tmp_path: Path):
    trial = read_one(tmp_path, MadeUpTrial(model_provider="example-provider"))
    assert trial.model_name == "example-provider/example-model-1"


def test_a_provider_failure_is_a_lost_try(tmp_path: Path):
    trial = read_one(tmp_path, MadeUpTrial(rewards=None, exception="ApiRateLimitError"))
    assert (trial.reward, trial.lost_class) == (None, "ApiRateLimitError")
    assert trial.exception_class == "ApiRateLimitError"


def test_a_lost_class_wins_over_a_reward_the_grader_wrote(tmp_path: Path):
    trial = read_one(tmp_path, MadeUpTrial(rewards={"reward": 1}, exception="ApiOverloadedError"))
    assert (trial.reward, trial.lost_class) == (None, "ApiOverloadedError")


@pytest.mark.parametrize("reward", [0, 1])
def test_a_crash_is_a_graded_try_with_the_grader_reward(tmp_path: Path, reward: int):
    trial = read_one(
        tmp_path, MadeUpTrial(rewards={"reward": reward}, exception="NonZeroAgentExitCodeError")
    )
    assert (trial.reward, trial.lost_class) == (reward, None)
    assert trial.exception_class == "NonZeroAgentExitCodeError"


@pytest.mark.parametrize("rewards", [None, {}, {"reward": 1}])
def test_a_grader_that_ran_out_of_time_on_the_agents_code_is_a_failed_try(
    tmp_path: Path, rewards: dict[str, float | int] | None
):
    trial = read_one(tmp_path, MadeUpTrial(rewards=rewards, exception="VerifierTimeoutError"))
    assert (trial.reward, trial.lost_class) == (0, None)
    assert trial.exception_class == "VerifierTimeoutError"


@pytest.mark.parametrize("rewards", [None, {}])
def test_a_graded_ending_whose_grader_wrote_nothing_is_a_lost_try(
    tmp_path: Path, rewards: dict[str, float | int] | None
):
    trial = read_one(tmp_path, MadeUpTrial(rewards=rewards, exception="AgentTimeoutError"))
    assert (trial.reward, trial.lost_class) == (None, GRADER_GAVE_NO_REWARD)
    assert trial.exception_class == "AgentTimeoutError"


def test_a_graded_ending_with_other_numbers_but_no_reward_is_refused(tmp_path: Path):
    trials = [MadeUpTrial(rewards={"tests_passed": 1}, exception="AgentTimeoutError")]
    assert "the grader wrote no number named 'reward'" in reasons_for(tmp_path, trials)


def test_a_crashed_grader_minus_one_is_a_lost_try(tmp_path: Path):
    trial = read_one(tmp_path, MadeUpTrial(rewards={"reward": -1}))
    assert (trial.reward, trial.lost_class) == (None, GRADER_CRASH)


@pytest.mark.parametrize(
    ("written", "counted"), [(1.0, (1, None)), (0.0, (0, None)), (-1.0, (None, GRADER_CRASH))]
)
def test_a_reward_written_as_a_float_counts_like_the_whole_number(
    tmp_path: Path, written: float, counted: tuple[int | None, str | None]
):
    trial = read_one(tmp_path, MadeUpTrial(rewards={"reward": written}))
    assert (trial.reward, trial.lost_class) == counted


def test_the_number_named_reward_decides_among_several(tmp_path: Path):
    rewards = {"tests_passed": 0.0, "reward": 1, "tests_total": 12}
    assert read_one(tmp_path, MadeUpTrial(rewards=rewards)).reward == 1


@pytest.mark.parametrize("tokens", [None, (None, 300, 50), (1000, None, 50), (1000, 300, None)])
def test_a_trial_missing_any_token_count_has_none(
    tmp_path: Path, tokens: tuple[int | None, int | None, int | None] | None
):
    assert read_one(tmp_path, MadeUpTrial(tokens=tokens)).harbor_tokens is None


@pytest.mark.parametrize("reward", [0.5, 2, -0.5, -2])
def test_a_reward_that_is_not_pass_or_fail_is_refused(tmp_path: Path, reward: float):
    reasons = reasons_for(tmp_path, [MadeUpTrial(rewards={"reward": reward})])
    assert f"reward {reward} is neither pass, fail nor a crashed grader's -1" in reasons


@pytest.mark.parametrize("rewards", [None, {}, {"tests_passed": 1}])
def test_a_trial_with_no_error_and_no_reward_is_refused(
    tmp_path: Path, rewards: dict[str, float | int] | None
):
    reasons = reasons_for(tmp_path, [MadeUpTrial(rewards=rewards)])
    assert "the grader wrote no number named 'reward'" in reasons


def test_a_class_outside_the_table_is_refused(tmp_path: Path):
    reasons = reasons_for(tmp_path, [MadeUpTrial(exception="BrandNewHarborError")])
    assert "ended with BrandNewHarborError, which the eval tool's table does not list" in reasons


def test_a_cancelled_trial_leaves_the_job_unfinished(tmp_path: Path):
    reasons = reasons_for(tmp_path, [MadeUpTrial(rewards=None, exception="CancelledError")])
    assert "ended with CancelledError, so the job has not finished" in reasons


def test_a_job_still_running_is_refused(tmp_path: Path):
    assert "the job has not finished" in reasons_for(tmp_path, [MadeUpTrial()], finished=False)


def test_a_job_with_planned_trials_missing_is_refused(tmp_path: Path):
    reasons = reasons_for(tmp_path, [MadeUpTrial()], planned=3)
    assert "3 trials were planned and 1 have a result" in reasons


def test_a_job_with_more_results_than_planned_trials_is_refused(tmp_path: Path):
    trials = [MadeUpTrial(name="a__aaaaaaa"), MadeUpTrial(name="b__bbbbbbb")]
    assert "1 trials were planned and 2 have a result" in reasons_for(tmp_path, trials, planned=1)


def test_every_reason_is_given_at_once(tmp_path: Path):
    trials = [
        MadeUpTrial(name="a__aaaaaaa", exception="BrandNewHarborError"),
        MadeUpTrial(name="b__bbbbbbb", rewards={"reward": 0.5}),
    ]
    reasons = reasons_for(tmp_path, trials, finished=False)
    assert "a__aaaaaaa: ended with BrandNewHarborError" in reasons
    assert "b__bbbbbbb: reward 0.5" in reasons
    assert "the job has not finished" in reasons


def test_a_trial_folder_without_its_lock_is_refused(tmp_path: Path):
    reasons = reasons_for(tmp_path, [MadeUpTrial(with_lock=False)])
    assert "fix-the-parser__aaaaaaa: not a Harbor trial folder" in reasons


def test_a_folder_that_is_not_a_job_is_refused(tmp_path: Path):
    refused = read_job(tmp_path)
    assert isinstance(refused, JobRefused)
    assert refused.reasons[0].startswith("not a Harbor job folder")


def test_a_folder_without_a_result_file_is_not_a_trial(tmp_path: Path):
    folder = write_job(tmp_path, [MadeUpTrial()])
    (folder / "logs").mkdir()
    job = read_job(folder)
    assert isinstance(job, Job) and len(job.trials) == 1


def test_the_table_lists_every_class_harbor_knows():
    # A Harbor upgrade that adds a class fails here, so the class gets a decision first.
    assert set(ERROR_POLICIES) <= set(COUNTED_FOR_CLASS)


@pytest.mark.parametrize("name", sorted(ERROR_POLICIES))
def test_the_table_counts_each_class_as_harbor_does_but_a_cancel_and_a_grader_timeout(name: str):
    harbor_counts_reward = ERROR_POLICIES[name].has_valid_reward
    if name == "CancelledError":
        assert COUNTED_FOR_CLASS[name] is Counted.UNFINISHED
    elif name == "VerifierTimeoutError":
        assert COUNTED_FOR_CLASS[name] is Counted.FAILED
    else:
        assert (COUNTED_FOR_CLASS[name] is Counted.GRADED) == harbor_counts_reward


def read_checks(tmp_path: Path, trials: list[MadeUpTrial]) -> tuple[CheckTry, ...]:
    """Read a check job of these trials, which must be readable."""
    tries = read_check_job(write_job(tmp_path, trials))
    assert isinstance(tries, tuple), tries
    return tries


def test_a_check_try_keeps_the_reward_and_the_task_lock_digest(tmp_path: Path):
    (only,) = read_checks(tmp_path, [MadeUpTrial(agent="nop", rewards={"reward": 0})])
    assert only == CheckTry(
        trial_name="fix-the-parser__aaaaaaa",
        task_name="fix-the-parser",
        task_digest=DIGEST,
        agent_name="nop",
        reward=0,
        error=None,
    )


@pytest.mark.parametrize("reward", [0.5, 2, -1])
def test_a_check_try_keeps_any_reward(tmp_path: Path, reward: float):
    (only,) = read_checks(tmp_path, [MadeUpTrial(rewards={"reward": reward})])
    assert (only.reward, only.error) == (reward, None)


@pytest.mark.parametrize("exception", ["ApiRateLimitError", "AgentTimeoutError", "NewError"])
def test_a_check_try_that_ended_with_any_class_keeps_the_class(tmp_path: Path, exception: str):
    (only,) = read_checks(tmp_path, [MadeUpTrial(rewards={"reward": 1}, exception=exception)])
    assert (only.reward, only.error) == (None, exception)


@pytest.mark.parametrize("rewards", [None, {}, {"tests_passed": 1}])
def test_a_check_try_whose_grader_wrote_no_reward_is_an_error(
    tmp_path: Path, rewards: dict[str, float | int] | None
):
    (only,) = read_checks(tmp_path, [MadeUpTrial(rewards=rewards)])
    assert (only.reward, only.error) == (None, GRADER_GAVE_NO_REWARD)


def test_check_tries_come_in_order_of_their_names(tmp_path: Path):
    names = ["c-task__ccccccc", "a-task__aaaaaaa", "b-task__bbbbbbb"]
    tries = read_checks(tmp_path, [MadeUpTrial(name=name) for name in names])
    assert [check.trial_name for check in tries] == sorted(names)


def test_a_cancelled_check_leaves_the_check_job_unfinished(tmp_path: Path):
    job = write_job(tmp_path, [MadeUpTrial(rewards=None, exception="CancelledError")])
    refused = read_check_job(job)
    assert isinstance(refused, JobRefused)
    assert "ended with CancelledError, so the job has not finished" in "\n".join(refused.reasons)


def test_a_check_job_with_planned_trials_missing_is_refused(tmp_path: Path):
    refused = read_check_job(write_job(tmp_path, [MadeUpTrial()], planned=2, finished=False))
    assert isinstance(refused, JobRefused)
    assert refused.reasons == (
        "the job has not finished",
        "2 trials were planned and 1 have a result",
    )


def test_a_check_trial_folder_without_its_lock_is_refused(tmp_path: Path):
    refused = read_check_job(write_job(tmp_path, [MadeUpTrial(with_lock=False)]))
    assert isinstance(refused, JobRefused)
    assert refused.reasons[0].startswith("fix-the-parser__aaaaaaa: not a Harbor trial folder")


def test_a_result_torn_inside_a_character_is_refused_not_raised(tmp_path: Path):
    job = write_job(tmp_path, [MadeUpTrial()])
    result = job / "fix-the-parser__aaaaaaa" / "result.json"
    result.write_bytes('{"task_name": "caf\u00e9'.encode()[:-1])

    assert "not a Harbor trial folder" in reasons_for_folder(job)


def reasons_for_folder(job: Path) -> str:
    """Read a job folder that must be refused, and return its reasons as one text."""
    refused = read_job(job)
    assert isinstance(refused, JobRefused), refused
    return "\n".join(refused.reasons)
