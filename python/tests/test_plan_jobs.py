"""Tests for the halter-plan-jobs command, on a made-up repository, split and task folders."""

import json
import shutil
import tomllib
from pathlib import Path
from typing import Any

import pytest
from harbor.models.job.config import JobConfig
from test_task_pool import harbor_digest

from halter_harness.job_files import RESUMED_CLASSES, RETRIED_CLASSES
from halter_harness.plan_jobs import Refused, main, model_host, write_job_files

REPO_EXPERIMENTS = Path(__file__).parents[2] / "experiments"
FIXTURES = Path(__file__).parent / "fixtures"
BASELINE_COMMIT = "2" * 40
CANDIDATE_COMMIT = "5" * 40

# Each made-up task with its agent time limit, its project and its split, in the split file's
# order. The order is not sorted, so a test can tell the file's order from a sorted one.
TASKS: dict[str, list[tuple[str, float | None, str, str]]] = {
    "alpha-bench": [
        ("alpha/three", 3600, "parser", "dev"),
        ("alpha/one", 10800, "parser", "dev"),
        ("alpha/five", 600, "cache", "dev"),
        ("alpha/two", 3600, "cli", "held-out"),
        ("alpha/four", 3600, "logs", "removed"),
    ],
    "beta-bench": [
        ("beta/two", 900, "shell", "dev"),
        ("beta/one", 900, "shell", "dev"),
        ("beta/three", 1800, "git", "held-out"),
    ],
}
DATASET_NAMES = {"alpha-bench": "example/alpha", "beta-bench": "example/beta"}

PROFILE = """
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "https://models.example.com:8443/v1"
api_key_env = "EXAMPLE_API_KEY"
"""

PLAN = f"""
schema_version = 2
kind = "comparison"
title = "Shorter system prompt"
hypothesis = "A made-up change for the tests."
change = "System prompt drops its second paragraph."
claim = "score"
tries_per_task = 3
sandbox = "daytona"
cost_cap_usd = 50
trial_cost_cap_usd = 1.5

[baseline]
kind = "halter"
commit = "{BASELINE_COMMIT}"
profile = "harbor/example-model.toml"

[candidate]
kind = "halter"
commit = "{CANDIDATE_COMMIT}"
profile = "harbor/example-model.toml"

[model]
id = "example-model-1"
provider = "example-provider"
snapshot = "example-model-1-2027-01-01"

[tasks]
split_file = "splits/example-pool.json"
split = "dev"
"""

GRADED_TWICE = (
    PLAN.replace('"comparison"', '"graded-twice"')
    .replace('claim = "score"\n', "")
    .replace('"daytona"', '"docker"')
    .replace("[baseline]", "[alternative]")
    .replace("[candidate]", "[addition]")
)

SECOND_PROFILE = "harbor/example-model-2.toml"

MEASUREMENT = (
    (FIXTURES / "measurement.toml").read_text()
    + f"""
[[arms]]
kind = "halter"
commit = "{BASELINE_COMMIT}"
profile = "harbor/example-model.toml"

[[arms]]
kind = "halter"
commit = "{BASELINE_COMMIT}"
profile = "{SECOND_PROFILE}"

[tasks]
split_file = "splits/example-pool.json"
split = "dev"
benchmark = "beta-bench"
"""
).replace(
    "cost_cap_usd = 0\n",
    'cost_cap_usd = 30\ntrial_cost_cap_usd = 1.5\ntries_per_task = 3\nsandbox = "docker"\n',
)

TASK_CHECKS = """
schema_version = 2
kind = "task-checks"
title = "Check the example pool's graders"
hypothesis = "A made-up check for the tests."
tries_per_check = 2
sandbox = "docker"

[[datasets]]
name = "example/alpha"
version = "1.0"

[[datasets]]
name = "example/beta"
version = "2.0"
"""


class Repository:
    """A made-up repository with a split, a profile, two builds and the task folders."""

    def __init__(self, root: Path):
        self.root = root
        self.experiments = root / "experiments"
        shutil.copytree(REPO_EXPERIMENTS / "schema", self.experiments / "schema")
        self.experiment = self.experiments / "2027-01-02-shorter-prompt"
        self.experiment.mkdir()
        self.plan = PLAN
        self.builds = root / "builds"
        for commit in (BASELINE_COMMIT, CANDIDATE_COMMIT):
            (self.builds / commit).mkdir(parents=True)
            (self.builds / commit / "halter-linux-x86_64").write_text("made-up build")
        self.profile = root / "harbor" / "example-model.toml"
        self.profile.parent.mkdir()
        self.profile.write_text(PROFILE)
        self.task_folders = {benchmark: root / "tasks" / benchmark for benchmark in TASKS}
        self.split = self._split()
        self.out = root / "job-files" / self.experiment.name

    def _split(self) -> dict[str, Any]:
        tasks = []
        for benchmark, rows in TASKS.items():
            for name, limit, project, split in rows:
                folder = write_task(self.task_folders[benchmark], name, limit)
                task = {
                    "benchmark": benchmark,
                    "name": name,
                    "digest": harbor_digest(folder),
                    "project": project,
                    "split": split,
                    "checks": {"nop": [{"reward": 0}], "oracle": [{"reward": 1}]},
                }
                if split == "removed":
                    task["removed_because"] = "made-up reason"
                tasks.append(task)
        datasets = [
            {
                "benchmark": benchmark,
                "name": DATASET_NAMES[benchmark],
                "version": "1.0",
                "content_digest": "sha256:" + "0" * 64,
            }
            for benchmark in TASKS
        ]
        return {"schema_version": 1, "seed": 7, "datasets": datasets, "tasks": tasks}

    def write(self, builds: bool = True) -> list[Any]:
        """Write the inputs, then the job files."""
        (self.experiment / "plan.toml").write_text(self.plan)
        (self.experiments / "splits").mkdir(exist_ok=True)
        (self.experiments / "splits" / "example-pool.json").write_text(json.dumps(self.split))
        return write_job_files(
            experiment=self.experiment,
            task_folders=self.task_folders,
            builds=self.builds if builds else None,
            out=None,
        )

    def job(self, benchmark: str) -> dict[str, Any]:
        """The job file written for a benchmark."""
        path = self.out / f"{self.experiment.name}-{benchmark}.json"
        return json.loads(path.read_text())

    def refusal(self) -> str:
        """Why the job files can't be written, after checking that none were."""
        with pytest.raises(Refused) as refused:
            self.write()
        assert not self.out.exists()
        return str(refused.value)


PATCH = 'artifacts = ["/logs/artifacts/model.patch"]\n'


def write_task(tasks_folder: Path, name: str, limit: float | None, artifacts: str = PATCH) -> Path:
    """Write a task folder whose task.toml names its agent time limit, if it has one."""
    task = tasks_folder / name.split("/")[1]
    task.mkdir(parents=True)
    agent = f"\n[agent]\ntimeout_sec = {limit}\n" if limit is not None else ""
    (task / "task.toml").write_text(f'{artifacts}[task]\nname = "{name}"\n{agent}')
    (task / "instruction.md").write_text("Make the made-up parser accept empty input.\n")
    return task


@pytest.fixture
def repository(tmp_path: Path) -> Repository:
    return Repository(tmp_path)


def test_a_comparison_gets_one_job_per_benchmark_that_harbor_accepts(repository: Repository):
    written = repository.write()

    assert [job.path.name for job in written] == [
        "2027-01-02-shorter-prompt-alpha-bench.json",
        "2027-01-02-shorter-prompt-beta-bench.json",
    ]
    for job in written:
        document = json.loads(job.path.read_text())
        assert document["schema_version"] == 2
        config = JobConfig.model_validate(document)
        assert config.n_samples == 3
        assert config.n_concurrent_trials == 16
        assert config.environment.type is not None
        assert config.environment.type.value == "daytona"
        assert config.jobs_dir == repository.root / "jobs"


def test_a_job_holds_the_splits_tasks_in_the_files_order(repository: Repository):
    repository.write()

    alpha = repository.job("alpha-bench")["datasets"]
    assert alpha == [
        {
            "name": "example/alpha",
            "version": "1.0",
            "task_names": ["alpha/three", "alpha/one", "alpha/five"],
        }
    ]
    assert repository.job("beta-bench")["datasets"][0]["task_names"] == ["beta/two", "beta/one"]


def test_both_arms_run_under_their_names_with_their_builds_and_caps(repository: Repository):
    repository.write()

    agents = repository.job("alpha-bench")["agents"]
    assert agents == [
        {
            "import_path": f"halter_harness.harbor_agent:{form}",
            "kwargs": {
                "binaries": str(repository.builds / commit),
                "profile": str(repository.profile),
                # The longest limit in the job is 10,800 seconds, and the cap sits 600 above.
                "max_seconds": 11400,
                "max_cost_usd": 1.5,
            },
            "extra_allowed_hosts": ["models.example.com"],
        }
        for form, commit in (
            ("HalterBaseline", BASELINE_COMMIT),
            ("HalterCandidate", CANDIDATE_COMMIT),
        )
    ]


def test_tries_graded_twice_save_their_work_under_each_arms_name(repository: Repository):
    repository.plan = GRADED_TWICE
    repository.write()

    job = repository.job("beta-bench")
    assert (job["n_samples"], job["n_concurrent_trials"]) == (3, 12)
    assert job["datasets"][0]["task_names"] == ["beta/two", "beta/one"]
    arms = {agent["import_path"].split(":")[1]: agent for agent in job["agents"]}
    assert set(arms) == {"HalterBaseline", "HalterCandidate"}
    for form, commit in (
        ("HalterBaseline", BASELINE_COMMIT),
        ("HalterCandidate", CANDIDATE_COMMIT),
    ):
        assert arms[form]["kwargs"] == {
            "binaries": str(repository.builds / commit),
            "profile": str(repository.profile),
            "max_seconds": 1500,
            "max_cost_usd": 1.5,
            "save_first_done": "patch",
        }
    assert job["environment"]["kwargs"] == {"auto_mounting": True}


NO_PATCH = ["", 'artifacts = ["/app/report.txt"]\n']


def grade_in_the_container(repository: Repository, artifacts: str, *names: str) -> None:
    """Make tasks of alpha-bench ones whose grader is given no patch."""
    for name in names:
        shutil.rmtree(alpha_folder(repository, name))
        write_task(repository.task_folders["alpha-bench"], name, 900.0, artifacts)
        write_digest(repository, name)


def alpha_folder(repository: Repository, name: str) -> Path:
    return repository.task_folders["alpha-bench"] / name.split("/")[1]


def write_digest(repository: Repository, name: str) -> None:
    """Give the split file the digest that a task's folder has now."""
    for task in repository.split["tasks"]:
        if task["name"] == name:
            task["digest"] = harbor_digest(alpha_folder(repository, name))


ALPHA_DEV = ["alpha/three", "alpha/one", "alpha/five"]


@pytest.mark.parametrize("artifacts", NO_PATCH)
def test_tasks_graded_in_their_container_have_it_copied(repository: Repository, artifacts: str):
    repository.plan = GRADED_TWICE
    grade_in_the_container(repository, artifacts, *ALPHA_DEV)
    repository.write()

    kept = {
        bench: [agent["kwargs"]["save_first_done"] for agent in repository.job(bench)["agents"]]
        for bench in ("alpha-bench", "beta-bench")
    }
    assert kept == {"alpha-bench": ["container"] * 2, "beta-bench": ["patch"] * 2}


def test_a_benchmark_with_tasks_graded_in_both_ways_can_not_be_graded_twice(
    repository: Repository,
):
    repository.plan = GRADED_TWICE
    grade_in_the_container(repository, "", ALPHA_DEV[0])

    assert "alpha-bench: its tries can't be graded twice" in repository.refusal()


def test_a_task_of_several_containers_can_not_be_graded_twice(repository: Repository):
    repository.plan = GRADED_TWICE
    grade_in_the_container(repository, "", *ALPHA_DEV)
    for name in ALPHA_DEV:
        folder = alpha_folder(repository, name) / "environment"
        folder.mkdir()
        (folder / "docker-compose.yaml").write_text("services: {}\n")
        write_digest(repository, name)

    assert "alpha-bench: its tries can't be graded twice" in repository.refusal()


@pytest.mark.parametrize(
    ("artifacts", "verifier", "in_environment"),
    [
        ('artifacts = ["/logs/artifacts/report.txt"]\n', "", ""),
        ("", '\n[verifier]\nenvironment_mode = "separate"\n', "Dockerfile"),
        ("", "", "main.py"),
    ],
    ids=["work in a shared folder", "grader elsewhere", "files written in at the start"],
)
def test_a_task_whose_copy_would_not_hold_its_work_can_not_be_graded_twice(
    repository: Repository, artifacts: str, verifier: str, in_environment: str
):
    repository.plan = GRADED_TWICE
    grade_in_the_container(repository, artifacts, *ALPHA_DEV)
    for name in ALPHA_DEV:
        folder = alpha_folder(repository, name)
        with (folder / "task.toml").open("a") as file:
            file.write(verifier)
        if in_environment:
            (folder / "environment").mkdir()
            (folder / "environment" / in_environment).write_text("FROM scratch\n")
        write_digest(repository, name)

    assert "alpha-bench: its tries can't be graded twice" in repository.refusal()


def test_only_a_run_graded_twice_has_its_jobs_graded_again(
    repository: Repository, capsys: pytest.CaptureFixture[str]
):
    def printed() -> str:
        repository.write()
        folders = [["--tasks", name, str(path)] for name, path in repository.task_folders.items()]
        options = [word for words in folders for word in words]
        assert main([str(repository.experiment), "--builds", str(repository.builds), *options]) == 0
        return capsys.readouterr().out

    assert "grade:" not in printed()
    repository.plan = GRADED_TWICE
    job = repository.root / "jobs" / "2027-01-02-shorter-prompt-alpha-bench"
    tasks = repository.task_folders["alpha-bench"]
    assert f"  grade:  halter-second-grades {job} --tasks {tasks}\n" in printed()


def test_an_addition_runs_alone_when_the_alternative_has_a_result(repository: Repository):
    without = (
        GRADED_TWICE.split("[alternative]")[0] + GRADED_TWICE[GRADED_TWICE.index("[addition]") :]
    )
    named = 'alternative_result = "2027-01-01-finish-check"\n'
    repository.plan = without.replace("tries_per_task", named + "tries_per_task")
    repository.write()

    (agent,) = repository.job("alpha-bench")["agents"]
    assert agent["import_path"].endswith(":HalterCandidate")


def test_a_run_graded_twice_needs_one_alternative_and_not_two(repository: Repository):
    named = 'alternative_result = "2027-01-01-finish-check"\n'
    repository.plan = GRADED_TWICE.replace("tries_per_task", named + "tries_per_task")
    assert "plan.toml" in repository.refusal()

    repository.plan = GRADED_TWICE.replace("[alternative]", "[other]")
    assert "plan.toml" in repository.refusal()


def test_a_missing_build_of_the_alternative_refuses_a_run_graded_twice(repository: Repository):
    shutil.rmtree(repository.builds / BASELINE_COMMIT)
    repository.plan = GRADED_TWICE

    assert "alternative: " in repository.refusal()


def test_each_job_sets_its_cap_from_its_own_tasks(repository: Repository):
    repository.write()

    beta = repository.job("beta-bench")["agents"][0]["kwargs"]
    assert beta["max_seconds"] == 1500


def test_a_cap_above_a_limit_with_a_fraction_is_rounded_up(repository: Repository):
    folder = repository.task_folders["beta-bench"] / "two"
    shutil.rmtree(folder)
    write_task(repository.task_folders["beta-bench"], "beta/two", 900.5)
    for task in repository.split["tasks"]:
        if task["name"] == "beta/two":
            task["digest"] = harbor_digest(folder)

    repository.write()

    assert repository.job("beta-bench")["agents"][0]["kwargs"]["max_seconds"] == 1501


def test_only_lost_classes_harbor_retries_are_named_for_a_retry(repository: Repository):
    repository.write()

    retry = repository.job("alpha-bench")["retry"]
    assert retry["max_retries"] == 2
    assert retry["include_exceptions"] == list(RETRIED_CLASSES)
    assert {"ApiRateLimitError", "NetworkConnectionError", "SandboxBuildFailedError"} <= set(
        RETRIED_CLASSES
    )
    for never_retried in (
        "AgentAuthenticationError",
        "ModelNotFoundError",
        "VerifierTimeoutError",
        "NonZeroAgentExitCodeError",
        "CancelledError",
    ):
        assert never_retried not in RETRIED_CLASSES


def test_the_run_and_the_resume_pass_no_plugin(repository: Repository):
    written = repository.write()

    job = written[0]
    assert job.run == ["harbor", "run", "--config", str(job.path)]
    job_folder = repository.root / "jobs" / "2027-01-02-shorter-prompt-alpha-bench"
    assert job.resume[:5] == ["harbor", "job", "resume", "--job-path", str(job_folder)]
    named = job.resume[6::2]
    assert job.resume[5::2] == ["--filter-error-type"] * len(named)
    assert named == list(RESUMED_CLASSES)


def test_every_lost_and_cancelled_class_is_resumed_and_no_graded_or_failed_one():
    resumed = {"AgentAuthenticationError", "RewardFileNotFoundError", "ApiRateLimitError"}
    # Naming any class replaces Harbor's default, which is to run cancelled trials again.
    assert resumed | {"CancelledError"} <= set(RESUMED_CLASSES)
    for kept in (
        "NonZeroAgentExitCodeError",
        "AgentTimeoutError",
        "ContextWindowExceededError",
        "VerifierTimeoutError",
    ):
        assert kept not in RESUMED_CLASSES


def test_a_pilot_runs_the_first_tasks_of_each_benchmark(repository: Repository):
    repository.plan = repository.plan.replace(
        'split = "dev"', 'split = "dev"\ntasks_per_benchmark = 2'
    )

    repository.write()

    alpha = repository.job("alpha-bench")
    assert alpha["datasets"][0]["task_names"] == ["alpha/three", "alpha/one"]
    assert repository.job("beta-bench")["datasets"][0]["task_names"] == ["beta/two", "beta/one"]


def test_a_pilot_asking_for_more_tasks_than_the_split_holds_is_refused(repository: Repository):
    repository.plan = repository.plan.replace(
        'split = "dev"', 'split = "dev"\ntasks_per_benchmark = 3'
    )

    assert "beta-bench has 2 dev tasks" in repository.refusal()


def test_every_benchmark_short_of_tasks_is_named(repository: Repository):
    repository.plan = repository.plan.replace(
        'split = "dev"', 'split = "dev"\ntasks_per_benchmark = 4'
    )

    refusal = repository.refusal()

    assert "alpha-bench has 3 dev tasks" in refusal
    assert "beta-bench has 2 dev tasks" in refusal


def test_a_held_out_plan_gets_the_held_out_tasks(repository: Repository):
    repository.plan = repository.plan.replace('split = "dev"', 'split = "held-out"')

    repository.write()

    assert repository.job("alpha-bench")["datasets"][0]["task_names"] == ["alpha/two"]
    assert repository.job("beta-bench")["datasets"][0]["task_names"] == ["beta/three"]


def test_a_benchmark_with_no_task_in_the_split_is_refused(repository: Repository):
    for task in repository.split["tasks"]:
        if task["name"] == "beta/three":
            task["split"], task["removed_because"] = "removed", "made-up reason"
    repository.plan = repository.plan.replace('split = "dev"', 'split = "held-out"')

    assert "beta-bench has 0 held-out tasks" in repository.refusal()


def test_a_task_name_harbor_would_read_as_a_pattern_is_refused(repository: Repository):
    repository.split["tasks"][2]["name"] = "alpha/fi[v]e"

    assert "task name 'alpha/fi[v]e' reads as a pattern" in repository.refusal()


def test_pattern_names_in_every_benchmark_are_named(repository: Repository):
    repository.split["tasks"][2]["name"] = "alpha/fi*e"
    repository.split["tasks"][5]["name"] = "beta/t?o"

    refusal = repository.refusal()

    assert "'alpha/fi*e'" in refusal
    assert "'beta/t?o'" in refusal


def test_a_missing_plan_is_refused(repository: Repository):
    repository.write()
    (repository.experiment / "plan.toml").unlink()

    with pytest.raises(Refused, match="plan.toml: can't be read"):
        write_job_files(repository.experiment, repository.task_folders, repository.builds, None)


def test_a_plan_that_is_not_toml_is_refused(repository: Repository):
    repository.plan = "kind = "

    assert "plan.toml: can't be read" in repository.refusal()


def test_a_measurement_plan_is_refused_as_having_no_jobs(repository: Repository):
    repository.plan = (FIXTURES / "measurement.toml").read_text()

    assert "the measurement names no arms" in repository.refusal()


def measure(repository: Repository) -> Path:
    """Give the repository a measurement of two arms, and return the second arm's profile."""
    repository.plan = MEASUREMENT
    profile = repository.root / SECOND_PROFILE
    profile.write_text(
        PROFILE.replace("example-model-1", "example-model-2").replace(
            "models.example.com:8443", "inference.example.org"
        )
    )
    return profile


def test_a_measurement_runs_every_arm_in_one_job_on_its_one_benchmark(repository: Repository):
    second = measure(repository)
    # Nothing of the other benchmark is needed.
    del repository.task_folders["alpha-bench"]

    written = repository.write()

    assert [job.path.name for job in written] == [f"{repository.experiment.name}-beta-bench.json"]
    assert written[0].grade is None
    job = repository.job("beta-bench")
    assert job["n_samples"] == 3
    assert job["n_concurrent_trials"] == 12
    assert job["datasets"] == [
        {"name": "example/beta", "version": "1.0", "task_names": ["beta/two", "beta/one"]}
    ]
    assert job["agents"] == [
        {
            "import_path": "halter_harness.harbor_agent:HalterAgent",
            "kwargs": {
                "binaries": str(repository.builds / BASELINE_COMMIT),
                "profile": str(profile),
                "max_seconds": 1500,
                "max_cost_usd": 1.5,
            },
            "extra_allowed_hosts": [host],
        }
        for profile, host in (
            (repository.profile, "models.example.com"),
            (second, "inference.example.org"),
        )
    ]


def test_a_measurement_of_the_first_benchmark_runs_no_later_one(repository: Repository):
    measure(repository)
    repository.plan = repository.plan.replace('"beta-bench"', '"alpha-bench"')
    del repository.task_folders["beta-bench"]

    (job,) = repository.write()

    assert job.path.name == f"{repository.experiment.name}-alpha-bench.json"


def test_a_measurement_may_run_the_first_tasks_of_its_benchmark(repository: Repository):
    measure(repository)
    repository.plan += "tasks_per_benchmark = 1\n"

    repository.write()

    assert repository.job("beta-bench")["datasets"][0]["task_names"] == ["beta/two"]


def test_two_arms_of_a_measurement_with_one_profile_are_refused(repository: Repository):
    measure(repository)
    repository.plan = repository.plan.replace(SECOND_PROFILE, "harbor/example-model.toml")

    assert "two arms run the profile harbor/example-model.toml" in repository.refusal()


def test_a_measurement_on_a_benchmark_the_split_lacks_is_refused(repository: Repository):
    measure(repository)
    repository.plan = repository.plan.replace('"beta-bench"', '"gamma-bench"')

    assert "holds no benchmark named 'gamma-bench'" in repository.refusal()


def test_every_problem_of_a_measurements_arms_is_named(repository: Repository):
    measure(repository).unlink()
    repository.profile.unlink()

    refusal = repository.refusal()
    assert "harbor/example-model.toml: profile" in refusal
    assert f"{SECOND_PROFILE}: profile" in refusal


def test_a_plan_naming_a_missing_split_is_refused(repository: Repository):
    repository.plan = repository.plan.replace("example-pool.json", "other-pool.json")

    assert "other-pool.json: the plan's split file can't be read" in repository.refusal()


def test_a_split_file_that_breaks_its_rules_is_refused(repository: Repository):
    repository.split["tasks"][0]["project"] = "cli"

    assert "project alpha-bench/cli has tasks in both splits" in repository.refusal()


def test_a_task_changed_after_the_split_was_drawn_is_refused(repository: Repository):
    instruction = repository.task_folders["alpha-bench"] / "one" / "instruction.md"
    instruction.write_text("A changed made-up instruction.\n")

    assert "alpha/one differs from the version the job names" in repository.refusal()


@pytest.mark.parametrize("digit", ["0", "f"])
def test_a_digest_on_either_side_of_the_tasks_is_refused(repository: Repository, digit: str):
    repository.split["tasks"][1]["digest"] = "sha256:" + digit * 64

    assert "alpha/one differs from the version the job names" in repository.refusal()


def test_a_task_missing_from_its_folder_is_refused(repository: Repository):
    shutil.rmtree(repository.task_folders["beta-bench"] / "one")

    assert "holds no folder for beta/one" in repository.refusal()


def test_a_task_with_no_time_limit_is_refused(repository: Repository):
    folder = repository.task_folders["alpha-bench"] / "five"
    shutil.rmtree(folder)
    write_task(repository.task_folders["alpha-bench"], "alpha/five", None)
    for task in repository.split["tasks"]:
        if task["name"] == "alpha/five":
            task["digest"] = harbor_digest(folder)

    assert "alpha/five names no agent time limit" in repository.refusal()


def test_a_benchmark_without_its_task_folder_is_refused(repository: Repository):
    del repository.task_folders["beta-bench"]

    assert "add --tasks beta-bench DIR" in repository.refusal()


def test_a_missing_build_is_refused(repository: Repository):
    shutil.rmtree(repository.builds / CANDIDATE_COMMIT)

    assert f"candidate: {repository.builds / CANDIDATE_COMMIT} holds no" in repository.refusal()


def test_a_halter_arm_without_the_builds_folder_is_refused(repository: Repository):
    with pytest.raises(Refused, match="baseline: a Halter arm needs --builds"):
        repository.write(builds=False)


def test_a_profile_for_another_model_is_refused(repository: Repository):
    repository.profile.write_text(PROFILE.replace("example-model-1", "example-model-2"))

    assert "names another model than 'example-model-1'" in repository.refusal()


def with_candidate_model(repository: Repository) -> Path:
    """Give the plan's candidate its own model on another host, and write the profile for it."""
    repository.plan = repository.plan.replace(
        '[candidate]\nkind = "halter"\ncommit = "' + CANDIDATE_COMMIT + '"\n'
        'profile = "harbor/example-model.toml"\n',
        '[candidate]\nkind = "halter"\ncommit = "' + CANDIDATE_COMMIT + '"\n'
        'profile = "harbor/example-model-elsewhere.toml"\n\n'
        '[candidate.model]\nid = "example-org/example-model-1-0101"\n'
        'provider = "example-host"\nsnapshot = "example-model-1-2027-01-01"\n',
    )
    profile = repository.profile.with_name("example-model-elsewhere.toml")
    profile.write_text(
        PROFILE.replace(
            'id = "example-model-1"', 'id = "example-org/example-model-1-0101"'
        ).replace("models.example.com:8443", "inference.example.org")
    )
    return profile


def test_a_candidate_may_run_its_own_model_on_its_own_host(repository: Repository):
    candidate_profile = with_candidate_model(repository)

    repository.write()

    baseline, candidate = repository.job("alpha-bench")["agents"]
    assert baseline["kwargs"]["profile"] == str(repository.profile)
    assert baseline["extra_allowed_hosts"] == ["models.example.com"]
    assert candidate["kwargs"]["profile"] == str(candidate_profile)
    assert candidate["extra_allowed_hosts"] == ["inference.example.org"]


def test_a_candidate_profile_naming_the_plans_model_instead_of_its_own_is_refused(
    repository: Repository,
):
    with_candidate_model(repository).write_text(PROFILE)

    refusal = repository.refusal()
    assert "candidate: profile" in refusal
    assert "names another model than 'example-org/example-model-1-0101'" in refusal


def test_a_halter_baseline_may_not_name_its_own_model(repository: Repository):
    repository.plan = repository.plan.replace(
        'profile = "harbor/example-model.toml"\n',
        'profile = "harbor/example-model.toml"\n'
        'model = {id = "other", provider = "x", snapshot = "y"}\n',
        1,
    )

    refusal = repository.refusal()
    assert "plan.toml: baseline: " in refusal
    assert "should not be valid under {'required': ['model']}" in refusal


def test_a_missing_profile_is_refused(repository: Repository):
    repository.profile.unlink()

    assert "baseline: profile" in repository.refusal()


def test_the_models_host_comes_from_the_profile():
    assert model_host({"model": {"base_url": "https://api.example.com/v1"}}) == "api.example.com"
    # Read from a file, as a profile is, so the provider is not the same string object.
    anthropic = tomllib.loads('[model]\nprovider = "anthro' + 'pic"\n')
    assert model_host(anthropic) == "api.anthropic.com"
    assert model_host({"model": {"provider": "openai-responses"}}) == "api.openai.com"
    assert model_host({"model": {"provider": "openai-compatible"}}) is None


def test_a_profile_naming_no_host_is_refused(repository: Repository):
    repository.profile.write_text(
        PROFILE.replace('base_url = "https://models.example.com:8443/v1"', "")
    )

    assert "names no host for its model" in repository.refusal()


REFERENCE = """
[baseline]
kind = "reference"
agent = "mini-swe-agent"
version = "9.9.9"
model = "example-provider/example-model-1"
"""


def test_a_reference_arm_runs_as_harbors_own_agent(repository: Repository):
    repository.plan = repository.plan.replace(
        f'[baseline]\nkind = "halter"\ncommit = "{BASELINE_COMMIT}"\n'
        'profile = "harbor/example-model.toml"\n',
        REFERENCE,
    )

    repository.write()

    baseline, candidate = repository.job("alpha-bench")["agents"]
    assert baseline == {
        "name": "mini-swe-agent",
        "model_name": "example-provider/example-model-1",
        "kwargs": {"version": "9.9.9"},
    }
    assert candidate["import_path"] == "halter_harness.harbor_agent:HalterCandidate"


@pytest.mark.parametrize(
    ("first", "second"), [("mini-swe-agent", "terminus-2"), ("terminus-2", "mini-swe-agent")]
)
def test_two_different_reference_harnesses_are_both_run(
    repository: Repository, first: str, second: str
):
    halter_arm = 'kind = "halter"\ncommit = "{}"\nprofile = "harbor/example-model.toml"\n'
    reference = REFERENCE.split("\n", 2)[2]
    repository.plan = repository.plan.replace(
        halter_arm.format(BASELINE_COMMIT), reference.replace("mini-swe-agent", first)
    )
    repository.plan = repository.plan.replace(
        halter_arm.format(CANDIDATE_COMMIT), reference.replace("mini-swe-agent", second)
    )

    repository.write()

    agents = repository.job("alpha-bench")["agents"]
    assert [agent["name"] for agent in agents] == [first, second]


def test_a_reference_arm_may_name_the_plans_model_alone(repository: Repository):
    repository.plan = repository.plan.replace(
        f'[baseline]\nkind = "halter"\ncommit = "{BASELINE_COMMIT}"\n'
        'profile = "harbor/example-model.toml"\n',
        REFERENCE.replace("example-provider/example-model-1", "example-model-1"),
    )

    repository.write()

    assert repository.job("alpha-bench")["agents"][0]["model_name"] == "example-model-1"


def test_a_reference_harness_harbor_lacks_is_refused(repository: Repository):
    repository.plan = repository.plan.replace(
        f'[baseline]\nkind = "halter"\ncommit = "{BASELINE_COMMIT}"\n'
        'profile = "harbor/example-model.toml"\n',
        REFERENCE.replace("mini-swe-agent", "made-up-agent"),
    )

    assert "Harbor has no agent named 'made-up-agent'" in repository.refusal()


def test_one_reference_harness_as_both_arms_is_refused_whatever_its_version(
    repository: Repository,
):
    halter_arm = 'kind = "halter"\ncommit = "{}"\nprofile = "harbor/example-model.toml"\n'
    reference = REFERENCE.split("\n", 2)[2]
    repository.plan = repository.plan.replace(halter_arm.format(BASELINE_COMMIT), reference)
    repository.plan = repository.plan.replace(
        halter_arm.format(CANDIDATE_COMMIT), reference.replace("9.9.9", "10.0.0")
    )

    assert "the same reference harness" in repository.refusal()


@pytest.mark.parametrize(
    "model", ["example-provider/example-model-10", "another-provider/another-model"]
)
def test_a_reference_arm_on_another_model_is_refused(repository: Repository, model: str):
    repository.plan = repository.plan.replace(
        f'[baseline]\nkind = "halter"\ncommit = "{BASELINE_COMMIT}"\n'
        'profile = "harbor/example-model.toml"\n',
        REFERENCE.replace("example-provider/example-model-1", model),
    )

    assert "is not the plan's 'example-model-1'" in repository.refusal()


def test_two_jobs_with_one_name_are_refused(repository: Repository):
    repository.plan = TASK_CHECKS.replace(
        'version = "2.0"',
        'version = "2.0"\n\n[[datasets]]\nname = "example/alpha"\nversion = "2.0"',
    )

    assert "two jobs of the plan would both be named" in repository.refusal()


def test_a_job_file_that_cant_be_written_is_refused(repository: Repository):
    repository.out.parent.mkdir()
    repository.out.write_text("a file where the folder should be")

    with pytest.raises(Refused, match="a job file can't be written"):
        repository.write()


def test_a_broken_task_the_plan_does_not_run_is_left_alone(repository: Repository):
    broken = repository.task_folders["alpha-bench"] / "broken"
    broken.mkdir()
    (broken / "task.toml").write_text("not [ toml")
    unknown = repository.task_folders["alpha-bench"] / "unknown"
    unknown.mkdir()
    # Harbor can't load a task with no instruction.
    (unknown / "task.toml").write_text('[task]\nname = "alpha/unknown"\n')

    repository.write()

    assert repository.job("alpha-bench")["agents"][0]["kwargs"]["max_seconds"] == 11400


def test_a_planned_task_harbor_cant_load_is_refused(repository: Repository):
    (repository.task_folders["alpha-bench"] / "one" / "instruction.md").unlink()

    (repository.task_folders["alpha-bench"] / "three" / "instruction.md").unlink()

    refusal = repository.refusal()

    assert "Harbor can't load alpha/one" in refusal
    assert "Harbor can't load alpha/three" in refusal


@pytest.mark.parametrize("version", ["1", "3"])
def test_a_plan_of_another_version_is_refused(repository: Repository, version: str):
    repository.plan = repository.plan.replace("schema_version = 2", f"schema_version = {version}")

    assert "job files need a version 2 plan" in repository.refusal()


def test_a_plan_that_breaks_its_schema_is_refused(repository: Repository):
    repository.plan = repository.plan.replace("tries_per_task = 3", "tries_per_task = 0")

    assert "tries_per_task" in repository.refusal()


def test_job_files_left_from_an_earlier_write_are_written_over(repository: Repository):
    repository.write()
    repository.plan = repository.plan.replace("tries_per_task = 3", "tries_per_task = 1")

    repository.write()

    assert repository.job("alpha-bench")["n_samples"] == 1


def test_a_task_check_plan_gets_one_job_per_dataset_with_the_check_agents(
    repository: Repository,
):
    repository.plan = TASK_CHECKS

    written = repository.write()

    assert [job.path.name for job in written] == [
        "2027-01-02-shorter-prompt-example-alpha.json",
        "2027-01-02-shorter-prompt-example-beta.json",
    ]
    job = json.loads(written[1].path.read_text())
    JobConfig.model_validate(job)
    assert job["agents"] == [{"name": "nop"}, {"name": "oracle"}]
    assert job["datasets"] == [{"name": "example/beta", "version": "2.0"}]
    assert job["n_samples"] == 2
    assert job["n_concurrent_trials"] == 12
    assert job["environment"] == {"type": "docker", "delete": True}
    assert "--plugin" not in written[1].run
    assert "--plugin" not in written[1].resume


def test_a_comparison_can_run_its_sandboxes_on_modal(repository: Repository):
    repository.plan = repository.plan.replace('sandbox = "daytona"', 'sandbox = "modal"')

    written = repository.write()

    config = JobConfig.model_validate(json.loads(written[0].path.read_text()))
    assert config.environment.type is not None
    assert config.environment.type.value == "modal"
    assert config.n_concurrent_trials == 16


def test_a_task_check_plan_can_run_its_sandboxes_on_modal(repository: Repository):
    repository.plan = TASK_CHECKS.replace('sandbox = "docker"', 'sandbox = "modal"')

    written = repository.write()

    job = json.loads(written[0].path.read_text())
    JobConfig.model_validate(job)
    assert job["environment"] == {"type": "modal", "delete": True}
    assert job["n_concurrent_trials"] == 16


def test_the_command_prints_each_file_with_its_commands(
    repository: Repository, capsys: pytest.CaptureFixture[str]
):
    repository.write()

    status = main(
        [
            str(repository.experiment),
            "--tasks",
            "alpha-bench",
            str(repository.task_folders["alpha-bench"]),
            "--tasks",
            "beta-bench",
            str(repository.task_folders["beta-bench"]),
            "--builds",
            str(repository.builds),
        ]
    )

    printed = capsys.readouterr().out
    assert status == 0
    assert printed.count("  run:    harbor run --config ") == 2
    assert printed.count("  resume: harbor job resume --job-path ") == 2


def test_the_command_says_why_it_wrote_nothing(
    repository: Repository, capsys: pytest.CaptureFixture[str]
):
    repository.write()

    status = main([str(repository.experiment)])

    assert status == 1
    assert "no job files written:\n" in capsys.readouterr().err
