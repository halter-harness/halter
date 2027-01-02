"""Tests for what a batch server must build and download before it plans an experiment."""

import hashlib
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


PROFILE = 'schema_version = 1\n[model]\nprovider = "openai-compatible"\napi_key_env = "{key}"\n'


def write_profile(root: Path, name: str, key: str | None) -> None:
    folder = root / "harbor"
    folder.mkdir(parents=True, exist_ok=True)
    text = PROFILE.format(key=key) if key is not None else "schema_version = 1\n[model]\n"
    (folder / name).write_text(text)


def write_experiment(root: Path, plan: str, datasets: list[dict[str, str]] | None = None) -> Path:
    write_profile(root, "example.toml", "EXAMPLE_API_KEY")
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


def halter(commit: str, profile: str = "example.toml") -> str:
    return f'kind = "halter"\ncommit = "{commit}"\nprofile = "harbor/{profile}"'


def reference(model: str = "deepseek/example-model") -> str:
    return f'kind = "reference"\nagent = "mini-swe-agent"\nversion = "1.0"\nmodel = "{model}"'


REFERENCE = reference()


def test_a_comparison_needs_each_key_and_halter_build_once_and_every_dataset(tmp_path: Path):
    experiment = write_experiment(tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A)))

    assert batch_inputs(experiment) == [
        "key EXAMPLE_API_KEY",
        f"build {COMMIT_A}",
        "dataset made-up-bench example-org/made-up-bench-1-0 3",
        "dataset other-bench example-org/other-bench 1.2",
    ]


def test_a_confirm_needs_the_judge_with_a_seed_from_the_plans_hash_after_the_keys(
    tmp_path: Path,
):
    plan = comparison(halter(COMMIT_A), halter(COMMIT_A)).replace('"dev"', '"held-out"')
    experiment = write_experiment(tmp_path, plan)
    seed = int(hashlib.sha256(plan.encode()).hexdigest()[:8], 16)

    assert batch_inputs(experiment) == [
        "key EXAMPLE_API_KEY",
        f"judge {seed}",
        f"build {COMMIT_A}",
        "dataset made-up-bench example-org/made-up-bench-1-0 3",
        "dataset other-bench example-org/other-bench 1.2",
    ]


def test_the_judges_seed_changes_with_the_plan(tmp_path: Path):
    plan = comparison(halter(COMMIT_A), halter(COMMIT_A)).replace('"dev"', '"held-out"')
    first = write_experiment(tmp_path / "first", plan)
    second = write_experiment(tmp_path / "second", plan + "# another plan\n")

    judge_lines = [
        [line for line in batch_inputs(experiment) if line.startswith("judge ")]
        for experiment in (first, second)
    ]

    assert len(judge_lines[0]) == len(judge_lines[1]) == 1
    assert judge_lines[0] != judge_lines[1]


def test_two_commits_are_both_built_and_a_reference_arm_needs_no_build(tmp_path: Path):
    two = write_experiment(tmp_path / "two", comparison(halter(COMMIT_A), halter(COMMIT_B)))
    reference = write_experiment(tmp_path / "ref", comparison(REFERENCE, halter(COMMIT_B)))

    assert batch_inputs(two)[1:3] == [f"build {COMMIT_A}", f"build {COMMIT_B}"]
    assert [line for line in batch_inputs(reference) if line.startswith("build")] == [
        f"build {COMMIT_B}"
    ]


def test_each_arm_profile_names_its_own_key(tmp_path: Path):
    two = write_experiment(
        tmp_path / "two", comparison(halter(COMMIT_A), halter(COMMIT_A, "other.toml"))
    )
    write_profile(tmp_path / "two", "other.toml", "OTHER_HOST_API_KEY")

    assert [line for line in batch_inputs(two) if line.startswith("key")] == [
        "key EXAMPLE_API_KEY",
        "key OTHER_HOST_API_KEY",
    ]


def test_a_reference_arm_reads_the_key_harbor_names_for_its_models_provider(tmp_path: Path):
    experiment = write_experiment(tmp_path, comparison(REFERENCE, halter(COMMIT_B)))

    assert [line for line in batch_inputs(experiment) if line.startswith("key")] == [
        "key DEEPSEEK_API_KEY",
        "key EXAMPLE_API_KEY",
    ]


def test_a_reference_arm_reads_the_first_of_several_keys_harbor_names(tmp_path: Path):
    experiment = write_experiment(
        tmp_path, comparison(reference("together/example-model"), halter(COMMIT_B))
    )

    assert batch_inputs(experiment)[0] == "key TOGETHER_API_KEY"


@pytest.mark.parametrize("model", ["no-provider", "made-up-host/example-model"])
def test_a_reference_arm_whose_provider_harbor_has_no_key_for_is_refused(
    tmp_path: Path, model: str
):
    experiment = write_experiment(tmp_path, comparison(reference(model), halter(COMMIT_B)))

    with pytest.raises(Refused, match="Harbor names no key"):
        batch_inputs(experiment)


def test_a_reference_arm_whose_key_name_the_batch_cannot_hold_is_refused(tmp_path: Path):
    experiment = write_experiment(
        tmp_path, comparison(reference("databricks/example-model"), halter(COMMIT_B))
    )

    with pytest.raises(Refused, match="ends in _API_KEY"):
        batch_inputs(experiment)


def test_a_profile_that_reads_no_key_needs_none(tmp_path: Path):
    experiment = write_experiment(
        tmp_path, comparison(halter(COMMIT_A, "keyless.toml"), halter(COMMIT_A, "keyless.toml"))
    )
    write_profile(tmp_path, "keyless.toml", None)

    assert not [line for line in batch_inputs(experiment) if line.startswith("key")]


@pytest.mark.parametrize(
    "variable",
    ["PATH", "LD_PRELOAD", "example_api_key", "1_API_KEY", "EXAMPLE_API_KEY x", "API_KEY"],
)
def test_a_key_name_the_batch_cannot_hold_safely_is_refused(tmp_path: Path, variable: str):
    experiment = write_experiment(
        tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A, "odd.toml"))
    )
    write_profile(tmp_path, "odd.toml", variable)

    with pytest.raises(Refused, match="ends in _API_KEY"):
        batch_inputs(experiment)


def test_a_key_name_that_is_not_text_is_refused(tmp_path: Path):
    experiment = write_experiment(
        tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A, "odd.toml"))
    )
    (tmp_path / "harbor" / "odd.toml").write_text("[model]\napi_key_env = 5\n")

    with pytest.raises(Refused, match="ends in _API_KEY"):
        batch_inputs(experiment)


def test_a_missing_profile_is_refused(tmp_path: Path):
    experiment = write_experiment(
        tmp_path, comparison(halter(COMMIT_A), halter(COMMIT_A, "missing.toml"))
    )

    with pytest.raises(Refused, match="candidate: profile .* can't be read"):
        batch_inputs(experiment)


def measurement(*arms: str) -> str:
    return (
        'kind = "measurement"\n'
        + "".join(f"[[arms]]\n{arm}\n" for arm in arms)
        + '[tasks]\nsplit_file = "splits/pool.json"\nsplit = "dev"\nbenchmark = "other-bench"\n'
    )


def test_a_measurement_needs_its_arms_keys_and_build_and_only_its_own_dataset(tmp_path: Path):
    plan = measurement(halter(COMMIT_A), halter(COMMIT_A, "other.toml"))
    experiment = write_experiment(tmp_path, plan)
    write_profile(tmp_path, "other.toml", "OTHER_HOST_API_KEY")

    assert batch_inputs(experiment) == [
        "key EXAMPLE_API_KEY",
        "key OTHER_HOST_API_KEY",
        f"build {COMMIT_A}",
        "dataset other-bench example-org/other-bench 1.2",
    ]


def test_a_measurement_of_the_first_dataset_needs_no_later_one(tmp_path: Path):
    plan = measurement(halter(COMMIT_A)).replace('"other-bench"', '"made-up-bench"')

    needs = batch_inputs(write_experiment(tmp_path, plan))

    assert [need.split()[1] for need in needs if need.startswith("dataset ")] == ["made-up-bench"]


def test_a_measurement_with_no_arms_needs_nothing_fetched(tmp_path: Path):
    experiment = write_experiment(tmp_path, 'kind = "measurement"\n')

    assert batch_inputs(experiment) == []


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
    assert capsys.readouterr().out.splitlines()[:3] == [
        "key EXAMPLE_API_KEY",
        "key DEEPSEEK_API_KEY",
        f"build {COMMIT_A}",
    ]


def test_the_command_refuses_a_folder_with_no_plan(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    assert main([str(tmp_path)]) == 1
    assert "can't be read" in capsys.readouterr().err


def graded_twice(alternative: str, addition: str) -> str:
    plan = comparison(alternative, addition).replace('"comparison"', '"graded-twice"')
    return plan.replace("[candidate]", "[addition]").replace("[baseline]", "[alternative]")


def test_a_run_graded_twice_needs_what_its_arms_and_its_judge_need(tmp_path: Path):
    plan = graded_twice(halter(COMMIT_A), halter(COMMIT_B)).replace('"dev"', '"held-out"')
    seed = int(hashlib.sha256(plan.encode()).hexdigest()[:8], 16)

    assert batch_inputs(write_experiment(tmp_path, plan)) == [
        "key EXAMPLE_API_KEY",
        f"judge {seed}",
        f"build {COMMIT_B}",
        f"build {COMMIT_A}",
        "dataset made-up-bench example-org/made-up-bench-1-0 3",
        "dataset other-bench example-org/other-bench 1.2",
    ]
