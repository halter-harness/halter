"""Check that a measurement of inspectors is read, refused and laid out as jobs."""

import hashlib
import json
from dataclasses import asdict
from pathlib import Path
from typing import Any

import pytest

from halter_harness import plan_jobs
from halter_harness.batch_inputs import Refused, batch_inputs
from halter_harness.inspected_tries import CHOOSE, READ, TRIES_FILE, ChosenTry
from halter_harness.inspector_plan import (
    CHOSEN_FILE,
    BadInspectorPlan,
    Block,
    blocks,
    planned_tries,
    read_inspector_plan,
)
from halter_harness.key_check import key_hosts
from halter_harness.plan_jobs import WrittenJob, write_job_files

COMMIT = "a" * 40
SCHEMAS = Path(__file__).parents[2] / "experiments" / "schema"
PLAN = """
schema_version = 2
kind = "measurement"
title = "What two inspectors find"
hypothesis = "One finds more."
cost_cap_usd = 1.0
[[counts]]
count = "Findings"
over = ["tries"]
answers = "Which one to keep"
[[inputs]]
name = "tries"
source = "made up"
pin = "1"
"""
PROFILE = """
schema_version = 1
[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "https://api.example.com/v1"
api_key_env = "EXAMPLE_API_KEY"
"""
JUDGE = """
[judge]
model = "example-judge"
input_usd_per_million = 2.0
output_usd_per_million = 10.0
cost_cap_usd = 5.0
"""
FIRST = {"name": "first", "half": CHOOSE, "profile": "example.toml", "instructions": "first.md"}
SECOND = {**FIRST, "name": "second", "instructions": "second.md"}
READER = {**FIRST, "name": "reader", "half": READ, "instructions": "chosen"}


REPORT = {
    "finding": {"problem": "Late", "words": "in time", "command": "make", "printed": ""},
    "is_true": True,
    "is_the_failure": False,
}


def digest(task: str) -> str:
    """The made-up digest of a task."""
    return "sha256:" + hashlib.sha256(task.encode()).hexdigest()


def tries_of(task: str, half: str, failed: int, passed: int) -> list[ChosenTry]:
    """The tries of a task, the failed ones first."""
    return [
        ChosenTry(task, digest(task), number, half, "job", f"t{number}", "halter", number > failed)
        for number in range(1, failed + passed + 1)
    ]


TRIES = [
    *tries_of("example/days", CHOOSE, 1, 1),
    *tries_of("example/spans", CHOOSE, 2, 1),
    *tries_of("example/weeks", READ, 1, 2),
]


def arms_file(
    arms: list[dict[str, Any]], *, commit: str = COMMIT, listed: str | None = None
) -> str:
    """The file that names the arms, for the tries `TRIES`."""
    listed = listed or hashlib.sha256(tries_file().encode()).hexdigest()
    text = f'commit = "{commit}"\ntries_sha256 = "{listed}"\ntrial_cost_cap_usd = 0.5\n{JUDGE}'
    for arm in arms:
        text += "[[arm]]\n" + "".join(f"{key} = {json.dumps(arm[key])}\n" for key in arm)
    return text


def tries_file() -> str:
    """The list of the tries as it is written."""
    return json.dumps([asdict(one) for one in TRIES])


@pytest.fixture
def experiment(tmp_path: Path) -> Path:
    """The folder of an experiment with two arms that choose and one that reads."""
    folder = tmp_path / "experiments/2027-01-01-inspectors"
    folder.mkdir(parents=True)
    (folder.parent / "schema").symlink_to(SCHEMAS)
    (folder / "plan.toml").write_text(PLAN)
    (folder / "example.toml").write_text(PROFILE)
    (folder / "first.md").write_text("Look once.\n")
    (folder / "second.md").write_text("Look twice.\n")
    (folder / "inspector.toml").write_text(arms_file([FIRST, SECOND, READER]))
    (tmp_path / "inspected-tries").mkdir()
    (tmp_path / "inspected-tries" / TRIES_FILE).write_text(tries_file())
    (tmp_path / "builds" / COMMIT).mkdir(parents=True)
    (tmp_path / "builds" / COMMIT / "halter-linux-x86_64").touch()
    return folder


def write_arms(experiment: Path, *arms: dict[str, Any], **settings: Any) -> None:
    """Write other arms."""
    (experiment / "inspector.toml").write_text(arms_file(list(arms), **settings))


def laid_out(experiment: Path) -> list[WrittenJob]:
    """The jobs of the experiment, written where they go by default."""
    return write_job_files(experiment, {}, experiment.parent.parent / "builds", None)


def test_every_try_is_in_one_block_with_the_same_numbers_of_each_task() -> None:
    days, spans = [(task, digest(task)) for task in ("example/days", "example/spans")]
    assert blocks(TRIES, CHOOSE, None) == [
        Block((days, spans), range(1, 3)),
        Block((spans,), range(3, 4)),
    ]


def test_each_arm_of_a_half_is_to_inspect_the_tries_of_its_blocks(experiment: Path) -> None:
    write_arms(experiment, FIRST, {**SECOND, "most_passed_tries_of_a_task": 0}, READER)
    plan = read_inspector_plan(experiment)
    assert planned_tries(plan, CHOOSE) == {"first": 5, "second": 3}
    assert planned_tries(plan, READ) == {"reader": 3}


def test_an_arm_may_leave_out_passed_tries_and_never_a_failed_one() -> None:
    days, spans = [(task, digest(task)) for task in ("example/days", "example/spans")]
    assert blocks(TRIES, CHOOSE, 0) == [
        Block((days, spans), range(1, 2)),
        Block((spans,), range(2, 3)),
    ]
    assert blocks(TRIES, READ, 1) == [
        Block((("example/weeks", digest("example/weeks")),), range(1, 3))
    ]


def test_the_half_that_chooses_runs_first_and_each_half_is_judged_after_its_last_job(
    experiment: Path, tmp_path: Path
) -> None:
    written = laid_out(experiment)
    named = "2027-01-01-inspectors"
    assert [job.path.name for job in written] == [
        f"{named}-choose-1.json",
        f"{named}-choose-2.json",
        f"{named}-read-1.json",
    ]
    judged = ["halter-inspector-results", str(experiment), "--half"]
    assert [job.grade for job in written] == [None, [*judged, "choose"], [*judged, "read"]]


def test_a_job_holds_every_arm_on_each_number_of_its_tasks(
    experiment: Path, tmp_path: Path
) -> None:
    first, *_ = laid_out(experiment)
    job = json.loads(first.path.read_text())
    assert [(task["name"], task["ref"]) for task in job["tasks"]] == [
        ("example/days", digest("example/days")),
        ("example/spans", digest("example/spans")),
    ]
    assert "datasets" not in job
    assert job["n_samples"] == 1
    agents = [(agent["kwargs"]["arm"], agent["kwargs"]["number"]) for agent in job["agents"]]
    assert agents == [("first", 1), ("second", 1), ("first", 2), ("second", 2)]
    assert job["agents"][0] == {
        "import_path": "halter_harness.inspector_agent:InspectorAgent",
        "kwargs": {
            "binaries": str(tmp_path / "builds" / COMMIT),
            "profile": str(experiment / "example.toml"),
            "max_cost_usd": 0.5,
            "tries": str(tmp_path / "inspected-tries"),
            "number": 1,
            "arm": "first",
            "instructions": str(experiment / "first.md"),
        },
        "extra_allowed_hosts": ["api.example.com"],
    }


def test_arms_on_other_tries_get_jobs_of_their_own(experiment: Path, tmp_path: Path) -> None:
    write_arms(experiment, FIRST, {**SECOND, "most_passed_tries_of_a_task": 0}, READER)
    jobs = [json.loads(job.path.read_text()) for job in laid_out(experiment)]
    assert len({job["job_name"] for job in jobs}) == 5
    tried = {
        (agent["kwargs"]["arm"], task["name"], agent["kwargs"]["number"])
        for job in jobs
        for agent in job["agents"]
        for task in job["tasks"]
    }
    of_first = {number for arm, task, number in tried if (arm, task) == ("first", "example/days")}
    of_second = {number for arm, task, number in tried if (arm, task) == ("second", "example/days")}
    assert of_first == {1, 2}
    assert of_second == {1}


def test_the_second_half_is_told_the_first_arms_words_and_where_the_chosen_ones_will_be(
    experiment: Path, tmp_path: Path
) -> None:
    """Laying the jobs out again must not undo a choice, so it writes nothing there."""
    *_, last = laid_out(experiment)
    [reader, *_] = json.loads(last.path.read_text())["agents"]
    kept = tmp_path / "inspected-tries" / f"judged-{experiment.name}"
    assert reader["kwargs"]["instructions"] == str(experiment / "first.md")
    assert reader["kwargs"]["chosen_instructions"] == str(kept / CHOSEN_FILE)
    assert not kept.exists()


def test_the_command_prints_what_follows_a_half(
    experiment: Path, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert plan_jobs.main([str(experiment), "--builds", str(tmp_path / "builds")]) == 0
    lines = capsys.readouterr().out.splitlines()
    followed = [line for line in lines if line.startswith("  grade:  ")]
    assert followed == [
        f"  grade:  halter-inspector-results {experiment} --half {half}" for half in (CHOOSE, READ)
    ]


@pytest.mark.parametrize(
    ("arms", "settings", "said"),
    [
        ([FIRST, FIRST, READER], {}, "two arms are named first"),
        ([FIRST, READER], {"listed": "0" * 64}, "holds other tries"),
        ([FIRST, READER], {"listed": "f" * 64}, "holds other tries"),
        ([{**FIRST, "half": "third"}, READER], {}, "third"),
        ([{**FIRST, "instructions": "gone.md"}, READER], {}, "gone.md"),
        ([{**FIRST, "profile": "gone.toml"}, READER], {}, "gone.toml"),
        ([{"name": "first"}, READER], {}, "is missing"),
        ([], {}, "names no arm"),
        ([READER], {}, "no arm works on the half choose"),
        ([{**FIRST, "instructions": "chosen"}, READER], {}, "first: the half choose chooses"),
    ],
)
def test_arms_that_can_not_run_are_refused_before_a_job_is_written(
    experiment: Path,
    tmp_path: Path,
    arms: list[dict[str, Any]],
    settings: dict[str, Any],
    said: str,
) -> None:
    write_arms(experiment, *arms, **settings)
    with pytest.raises(BadInspectorPlan, match=said):
        read_inspector_plan(experiment)
    with pytest.raises(plan_jobs.Refused, match=said):
        laid_out(experiment)
    assert not (tmp_path / "job-files").exists()


def test_a_file_of_arms_that_is_no_toml_is_named(experiment: Path) -> None:
    (experiment / "inspector.toml").write_text("commit =\n")
    with pytest.raises(BadInspectorPlan, match=r"/inspector\.toml can't be read"):
        read_inspector_plan(experiment)


@pytest.mark.parametrize(("there", "missing"), [(CHOOSE, READ), (READ, CHOOSE)])
def test_a_half_with_no_try_is_refused(
    experiment: Path, tmp_path: Path, there: str, missing: str
) -> None:
    only = json.dumps([asdict(one) for one in TRIES if one.half == there])
    (tmp_path / "inspected-tries" / TRIES_FILE).write_text(only)
    listed = hashlib.sha256(only.encode()).hexdigest()
    write_arms(experiment, FIRST, READER, listed=listed)
    with pytest.raises(BadInspectorPlan, match=f"no try is in the half {missing}"):
        read_inspector_plan(experiment)


@pytest.mark.parametrize(
    ("arms", "half"), [([FIRST, SECOND], CHOOSE), ([{**READER, "instructions": "first.md"}], READ)]
)
def test_a_half_with_no_arm_is_left_alone(
    experiment: Path, tmp_path: Path, arms: list[dict[str, Any]], half: str
) -> None:
    """It needs no try either."""
    only = json.dumps([asdict(one) for one in TRIES if one.half == half])
    (tmp_path / "inspected-tries" / TRIES_FILE).write_text(only)
    write_arms(experiment, *arms, listed=hashlib.sha256(only.encode()).hexdigest())
    written = laid_out(experiment)
    assert all(f"-{half}-" in job.path.name for job in written)
    graded = [job.grade for job in written if job.grade is not None]
    assert graded == [["halter-inspector-results", str(experiment), "--half", half]]


def without_a_judge(experiment: Path) -> None:
    """Take the judge out of the file of the arms."""
    file = experiment / "inspector.toml"
    file.write_text(file.read_text().replace(JUDGE, ""))


def test_findings_that_nobody_judges_need_no_judges_key_and_nothing_follows_the_jobs(
    experiment: Path,
) -> None:
    write_arms(experiment, FIRST, SECOND, {**READER, "instructions": "first.md"})
    without_a_judge(experiment)
    assert [job.grade for job in laid_out(experiment)] == [None, None, None]
    assert batch_inputs(experiment) == ["key EXAMPLE_API_KEY", f"build {COMMIT}"]
    assert {one.variable for one in key_hosts(experiment)} == {"EXAMPLE_API_KEY"}


def test_an_arm_that_waits_for_a_choice_needs_a_judge(experiment: Path) -> None:
    """Else the second half would run on instructions that nobody chose."""
    without_a_judge(experiment)
    with pytest.raises(BadInspectorPlan, match="reader: without a judge no instructions"):
        read_inspector_plan(experiment)


def test_an_arm_that_checks_says_so_in_its_jobs_and_no_other_does(
    experiment: Path, tmp_path: Path
) -> None:
    write_arms(experiment, {**FIRST, "checks_reports": True}, SECOND, READER)
    for one in TRIES:
        if one.half == CHOOSE:
            folder = one.folder(tmp_path / "inspected-tries")
            folder.mkdir(parents=True)
            (folder / "reports.json").write_text(json.dumps([REPORT]))
    agents = json.loads(laid_out(experiment)[0].path.read_text())["agents"]
    assert [agent["kwargs"].get("checks_reports") for agent in agents[:2]] == [True, None]


def test_a_try_without_reports_is_named_before_anything_is_checked(experiment: Path) -> None:
    write_arms(experiment, {**FIRST, "checks_reports": True}, READER)
    with pytest.raises(BadInspectorPlan, match="days/1 holds no reports") as refused:
        read_inspector_plan(experiment)
    assert "weeks" not in str(refused.value)


def test_a_missing_build_is_named(experiment: Path, tmp_path: Path) -> None:
    write_arms(experiment, FIRST, READER, commit="b" * 40)
    with pytest.raises(plan_jobs.Refused, match="b" * 40):
        laid_out(experiment)


def test_tries_that_were_never_brought_are_named(experiment: Path, tmp_path: Path) -> None:
    (tmp_path / "inspected-tries" / TRIES_FILE).unlink()
    with pytest.raises(BadInspectorPlan, match="the tries can't be read"):
        read_inspector_plan(experiment)


def test_a_batch_needs_each_key_once_the_judges_and_one_build(experiment: Path) -> None:
    assert batch_inputs(experiment) == [
        "key EXAMPLE_API_KEY",
        "key ANTHROPIC_API_KEY",
        f"build {COMMIT}",
    ]


def test_a_batch_refuses_a_short_commit_and_a_broken_file(experiment: Path) -> None:
    write_arms(experiment, FIRST, commit="abc")
    with pytest.raises(Refused, match="'abc' is not a full commit id"):
        batch_inputs(experiment)
    (experiment / "inspector.toml").write_text("[[arm]]\n")
    with pytest.raises(Refused, match="is missing"):
        batch_inputs(experiment)
    with pytest.raises(Refused, match="is missing"):
        key_hosts(experiment)


def test_the_keys_of_the_arms_and_of_the_judge_are_checked(experiment: Path) -> None:
    hosts = {(one.variable, one.models_url, one.anthropic) for one in key_hosts(experiment)}
    assert hosts == {
        ("EXAMPLE_API_KEY", "https://api.example.com/v1/models", False),
        ("ANTHROPIC_API_KEY", "https://api.anthropic.com/v1/models", True),
    }


def test_a_measurement_of_something_else_asks_for_no_key_and_no_build(experiment: Path) -> None:
    (experiment / "inspector.toml").unlink()
    assert batch_inputs(experiment) == []
    assert key_hosts(experiment) == []
