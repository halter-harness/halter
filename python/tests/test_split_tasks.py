"""Tests for the halter-split-tasks command, from made-up task folders and check jobs."""

import json
import os
import shutil
from pathlib import Path

import pytest
from test_job_folder import MadeUpTrial, write_job
from test_task_pool import harbor_digest, write_task

from halter_harness.split_tasks import main

REPO_EXPERIMENTS = Path(__file__).parents[2] / "experiments"
EXPECTED = Path(__file__).parent / "fixtures" / "split-tasks-expected.json"

# Two made-up benchmarks: one whose tasks name their repository, one with a family.
REPOSITORY_TASKS = {
    "example/parser-empty-input": "https://example.com/team/parser",
    "example/parser-unicode": "https://example.com/team/parser.git",
    "example/cli-flag": "https://example.com/team/cli",
    "example/cache-size": "https://example.com/team/cache",
    "example/log-rotation": None,
}
FAMILY_TASKS = ["shell/count-words", "shell/count-lines", "shell/sort-names", "shell/fix-git"]
FAMILIES = """
[[family]]
benchmark = "shell-bench"
name = "counting"
reason = "Both tasks read the same made-up text file."
tasks = ["shell/count-words", "shell/count-lines"]
"""


class Setup:
    """The folders a draw reads, made up under one temporary folder."""

    def __init__(self, root: Path):
        self.root = root
        self.experiments = root / "experiments"
        shutil.copytree(REPO_EXPERIMENTS / "schema", self.experiments / "schema")
        (self.experiments / "splits").mkdir()
        self.out = self.experiments / "splits" / "example-pool.json"
        self.families = root / "families.toml"
        self.families.write_text(FAMILIES)
        self.digests: dict[str, str] = {}
        for name, repository in REPOSITORY_TASKS.items():
            self._task("repository-tasks", name, repository)
        for name in FAMILY_TASKS:
            self._task("family-tasks", name, None)
        self.unexpected: dict[str, float | None] = {}
        self.errors: dict[str, str] = {}

    def _task(self, folder: str, name: str, repository: str | None) -> None:
        path = write_task(self.root / folder, name.split("/")[1], name, repository)
        self.digests[name] = harbor_digest(path)

    def write_checks(self, attempts: int = 2) -> list[Path]:
        """Write one check job per agent, each with `attempts` tries of every task."""
        jobs = []
        for agent, reward in (("nop", 0), ("oracle", 1)):
            trials = [
                MadeUpTrial(
                    name=f"{name.split('/')[1]}__{agent[0]}{attempt}aaaaa",
                    task=name,
                    agent=agent,
                    rewards={"reward": self.unexpected.get(f"{agent} {name}", reward)},
                    exception=self.errors.get(f"{agent} {name}"),
                    digest=digest,
                )
                for name, digest in self.digests.items()
                for attempt in range(attempts)
            ]
            jobs.append(write_job(self.root, trials, name=f"{agent}-checks"))
        return jobs

    def arguments(self, jobs: list[Path], seed: int = 20261216) -> list[str]:
        """The command line of a draw over both benchmarks."""
        checks = [argument for job in jobs for argument in ("--checks", str(job))]
        return [
            *("--dataset", "example-bench", "example/example-bench", "1.0"),
            str(self.root / "repository-tasks"),
            *("--dataset", "shell-bench", "example/shell-bench", "2.1"),
            str(self.root / "family-tasks"),
            *checks,
            *("--families", str(self.families), "--seed", str(seed), "--out", str(self.out)),
        ]


@pytest.fixture
def setup(tmp_path: Path) -> Setup:
    return Setup(tmp_path)


def test_a_draw_writes_the_pinned_split_file(setup: Setup, capsys: pytest.CaptureFixture[str]):
    setup.errors["oracle example/log-rotation"] = "VerifierTimeoutError"
    assert main(setup.arguments(setup.write_checks())) == 0
    if os.environ.get("HALTER_BLESS") == "1":
        EXPECTED.write_text(setup.out.read_text())
    assert setup.out.read_text() == EXPECTED.read_text()
    assert capsys.readouterr().out == (
        "example-bench: 3 dev, 1 held-out, 1 removed\nshell-bench: 2 dev, 2 held-out, 0 removed\n"
    )


def test_a_family_and_a_repository_each_stay_on_one_side(setup: Setup):
    assert main(setup.arguments(setup.write_checks())) == 0
    tasks = {task["name"]: task for task in json.loads(setup.out.read_text())["tasks"]}
    assert tasks["shell/count-words"]["split"] == tasks["shell/count-lines"]["split"]
    assert tasks["shell/count-words"]["project"] == "counting"
    assert tasks["example/parser-unicode"]["split"] == tasks["example/parser-empty-input"]["split"]


def test_the_split_file_passes_the_experiment_checker(setup: Setup):
    from halter_harness.check_experiments import check_splits, load_validators

    assert main(setup.arguments(setup.write_checks())) == 0
    validators = load_validators(setup.experiments / "schema")
    assert check_splits(setup.experiments / "splits", validators.split) == []


def test_a_split_file_is_never_written_over(setup: Setup, capsys: pytest.CaptureFixture[str]):
    setup.out.write_text("{}\n")
    assert main(setup.arguments(setup.write_checks())) == 1
    assert setup.out.read_text() == "{}\n"
    assert "already exists, and a split file is never written over" in capsys.readouterr().err


def test_one_try_of_each_check_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    assert main(setup.arguments(setup.write_checks(attempts=1))) == 1
    assert not setup.out.exists()
    assert "example/cli-flag: 1 tries of the do-nothing check, and it needs 2" in (
        capsys.readouterr().err
    )


def test_removing_more_than_a_quarter_of_a_benchmark_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
):
    setup.unexpected["nop shell/fix-git"] = 1
    setup.unexpected["nop shell/sort-names"] = 1
    assert main(setup.arguments(setup.write_checks())) == 1
    assert not setup.out.exists()
    assert "shell-bench: the checks removed 2 of 4 tasks, more than 25%" in capsys.readouterr().err


def test_a_quarter_removed_is_allowed(setup: Setup):
    setup.unexpected["nop shell/fix-git"] = 1
    assert main(setup.arguments(setup.write_checks())) == 0


def test_the_owner_can_allow_more_removals(setup: Setup):
    setup.unexpected["nop shell/fix-git"] = 1
    setup.unexpected["nop shell/sort-names"] = 1
    arguments = [*setup.arguments(setup.write_checks()), "--most-removed-percent", "50"]
    assert main(arguments) == 0


def test_a_task_changed_since_its_checks_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
):
    jobs = setup.write_checks()
    (setup.root / "family-tasks" / "fix-git" / "instruction.md").write_text("Changed.\n")
    assert main(setup.arguments(jobs)) == 1
    assert "ran shell/fix-git with different content" in capsys.readouterr().err


def test_a_family_task_outside_the_pool_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
):
    setup.families.write_text(FAMILIES.replace("shell/count-lines", "shell/count-line"))
    assert main(setup.arguments(setup.write_checks())) == 1
    assert "family 'counting' names shell/count-line of shell-bench, which is not in the pool" in (
        capsys.readouterr().err
    )


def test_a_bad_family_map_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    setup.families.write_text("[[family]\n")
    assert main(setup.arguments(setup.write_checks())) == 1
    assert "can't be read" in capsys.readouterr().err


def test_an_unfinished_check_job_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    jobs = setup.write_checks()
    shutil.rmtree(next(path for path in jobs[0].iterdir() if path.is_dir()))
    assert main(setup.arguments(jobs)) == 1
    assert "18 trials were planned and 17 have a result" in capsys.readouterr().err


def test_an_empty_tasks_folder_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    jobs = setup.write_checks()
    shutil.rmtree(setup.root / "family-tasks")
    (setup.root / "family-tasks").mkdir()
    assert main(setup.arguments(jobs)) == 1
    assert "holds no folder with a task.toml" in capsys.readouterr().err


def test_a_benchmark_named_twice_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    arguments = setup.arguments(setup.write_checks())
    arguments[arguments.index("shell-bench")] = "example-bench"
    assert main(arguments) == 1
    assert "a benchmark is named twice" in capsys.readouterr().err


def test_a_split_outside_an_experiments_folder_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
):
    arguments = setup.arguments(setup.write_checks())
    arguments[-1] = str(setup.root / "split.json")
    assert main(arguments) == 1
    assert "so it is not a splits folder" in capsys.readouterr().err


def test_a_negative_seed_breaks_the_schema(setup: Setup, capsys: pytest.CaptureFixture[str]):
    assert main(setup.arguments(setup.write_checks(), seed=-1)) == 1
    assert "seed" in capsys.readouterr().err
    assert not setup.out.exists()


def test_a_check_job_given_twice_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    jobs = setup.write_checks(attempts=1)
    assert main(setup.arguments([*jobs, jobs[0].parent / "." / jobs[0].name, jobs[1]])) == 1
    error = capsys.readouterr().err
    assert f"{jobs[0].parent / '.' / jobs[0].name}: given more than once" in error


def test_a_copied_check_job_is_refused(setup: Setup, capsys: pytest.CaptureFixture[str]):
    jobs = setup.write_checks(attempts=1)
    copy = shutil.copytree(jobs[0], setup.root / "nop-checks-copy")
    assert main(setup.arguments([*jobs, copy])) == 1
    assert "trial cli-flag__n0aaaaa is in more than one check job" in capsys.readouterr().err


def test_one_task_name_in_two_benchmarks_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
):
    write_task(setup.root / "family-tasks", "cli-flag", "example/cli-flag")
    assert main(setup.arguments(setup.write_checks())) == 1
    assert "task example/cli-flag is in both example-bench and shell-bench" in (
        capsys.readouterr().err
    )


@pytest.mark.parametrize("option", ["--dataset", "--checks", "--families", "--seed", "--out"])
def test_each_required_option_is_required(
    setup: Setup, option: str, capsys: pytest.CaptureFixture[str]
):
    arguments = setup.arguments(setup.write_checks())
    while option in arguments:
        start = arguments.index(option)
        width = 5 if option == "--dataset" else 2
        del arguments[start : start + width]
    with pytest.raises(SystemExit) as stopped:
        main(arguments)
    assert stopped.value.code == 2
    assert option in capsys.readouterr().err


def test_the_removed_share_is_compared_without_rounding(setup: Setup):
    # One task of nine removed is 11.1%: allowed at 12% and refused at 11%.
    for number in range(5):
        name = f"shell/extra-{number}"
        setup._task("family-tasks", name, None)
    setup.unexpected["nop shell/fix-git"] = 1
    jobs = setup.write_checks()
    assert main([*setup.arguments(jobs), "--most-removed-percent", "11"]) == 1
    assert not setup.out.exists()
    assert main([*setup.arguments(jobs), "--most-removed-percent", "12"]) == 0
