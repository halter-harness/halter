"""Tests for the experiment checker, using made-up experiments only."""

import hashlib
import json
import shutil
from pathlib import Path

import pytest

from halter_harness.check_experiments import check_experiments

REPO_EXPERIMENTS = Path(__file__).parents[2] / "experiments"
FIXTURES = Path(__file__).parent / "fixtures"


@pytest.fixture
def experiments(tmp_path: Path) -> Path:
    """Build an experiments folder with the real schemas and one valid experiment."""
    shutil.copytree(REPO_EXPERIMENTS / "schema", tmp_path / "schema")
    folder = tmp_path / "2027-01-10-shorter-system-prompt"
    folder.mkdir()
    shutil.copy(FIXTURES / "plan.toml", folder / "plan.toml")
    result = json.loads((FIXTURES / "result.json").read_text())
    result["plan_sha256"] = hashlib.sha256((folder / "plan.toml").read_bytes()).hexdigest()
    (folder / "result.json").write_text(json.dumps(result))
    return tmp_path


def experiment(experiments: Path) -> Path:
    """Return the single experiment folder the fixture built."""
    return experiments / "2027-01-10-shorter-system-prompt"


def edit_result(experiments: Path, **changes: object) -> None:
    """Overwrite fields of the fixture's result.json."""
    path = experiment(experiments) / "result.json"
    result = json.loads(path.read_text())
    result.update(changes)
    path.write_text(json.dumps(result))


def test_repo_experiments_folder_passes():
    assert check_experiments(REPO_EXPERIMENTS) == []


def test_valid_experiment_passes(experiments: Path):
    assert check_experiments(experiments) == []


def test_plan_without_result_passes(experiments: Path):
    (experiment(experiments) / "result.json").unlink()
    assert check_experiments(experiments) == []


def test_missing_plan_is_reported(experiments: Path):
    (experiment(experiments) / "plan.toml").unlink()
    assert any("missing plan.toml" in p for p in check_experiments(experiments))


def test_plan_missing_a_required_field_is_reported(experiments: Path):
    plan = experiment(experiments) / "plan.toml"
    plan.write_text(plan.read_text().replace('hypothesis = "', 'hypothesis_typo = "'))
    (experiment(experiments) / "result.json").unlink()
    problems = check_experiments(experiments)
    assert any("'hypothesis' is a required property" in p for p in problems)


def test_unquoted_version_in_plan_is_not_valid_toml(experiments: Path):
    plan = experiment(experiments) / "plan.toml"
    plan.write_text(plan.read_text().replace('dataset_version = "1.0"', "dataset_version = 1.10.2"))
    assert any("not valid TOML" in p for p in check_experiments(experiments))


def test_plan_changed_after_result_is_reported(experiments: Path):
    plan = experiment(experiments) / "plan.toml"
    plan.write_text(plan.read_text().replace("cost_cap_usd = 50", "cost_cap_usd = 500"))
    assert any("changed after its result" in p for p in check_experiments(experiments))


def test_veto_without_reason_is_reported(experiments: Path):
    edit_result(experiments, decision="vetoed")
    assert any("veto_reason" in p for p in check_experiments(experiments))


def test_bad_timestamp_is_reported(experiments: Path):
    edit_result(experiments, started_at="last tuesday")
    assert any("started_at" in p for p in check_experiments(experiments))


def test_unknown_schema_version_is_reported(experiments: Path):
    edit_result(experiments, schema_version=2)
    assert any("schema_version" in p for p in check_experiments(experiments))
