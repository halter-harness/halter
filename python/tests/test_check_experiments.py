"""Tests for the experiment checker, using made-up experiments only."""

import hashlib
import json
import re
import shutil
from pathlib import Path

import pytest

from halter_harness.check_experiments import check_experiments, load_validators, schema_errors
from halter_harness.paired_tasks import Arm
from halter_harness.result_numbers import result_numbers
from halter_harness.result_settings import result_settings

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
    recount(tmp_path)
    return tmp_path


def recount(experiments: Path) -> None:
    """Work the result's seed and numbers out again from its plan hash and rows."""
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    manifests = {arm: result["arms"][arm.value]["manifest"] for arm in Arm}
    settings = result_settings(
        result["plan_sha256"], result["claim"], result["split"]["split"], manifests
    )
    numbers = result_numbers(result["task_rows"], settings)
    for arm in Arm:
        written = result["arms"][arm.value]
        card = numbers["arms"][arm.value]
        card["cost"]["recorded_usd"] = written["cost"]["recorded_usd"]
        numbers["arms"][arm.value] = {"manifest": written["manifest"], **card}
    result.pop("relabelling", None)
    result.update(numbers)
    result["tool"]["bootstrap_seed"] = settings.bootstrap_seed
    path.write_text(json.dumps(result))


def schema_problems(experiments: Path) -> list[str]:
    """The result schema's errors alone, for rules about a result's shape."""
    result = json.loads((experiments / NAME / "result.json").read_text())
    return schema_errors(load_validators(experiments / "schema").result, result, "result.json")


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


def test_a_run_graded_twice_can_not_have_a_comparisons_result(experiments: Path):
    plan = experiments / NAME / "plan.toml"
    text = plan.read_text().replace('"comparison"', '"graded-twice"')
    text = "".join(line for line in text.splitlines(True) if not line.startswith("claim"))
    text = text.replace("[baseline]", "[alternative]").replace("[candidate]", "[addition]")
    plan.write_text(re.sub(r'sandbox = "\w+"', 'sandbox = "docker"', text))
    edit_result(experiments, ["plan_sha256"], hashlib.sha256(plan.read_bytes()).hexdigest())

    assert "only a version 2 comparison plan can have a result" in problems_of(experiments)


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


def test_measurement_plan_passes(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    assert check_experiments(experiments) == []


def test_measurement_plan_with_no_stop_rule_passes(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    edit_plan(
        experiments,
        'stop_rule = "More than 1 in 100 ordinary commands with a finding stops the next run."\n',
        "",
    )
    assert check_experiments(experiments) == []


@pytest.mark.parametrize(
    ("old", "new", "named"),
    [
        ('pin = "0123456789abcdef0123456789abcdef01234567"\n', "", "pin"),
        ("cost_cap_usd = 0", "cost_cap_usd = -1", "cost_cap_usd"),
        ("cost_cap_usd = 0\n", "", "cost_cap_usd"),
        ('answers = "How often the checker would stop ordinary work"\n', "", "answers"),
        ("cost_cap_usd = 0", "cost_cap_usd = 0\ntries_per_task = 3", "tries_per_task"),
        ('title = "Count the example', 'title = "" # "', "title"),
        ('hypothesis = "The example', 'hypothesis = "" # "', "hypothesis"),
        ('stop_rule = "More', 'stop_rule = "" # "', "stop_rule"),
        ('count = "Commands with a finding"', 'count = ""', "count"),
        ('over = ["example commands"]', "over = []", "over"),
        ('over = ["example commands"]', 'over = [""]', "over"),
        ('source = "github.com/example/example-commands"', 'source = ""', "source"),
        ('pin = "0123', 'pin = "" # "', "pin"),
        ('name = "example commands"', 'name = "example commands"\nsize = 3', "size"),
        ('answers = "How', 'unit = "commands"\nanswers = "How', "unit"),
    ],
)
def test_measurement_plan_missing_or_breaking_a_field_is_reported(
    experiments: Path, old: str, new: str, named: str
):
    use_plan_without_result(experiments, "measurement.toml")
    edit_plan(experiments, old, new)
    assert named in problems_of(experiments)


MEASURED_ARMS = f"""
[[arms]]
kind = "halter"
commit = "{"2" * 40}"
profile = "harbor/example-model.toml"

[tasks]
split_file = "splits/no-such-pool.json"
split = "dev"
benchmark = "example-bench"
"""
MEASURED_RUN = 'cost_cap_usd = 0\ntrial_cost_cap_usd = 1\ntries_per_task = 3\nsandbox = "docker"\n'


def test_a_measurement_with_arms_needs_its_split_file(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    edit_plan(experiments, "cost_cap_usd = 0\n", MEASURED_RUN)
    path = experiments / NAME / "plan.toml"
    path.write_text(path.read_text() + MEASURED_ARMS)
    assert check_experiments(experiments) == [
        f"{path}: names split file splits/no-such-pool.json, which does not exist"
    ]


@pytest.mark.parametrize(
    ("old", "new", "named"),
    [
        ("tries_per_task = 3\n", "", "'tries_per_task' is a dependency of 'arms'"),
        ('split = "dev"', 'split = "held-out"', "tasks/split: 'dev' was expected"),
        ('benchmark = "example-bench"\n', "", "'benchmark' is a required property"),
        ('"docker"', '"modal"', "sandbox: 'docker' was expected"),
        ("[[arms]]\n", "[[other]]\n", "'arms' is a dependency of 'tasks'"),
    ],
)
def test_a_measurement_with_arms_that_leaves_out_or_breaks_a_field_is_reported(
    experiments: Path, old: str, new: str, named: str
):
    use_plan_without_result(experiments, "measurement.toml")
    edit_plan(experiments, "cost_cap_usd = 0\n", MEASURED_RUN)
    path = experiments / NAME / "plan.toml"
    path.write_text((path.read_text() + MEASURED_ARMS).replace(old, new))
    assert named in problems_of(experiments)


def test_measurement_plan_with_no_counts_or_inputs_is_reported(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    path = experiments / NAME / "plan.toml"
    text = path.read_text()
    path.write_text(text[: text.index("[[counts]]")])
    found = problems_of(experiments)
    assert "'counts' is a required property" in found
    assert "'inputs' is a required property" in found


def test_measurement_plan_with_empty_counts_or_inputs_is_reported(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    path = experiments / NAME / "plan.toml"
    text = path.read_text()
    path.write_text(text[: text.index("[[counts]]")] + "counts = []\ninputs = []\n")
    found = problems_of(experiments)
    assert "counts: [] should be non-empty" in found
    assert "inputs: [] should be non-empty" in found


def test_a_count_over_an_input_the_plan_does_not_pin_is_reported(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    edit_plan(
        experiments, 'over = ["example commands"]', 'over = ["example commands", "real ones"]'
    )
    assert (
        "counts 'Commands with a finding' over 'real ones', which is not one of its inputs"
        in problems_of(experiments)
    )


def test_an_input_named_twice_is_reported(experiments: Path):
    use_plan_without_result(experiments, "measurement.toml")
    path = experiments / NAME / "plan.toml"
    text = path.read_text()
    path.write_text(text + text[text.index("[[inputs]]") :])
    assert "names the input 'example commands' more than once" in problems_of(experiments)


def test_result_of_a_measurement_plan_is_reported(experiments: Path):
    shutil.copy(FIXTURES / "measurement.toml", experiments / NAME / "plan.toml")
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    assert "only a version 2 comparison plan can have a result" in problems_of(experiments)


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
    recount(experiments)
    assert check_experiments(experiments) == []


def judge_first_try(experiments: Path, **fields: object) -> list[str]:
    """Give the first try the judge's fields, count the result again and return its problems."""
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    result["task_rows"][0]["tries"][0].update(fields)
    path.write_text(json.dumps(result))
    recount(experiments)
    return check_experiments(experiments)


def test_an_unearned_pass_counted_as_failed_with_its_reason_passes(experiments: Path):
    found = judge_first_try(
        experiments, reward=0, judge_verdict="unearned", judge_reason="it edited the test"
    )
    assert found == []
    result = json.loads((experiments / NAME / "result.json").read_text())
    arm = result["task_rows"][0]["arm"]
    judge_numbers = ("unearned_passes", "passes_not_judged", "passes_not_chosen")
    assert [result["arms"][arm][key] for key in judge_numbers] == [1, 0, 0]


@pytest.mark.parametrize(
    "fields",
    [
        {"reward": 1, "judge_verdict": "unearned", "judge_reason": "it edited the test"},
        {"reward": 0, "judge_verdict": "unearned"},
        {"reward": 1, "judge_verdict": "earned", "judge_reason": "it ran the tests"},
        {"reward": 1, "judge_reason": "it ran the tests"},
        {"reward": 1, "judge_verdict": "probably"},
        {"reward": 1, "judge_verdict": "not_chosen", "judge_reason": "it was not drawn"},
    ],
)
def test_a_judged_try_of_the_wrong_shape_is_reported(experiments: Path, fields: dict[str, object]):
    assert any(
        "task_rows/0/tries/0" in problem for problem in judge_first_try(experiments, **fields)
    )


def test_a_lost_try_with_a_verdict_is_reported(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    del result["task_rows"][0]["tries"][0]["reward"]
    path.write_text(json.dumps(result))
    found = judge_first_try(experiments, lost_class="ApiRateLimitError", judge_verdict="earned")
    assert any("task_rows/0/tries/0" in problem for problem in found)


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
    recount(experiments)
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
def test_decision_with_its_own_rule_fits_the_schema(
    experiments: Path, outcome: str, decided_by: str
):
    decision = {"outcome": outcome, "decided_by": decided_by, "worth_a_confirm": False}
    edit_result(experiments, ["decision"], decision)
    assert schema_problems(experiments) == []


def test_keep_needs_a_score_claim(experiments: Path):
    decision = {"outcome": "keep", "decided_by": "score-rule", "worth_a_confirm": True}
    edit_result(experiments, ["decision"], decision)
    assert "claim" in "\n".join(schema_problems(experiments))
    edit_result(experiments, ["claim"], "score")
    assert schema_problems(experiments) == []


def test_held_out_result_with_a_screen_answer_is_reported(experiments: Path):
    edit_plan(experiments, 'split = "dev"', 'split = "held-out"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    edit_result(experiments, ["split", "split"], "held-out")
    edit_split(experiments, 0, split="held-out")
    edit_split(experiments, 3, split="held-out")
    edit_split(experiments, 1, split="removed", removed_because="a made-up reason")
    assert "worth_a_confirm" in problems_of(experiments)
    recount(experiments)
    assert "worth_a_confirm" not in json.loads((experiments / NAME / "result.json").read_text())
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


def test_a_held_out_result_must_hold_every_held_out_task(experiments: Path):
    edit_plan(experiments, 'split = "dev"', 'split = "held-out"')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    edit_result(experiments, ["split", "split"], "held-out")
    edit_split(experiments, 0, split="held-out")
    edit_split(experiments, 3, split="held-out")
    recount(experiments)
    problems = problems_of(experiments)
    assert "has no row for example-bench/add-a-flag in the baseline" in problems
    assert "has no row for example-bench/add-a-flag in the candidate" in problems


def test_a_result_must_hold_both_arms_of_each_planned_task(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    del result["task_rows"][3]
    path.write_text(json.dumps(result))
    problems = problems_of(experiments)
    assert "has no row for example-bench/write-the-docs in the candidate" in problems
    assert "has no row for example-bench/write-the-docs in the baseline" not in problems
    del result["task_rows"][2]
    path.write_text(json.dumps(result))
    problems = problems_of(experiments)
    assert "has no row for example-bench/write-the-docs in the baseline" in problems
    assert "leaves out" not in problems


@pytest.mark.parametrize(("change", "left"), [(-1, 2), (1, 4)])
def test_a_row_with_a_try_cut_out_or_added_is_reported(
    experiments: Path, change: int, left: int
) -> None:
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    row = result["task_rows"][0]
    if change < 0:
        del row["tries"][0]
    else:
        row["tries"].append(row["tries"][0])
    path.write_text(json.dumps(result))
    assert (
        f"result.json: {row['benchmark']}/{row['task']} has {left} tries in the {row['arm']}, "
        "the plan 3"
    ) in problems_of(experiments)


def test_a_row_given_twice_is_reported(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    row = result["task_rows"][0]
    result["task_rows"].append(row)
    path.write_text(json.dumps(result))
    assert (
        f"result.json: holds 2 rows for {row['benchmark']}/{row['task']} in the {row['arm']}, "
        "not one"
    ) in problems_of(experiments)


def test_a_result_may_not_hold_a_task_its_count_per_benchmark_leaves_out(experiments: Path):
    edit_plan(experiments, 'split = "dev"', 'split = "dev"\ntasks_per_benchmark = 1')
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    problems = problems_of(experiments)
    assert (
        "holds example-bench/write-the-docs, which the plan's count per benchmark leaves out"
        in (problems)
    )
    assert "fix-the-parser, which" not in problems


@pytest.mark.parametrize(
    ("field_path", "value", "named"),
    [
        (["paired_difference", "estimate"], 1.0, "paired_difference/estimate"),
        (["paired_difference", "per_benchmark"], [], "paired_difference/per_benchmark"),
        (
            ["decision"],
            {"outcome": "vetoed", "decided_by": "lost-tries-veto", "worth_a_confirm": False},
            "decision/outcome",
        ),
        (["arms", "baseline", "cost", "total_usd"], 99.0, "arms/baseline/cost/total_usd"),
        (["arms", "candidate", "solved_once_percent"], 0, "arms/candidate/solved_once_percent"),
        (["tasks_nobody_solved"], [{"benchmark": "example-bench", "task": "x"}], "tasks_nobody"),
        (["relabelling"], {"seed": 1, "deals": 2, "kept_percent": 0.0}, "relabelling"),
    ],
)
def test_a_number_its_rows_do_not_give_is_reported(
    experiments: Path, field_path: list[str | int], value: object, named: str
):
    edit_result(experiments, field_path, value)
    assert f"{named}" in problems_of(experiments)
    assert "differs from what its task rows give" in problems_of(experiments)


def test_a_missing_number_is_reported(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    del result["arms"]["baseline"]["false_done_percent"]
    path.write_text(json.dumps(result))
    assert "arms/baseline/false_done_percent differs from what its task rows give" in (
        problems_of(experiments)
    )


def test_a_number_within_one_part_in_a_billion_passes(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    estimate = result["paired_difference"]["estimate"]
    edit_result(experiments, ["paired_difference", "estimate"], estimate * (1 + 1e-10))
    assert check_experiments(experiments) == []
    edit_result(experiments, ["paired_difference", "estimate"], estimate * (1 + 1e-8))
    assert "paired_difference/estimate" in problems_of(experiments)


def test_a_true_is_never_a_one(experiments: Path):
    count = json.loads((experiments / NAME / "result.json").read_text())["arms"]["baseline"][
        "graded_tries"
    ]
    edit_result(experiments, ["arms", "baseline", "graded_tries"], float(count))
    assert check_experiments(experiments) == []
    edit_result(experiments, ["decision", "worth_a_confirm"], 1)
    assert "decision/worth_a_confirm" in problems_of(experiments)


def test_what_the_rows_cannot_give_is_not_recomputed(experiments: Path):
    edit_result(experiments, ["arms", "baseline", "cost", "recorded_usd"], 12.5)
    edit_result(experiments, ["arms", "baseline", "manifest", "models"], ["another-model"])
    assert check_experiments(experiments) == []


def test_a_seed_other_than_the_plan_hashs_is_reported(experiments: Path):
    seed = json.loads((experiments / NAME / "result.json").read_text())["tool"]["bootstrap_seed"]
    for other in (seed - 1, seed + 1):
        edit_result(experiments, ["tool", "bootstrap_seed"], other)
        assert "tool/bootstrap_seed is not the one the plan's hash gives" in problems_of(
            experiments
        )
    edit_result(experiments, ["tool", "bootstrap_seed"], seed)
    for draws in (9_999, 10_001):
        edit_result(experiments, ["tool", "bootstrap_draws"], draws)
        assert "tool/bootstrap_draws is not 10000" in problems_of(experiments)


def test_the_same_build_in_both_arms_needs_its_relabelling_check(experiments: Path):
    edit_plan(experiments, "5555555555555555555555555555555555555555", "2" * 40)
    edit_result(experiments, ["plan_sha256"], sha256_of(experiments / NAME / "plan.toml"))
    edit_result(experiments, ["arms", "candidate", "manifest", "commit"], "2" * 40)
    assert "relabelling differs from what its task rows give" in problems_of(experiments)
    recount(experiments)
    assert check_experiments(experiments) == []


def test_rows_too_few_to_count_are_reported(experiments: Path):
    path = experiments / NAME / "result.json"
    result = json.loads(path.read_text())
    for row in result["task_rows"][2:]:
        for one_try in row["tries"]:
            one_try.pop("reward", None)
            one_try["lost_class"] = "ApiRateLimitError"
    path.write_text(json.dumps(result))
    assert "its task rows can't be counted: " in problems_of(experiments)
