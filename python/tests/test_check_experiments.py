"""Tests for the experiment checker, using made-up experiments only."""

import hashlib
import json
import shutil
from pathlib import Path

import pytest

from halter_harness.check_experiments import check_experiments

REPO_EXPERIMENTS = Path(__file__).parents[2] / "experiments"
FIXTURES = Path(__file__).parent / "fixtures"
NAME = "2027-01-10-shorter-system-prompt"
SPLIT = "splits/example-pool.json"


def sha256_of(path: Path) -> str:
    """The hex sha256 of a file's bytes."""
    return hashlib.sha256(path.read_bytes()).hexdigest()


@pytest.fixture
def experiments(tmp_path: Path) -> Path:
    """Build an experiments folder with the real schemas, a split file and one experiment."""
    shutil.copytree(REPO_EXPERIMENTS / "schema", tmp_path / "schema")
    shutil.copytree(FIXTURES / "splits", tmp_path / "splits")
    folder = tmp_path / NAME
    folder.mkdir()
    shutil.copy(FIXTURES / "plan.toml", folder / "plan.toml")
    result = json.loads((FIXTURES / "result.json").read_text())
    result["plan_sha256"] = sha256_of(folder / "plan.toml")
    result["split"]["sha256"] = sha256_of(tmp_path / SPLIT)
    (folder / "result.json").write_text(json.dumps(result))
    return tmp_path


def problems_of(experiments: Path) -> str:
    """Every problem the checker reports, as one text to search."""
    return "\n".join(check_experiments(experiments))


def edit_plan(experiments: Path, old: str, new: str) -> None:
    """Replace text in the experiment's plan.toml, which must hold it."""
    path = experiments / NAME / "plan.toml"
    text = path.read_text()
    assert old in text
    path.write_text(text.replace(old, new))


def edit_result(experiments: Path, field_path: list[str | int], value: object) -> None:
    """Set one field of the experiment's result.json, reached by its path of keys."""
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    target = result
    for key in field_path[:-1]:
        target = target[key]
    target[field_path[-1]] = value
    path.write_text(json.dumps(result))


def use_plan_without_result(experiments: Path, fixture: str) -> None:
    """Swap the experiment's plan for another fixture plan and drop its result."""
    shutil.copy(FIXTURES / fixture, experiments / NAME / "plan.toml")
    (experiments / NAME / "result.json").unlink()


def test_repo_experiments_folder_passes():
    assert check_experiments(REPO_EXPERIMENTS) == []


def test_valid_comparison_with_result_passes(experiments: Path):
    assert check_experiments(experiments) == []


def test_comparison_plan_without_result_passes(experiments: Path):
    (experiments / NAME / "result.json").unlink()
    assert check_experiments(experiments) == []


def test_version_1_plan_still_passes(experiments: Path):
    use_plan_without_result(experiments, "plan-v1.toml")
    assert check_experiments(experiments) == []


def test_task_check_plan_passes(experiments: Path):
    use_plan_without_result(experiments, "task-checks.toml")
    assert check_experiments(experiments) == []


def test_plan_of_an_unknown_version_is_reported(experiments: Path):
    edit_plan(experiments, "schema_version = 2", "schema_version = 3")
    assert "schema_version 3 is not one this checker knows (1, 2)" in problems_of(experiments)


def test_missing_plan_is_reported(experiments: Path):
    (experiments / NAME / "plan.toml").unlink()
    assert "missing plan.toml" in problems_of(experiments)


def test_plan_missing_its_claim_is_reported(experiments: Path):
    edit_plan(experiments, 'claim = "cost"', "")
    assert "'claim' is a required property" in problems_of(experiments)


def test_unquoted_version_in_plan_is_not_valid_toml(experiments: Path):
    use_plan_without_result(experiments, "task-checks.toml")
    edit_plan(experiments, 'version = "1.0"', "version = 1.10.2")
    assert "not valid TOML" in problems_of(experiments)


def test_halter_arm_named_by_a_branch_is_reported(experiments: Path):
    edit_plan(experiments, 'commit = "5555555555555555555555555555555555555555"', 'commit = "main"')
    assert "candidate/commit" in problems_of(experiments)


def test_reference_arm_passes_and_needs_its_model(experiments: Path):
    reference = 'kind = "reference"\nagent = "mini-swe-agent"\nversion = "2.1.0"\n'
    halter_baseline = (
        'kind = "halter"\ncommit = "2222222222222222222222222222222222222222"\n'
        'profile = "harbor/example-model.toml"\n'
    )
    (experiments / NAME / "result.json").unlink()
    edit_plan(experiments, halter_baseline, reference + 'model = "example/example-model-1"\n')
    assert check_experiments(experiments) == []
    edit_plan(experiments, 'model = "example/example-model-1"\n', "")
    assert "'model' is a required property" in problems_of(experiments)


def test_held_out_plan_that_limits_the_tasks_is_reported(experiments: Path):
    (experiments / NAME / "result.json").unlink()
    edit_plan(experiments, 'split = "dev"', 'split = "held-out"\ntasks_per_benchmark = 6')
    assert "plan.toml: tasks: " in problems_of(experiments)
    edit_plan(experiments, "tasks_per_benchmark = 6", "")
    assert check_experiments(experiments) == []


def test_task_check_plan_with_one_try_is_reported(experiments: Path):
    use_plan_without_result(experiments, "task-checks.toml")
    edit_plan(experiments, "tries_per_check = 2", "tries_per_check = 1")
    assert "tries_per_check" in problems_of(experiments)


def test_plan_naming_a_missing_split_file_is_reported(experiments: Path):
    (experiments / NAME / "result.json").unlink()
    (experiments / SPLIT).unlink()
    assert "names split file splits/example-pool.json, which does not exist" in problems_of(
        experiments
    )


def test_splits_folder_is_not_read_as_an_experiment(experiments: Path):
    assert "missing plan.toml" not in problems_of(experiments)


def test_split_file_that_breaks_its_schema_is_reported(experiments: Path):
    path = experiments / SPLIT
    split = json.loads(path.read_text())
    del split["tasks"][2]["removed_because"]
    path.write_text(json.dumps(split))
    assert "example-pool.json: tasks/2" in problems_of(experiments)


def test_split_file_that_is_not_json_is_reported_and_the_others_still_checked(experiments: Path):
    (experiments / "splits" / "broken.json").write_text("{")
    path = experiments / SPLIT
    path.write_text(path.read_text().replace('"seed": 7', '"seed": -1'))
    problems = problems_of(experiments)
    assert "broken.json: not valid JSON" in problems
    assert "example-pool.json: seed" in problems


def test_split_file_changed_after_the_result_is_reported(experiments: Path):
    path = experiments / SPLIT
    path.write_text(path.read_text().replace('"seed": 7', '"seed": 8'))
    assert "splits/example-pool.json changed after the result was written" in problems_of(
        experiments
    )


# A wrong value is tried on each side of the right one, so only a check for equality passes.
@pytest.mark.parametrize("wrong_hash", ["0" * 64, "f" * 64])
def test_result_with_another_split_file_hash_is_reported(experiments: Path, wrong_hash: str):
    edit_result(experiments, ["split", "sha256"], wrong_hash)
    assert "splits/example-pool.json changed after the result was written" in problems_of(
        experiments
    )


@pytest.mark.parametrize("wrong_file", ["splits/a-pool.json", "splits/z-pool.json"])
def test_result_naming_another_split_file_is_reported(experiments: Path, wrong_file: str):
    edit_result(experiments, ["split", "file"], wrong_file)
    assert f"names split file {wrong_file!r}" in problems_of(experiments)


def test_result_naming_another_split_is_reported(experiments: Path):
    edit_result(experiments, ["split", "split"], "held-out")
    edit_result(experiments, ["decision"], {"outcome": "not-proven", "decided_by": "no-rule"})
    assert "names split 'held-out', the plan another" in problems_of(experiments)


def test_held_out_result_of_a_dev_plan_is_reported(experiments: Path):
    edit_plan(experiments, 'split = "dev"', 'split = "held-out"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    assert "names split 'dev', the plan another" in problems_of(experiments)


def test_result_of_a_version_1_plan_is_reported(experiments: Path):
    shutil.copy(FIXTURES / "plan-v1.toml", experiments / NAME / "plan.toml")
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    assert "only a version 2 comparison plan can have a result" in problems_of(experiments)


def test_plan_changed_after_result_is_reported(experiments: Path):
    edit_plan(experiments, "cost_cap_usd = 50", "cost_cap_usd = 500")
    assert "changed after its result" in problems_of(experiments)


@pytest.mark.parametrize("wrong_hash", ["0" * 64, "f" * 64])
def test_result_with_another_plan_hash_is_reported(experiments: Path, wrong_hash: str):
    edit_result(experiments, ["plan_sha256"], wrong_hash)
    assert "changed after its result" in problems_of(experiments)


def test_result_of_a_task_check_plan_is_reported(experiments: Path):
    shutil.copy(FIXTURES / "task-checks.toml", experiments / NAME / "plan.toml")
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    assert "only a version 2 comparison plan can have a result" in problems_of(experiments)


def test_version_1_result_is_reported(experiments: Path):
    edit_result(experiments, ["schema_version"], 1)
    assert "schema_version" in problems_of(experiments)


def test_bad_timestamp_is_reported(experiments: Path):
    edit_result(experiments, ["started_at"], "last tuesday")
    assert "started_at" in problems_of(experiments)


def test_try_with_both_a_reward_and_a_lost_class_is_reported(experiments: Path):
    edit_result(experiments, ["task_rows", 0, "tries", 0, "lost_class"], "ApiRateLimitError")
    assert "task_rows/0/tries/0" in problems_of(experiments)


def test_lost_try_passes(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    lost_try = result["task_rows"][0]["tries"][2]
    del lost_try["reward"]
    lost_try["lost_class"] = "ApiRateLimitError"
    path.write_text(json.dumps(result))
    assert check_experiments(experiments) == []


def test_reward_other_than_pass_or_fail_is_reported(experiments: Path):
    edit_result(experiments, ["task_rows", 0, "tries", 0, "reward"], 0.5)
    assert "task_rows/0/tries/0" in problems_of(experiments)


def test_development_result_without_the_screen_answer_is_reported(experiments: Path):
    edit_result(experiments, ["decision"], {"outcome": "not-proven", "decided_by": "no-rule"})
    assert "worth_a_confirm" in problems_of(experiments)


def test_dirty_halter_build_is_reported(experiments: Path):
    edit_result(experiments, ["arms", "candidate", "manifest", "dirty"], True)
    assert "arms/candidate/manifest/dirty" in problems_of(experiments)


def edit_split(experiments: Path, task_index: int, **changes: object) -> None:
    """Change fields of one task of the split file, and keep the result's hash of it up to date."""
    path = experiments / SPLIT
    split = json.loads(path.read_text())
    split["tasks"][task_index].update(changes)
    path.write_text(json.dumps(split))
    edit_result(experiments, ["split", "sha256"], sha256_of(path))


def test_result_with_another_claim_is_reported(experiments: Path):
    edit_result(experiments, ["claim"], "score")
    assert "claims 'score', the plan 'cost'" in problems_of(experiments)


def test_cost_result_of_a_score_plan_is_reported(experiments: Path):
    edit_plan(experiments, 'claim = "cost"', 'claim = "score"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    assert "claims 'cost', the plan 'score'" in problems_of(experiments)


def test_result_with_another_candidate_commit_is_reported(experiments: Path):
    edit_result(experiments, ["arms", "candidate", "manifest", "commit"], "6" * 40)
    assert "candidate differs from the plan in commit" in problems_of(experiments)


def test_result_with_a_halter_arm_where_the_plan_has_another_harness_is_reported(
    experiments: Path,
):
    edit_plan(
        experiments,
        'kind = "halter"\ncommit = "2222222222222222222222222222222222222222"\n'
        'profile = "harbor/example-model.toml"\n',
        'kind = "reference"\nagent = "mini-swe-agent"\nversion = "2.1.0"\n'
        'model = "example/example-model-1"\n',
    )
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    assert "baseline differs from the plan in kind, agent, version, model" in problems_of(
        experiments
    )


def test_matching_reference_arm_passes_and_another_version_is_reported(experiments: Path):
    edit_plan(
        experiments,
        'kind = "halter"\ncommit = "2222222222222222222222222222222222222222"\n'
        'profile = "harbor/example-model.toml"\n',
        'kind = "reference"\nagent = "mini-swe-agent"\nversion = "2.1.0"\n'
        'model = "example/example-model-1"\n',
    )
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    reference = {
        "kind": "reference",
        "agent": "mini-swe-agent",
        "version": "2.1.0",
        "model": "example/example-model-1",
    }
    edit_result(experiments, ["arms", "baseline", "manifest"], reference)
    assert check_experiments(experiments) == []
    edit_result(experiments, ["arms", "baseline", "manifest"], {**reference, "version": "2.2.0"})
    assert "baseline differs from the plan in version" in problems_of(experiments)


@pytest.mark.parametrize(
    ("outcome", "decided_by"),
    [
        ("vetoed", "score-rule"),
        ("keep", "score-rule"),
        ("keep-for-cost", "score-rule"),
        ("not-proven", "cost-rule"),
    ],
)
def test_decision_whose_rule_cannot_give_its_outcome_is_reported(
    experiments: Path, outcome: str, decided_by: str
):
    # The fixture's claim is cost, so a keep by the score rule breaks two rules at once and a
    # keep for cost by the score rule breaks one.
    decision = {"outcome": outcome, "decided_by": decided_by, "worth_a_confirm": True}
    edit_result(experiments, ["decision"], decision)
    assert "result.json: " in problems_of(experiments)


@pytest.mark.parametrize(
    ("outcome", "decided_by"),
    [
        ("vetoed", "lost-tries-veto"),
        ("keep-for-cost", "cost-rule"),
        ("not-proven", "no-rule"),
    ],
)
def test_decision_with_its_own_rule_passes(experiments: Path, outcome: str, decided_by: str):
    decision = {"outcome": outcome, "decided_by": decided_by, "worth_a_confirm": False}
    edit_result(experiments, ["decision"], decision)
    assert check_experiments(experiments) == []


def test_keep_needs_a_score_claim(experiments: Path):
    decision = {"outcome": "keep", "decided_by": "score-rule", "worth_a_confirm": True}
    edit_result(experiments, ["decision"], decision)
    assert "claim" in problems_of(experiments)
    edit_plan(experiments, 'claim = "cost"', 'claim = "score"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    edit_result(experiments, ["claim"], "score")
    assert check_experiments(experiments) == []


def test_held_out_result_with_a_screen_answer_is_reported(experiments: Path):
    edit_plan(experiments, 'split = "dev"', 'split = "held-out"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    edit_result(experiments, ["split", "split"], "held-out")
    edit_split(experiments, 0, split="held-out")
    assert "worth_a_confirm" in problems_of(experiments)
    edit_result(experiments, ["decision"], {"outcome": "not-proven", "decided_by": "no-rule"})
    assert check_experiments(experiments) == []


def test_result_whose_split_file_was_deleted_is_reported(experiments: Path):
    (experiments / SPLIT).unlink()
    assert "names split file splits/example-pool.json, which does not exist" in problems_of(
        experiments
    )


def test_task_kept_in_a_split_with_a_removal_reason_is_reported(experiments: Path):
    edit_split(experiments, 0, removed_because="a made-up reason")
    assert "example-pool.json: tasks/0" in problems_of(experiments)


def test_split_file_listing_a_task_twice_is_reported(experiments: Path):
    edit_split(experiments, 1, name="fix-the-parser", project="parser", split="dev")
    assert "lists example-bench/fix-the-parser more than once" in problems_of(experiments)


def test_split_task_outside_the_file_datasets_is_reported(experiments: Path):
    edit_split(experiments, 1, benchmark="other-bench")
    assert "other-bench/add-a-flag belongs to none of the file's datasets" in problems_of(
        experiments
    )


def test_project_with_tasks_in_both_splits_is_reported(experiments: Path):
    edit_split(experiments, 1, project="parser")
    assert "project example-bench/parser has tasks in both splits" in problems_of(experiments)


def test_removed_task_may_share_a_project_with_a_kept_one(experiments: Path):
    edit_split(experiments, 2, project="parser")
    assert check_experiments(experiments) == []


def test_task_row_outside_the_result_split_is_reported(experiments: Path):
    edit_split(experiments, 0, split="held-out", project="cli")
    assert "task_rows/0: example-bench/fix-the-parser is not in dev" in problems_of(experiments)


@pytest.mark.parametrize("other_project", ["lexer", "tokenizer"])
def test_task_row_with_another_project_is_reported(experiments: Path, other_project: str):
    edit_split(experiments, 0, project=other_project)
    assert "task_rows/0: project differs from the split file's" in problems_of(experiments)


def test_held_out_task_row_of_a_development_task_is_reported(experiments: Path):
    edit_plan(experiments, 'split = "dev"', 'split = "held-out"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    edit_result(experiments, ["split", "split"], "held-out")
    edit_result(experiments, ["decision"], {"outcome": "not-proven", "decided_by": "no-rule"})
    assert "task_rows/0: example-bench/fix-the-parser is not in held-out" in problems_of(
        experiments
    )
