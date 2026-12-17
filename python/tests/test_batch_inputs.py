"""Tests for what a batch server must build and download before it plans an experiment."""

import json
from pathlib import Path

import pytest

from halter_harness.batch_inputs import Refused, batch_inputs, main

COMMIT_A = "a" * 40
COMMIT_B = "b" * 40

DATASETS = [
    {"benchmark": "made-up-bench", "name": "example-org/made-up-bench-1-0", "version": "3"},
    {"benchmark": "other-bench", "name": "example-org/other-bench", "version": "1.2"},
]


def write_experiment(root: Path, plan: str, datasets: list[dict[str, str]] | None = None) -> Path:
    experiments = root / "experiments"
    (experiments / "splits").mkdir(parents=True)
    (experiments / "splits" / "pool.json").write_text(
        json.dumps({"datasets": DATASETS if datasets is None else datasets})
    )
    folder = experiments / "2027-01-02-example"
    folder.mkdir()
    (folder / "plan.toml").write_text(plan)
    return folder


def comparison(baseline: str, candidate: str) -> str:
    return f"""
kind = "comparison"
[baseline]
{baseline}
[candidate]
{candidate}
[tasks]
split_file = "splits/pool.json"
split = "dev"
"""


def halter(commit: str) -> str:
    return f'kind = "halter"\ncommit = "{commit}"\nprofile = "harbor/example.toml"'


REFERENCE = 'kind = "reference"\nagent = "mini-swe-agent"\nversion = "1.0"\nmodel = "x/y"'


def test_a_comparison_needs_each_halter_build_once_and_every_dataset(tmp_path: Path):
    experiment = write_experiment(tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A)))

    assert batch_inputs(experiment) == [
        f"build {COMMIT_A}",
        "dataset made-up-bench example-org/made-up-bench-1-0 3",
        "dataset other-bench example-org/other-bench 1.2",
    ]


def test_two_commits_are_both_built_and_a_reference_arm_needs_no_build(tmp_path: Path):
    two = write_experiment(tmp_path / "two", comparison(halter(COMMIT_A), halter(COMMIT_B)))
    reference = write_experiment(tmp_path / "ref", comparison(REFERENCE, halter(COMMIT_B)))

    assert batch_inputs(two)[:2] == [f"build {COMMIT_A}", f"build {COMMIT_B}"]
    assert [line for line in batch_inputs(reference) if line.startswith("build")] == [
        f"build {COMMIT_B}"
    ]


def test_task_checks_need_nothing_fetched(tmp_path: Path):
    experiment = write_experiment(tmp_path, 'kind = "task-checks"\n')

    assert batch_inputs(experiment) == []


@pytest.mark.parametrize(
    "commit", ["main", "A" * 40, "a" * 39, f"{'a' * 40} ; rm -rf /", f"{'a' * 40}\\nbuild x"]
)
def test_a_commit_that_is_not_a_full_id_is_refused(tmp_path: Path, commit: str):
    experiment = write_experiment(tmp_path, comparison(halter(commit), halter(COMMIT_A)))

    with pytest.raises(Refused, match="not a full commit id"):
        batch_inputs(experiment)


@pytest.mark.parametrize(
    "dataset",
    [
        {"benchmark": "../up", "name": "example-org/a", "version": "1"},
        {"benchmark": "bench", "name": "example-org/../a", "version": "1"},
        {"benchmark": "bench", "name": "no-org", "version": "1"},
        {"benchmark": "bench", "name": "example-org/a", "version": "1 --overwrite"},
        {"benchmark": "bench", "name": "example-org/a", "version": 1},
        {"benchmark": "bench", "name": "example-org/a"},
    ],
)
def test_a_malformed_dataset_is_refused(tmp_path: Path, dataset: dict[str, str]):
    experiment = write_experiment(
        tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A)), [dataset]
    )

    with pytest.raises(Refused, match="malformed"):
        batch_inputs(experiment)


def test_a_missing_split_file_is_refused(tmp_path: Path):
    experiment = write_experiment(tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A)))
    (experiment.parent / "splits" / "pool.json").unlink()

    with pytest.raises(Refused, match="can't be read"):
        batch_inputs(experiment)


def test_the_command_prints_one_line_per_need(tmp_path: Path, capsys: pytest.CaptureFixture[str]):
    experiment = write_experiment(tmp_path, comparison(halter(COMMIT_A), REFERENCE))

    assert main([str(experiment)]) == 0
    assert capsys.readouterr().out.splitlines()[0] == f"build {COMMIT_A}"


def test_the_command_refuses_a_folder_with_no_plan(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    assert main([str(tmp_path)]) == 1
    assert "can't be read" in capsys.readouterr().err
