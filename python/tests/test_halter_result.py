"""Count a made-up experiment's Harbor jobs into a result, and refuse every way they don't fit."""

import copy
import hashlib
import json
import os
import subprocess
from pathlib import Path
from typing import Any

import pytest
from made_up_experiment import (
    BASELINE_COMMIT,
    CANDIDATE_COMMIT,
    COMMIT_OF_ARM,
    DEV_TASKS,
    PROFILE_PATH,
    RECORDED_PROFILE,
    git,
    made_up_trial,
    make_repo,
    merge_to_main,
    plan_toml,
    record_lines,
    write_jobs,
    write_record,
)
from test_job_folder import write_job

from halter_harness.check_experiments import check_experiments
from halter_harness.halter_result import Counted, count_experiment, main, write_new_result
from halter_harness.job_folder import Job, read_job

# The baseline misses three tries; the candidate passes every try.
OUTCOMES: dict[tuple[str, str], list[int | str]] = {
    ("a1", "baseline"): [0, 1],
    ("a2", "baseline"): [0, 0],
    ("b1", "baseline"): [1, 0],
}


def counted(experiment: Path, jobs: list[Path], hub_urls: dict[str, str] | None = None) -> Counted:
    result = count_experiment(experiment, jobs, hub_urls or {})
    assert isinstance(result, Counted), result
    return result


def refused(experiment: Path, jobs: list[Path], hub_urls: dict[str, str] | None = None) -> str:
    result = count_experiment(experiment, jobs, hub_urls or {})
    assert isinstance(result, list), "the jobs were counted"
    return "\n".join(result)


def test_finished_jobs_give_a_result_that_the_checker_accepts(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    assert main([str(experiment), *map(str, jobs)]) == 0
    result = json.loads((experiment / "result.json").read_text())
    assert check_experiments(experiment.parent) == []
    plan_sha256 = hashlib.sha256((experiment / "plan.toml").read_bytes()).hexdigest()
    split_bytes = (experiment.parent / "splits" / "example-pool.json").read_bytes()
    assert result["plan_sha256"] == plan_sha256
    assert result["split"] == {
        "file": "splits/example-pool.json",
        "sha256": hashlib.sha256(split_bytes).hexdigest(),
        "split": "dev",
    }
    assert result["claim"] == "score"
    assert result["tool"]["bootstrap_seed"] == int(plan_sha256[:8], 16)
    assert result["tool"]["bootstrap_draws"] == 10_000
    assert result["harbor"]["version"] == "0.28.0"
    assert [job["name"] for job in result["harbor"]["jobs"]] == ["job-bench-a", "job-bench-b"]
    assert (
        result["harbor"]["jobs"][0]["lock_sha256"]
        == hashlib.sha256((jobs[0] / "lock.json").read_bytes()).hexdigest()
    )
    assert result["started_at"] == "2027-01-10T09:00:00+00:00"
    assert result["finished_at"] == "2027-01-10T09:12:30+00:00"
    # Different builds, so no relabelling.
    assert "relabelling" not in result


def test_each_arm_carries_its_manifest_and_recorded_cost(tmp_path: Path) -> None:
    result = counted(make_repo(tmp_path), write_jobs(tmp_path, OUTCOMES)).document
    baseline = result["arms"]["baseline"]
    assert baseline["manifest"] == {
        "kind": "halter",
        "version": "0.1.0",
        "commit": BASELINE_COMMIT,
        "dirty": False,
        "profile_sha256": "3" * 64,
        "models": ["example-model-1"],
        "backend_ids": ["fp-example"],
    }
    assert result["arms"]["candidate"]["manifest"]["commit"] == CANDIDATE_COMMIT
    # Ten trials, each record showing 0.00145.
    assert baseline["cost"]["recorded_usd"] == pytest.approx(0.0145)
    assert baseline["cost"]["total_usd"] == pytest.approx(0.0165)
    assert baseline["score"]["percent"] == pytest.approx(100 * (0.5 + 0 + 1 + 0.5 + 1) / 5)
    assert baseline["end_reasons"] == {"completed": 10}


def test_the_task_rows_hold_every_try_in_order(tmp_path: Path) -> None:
    rows = counted(make_repo(tmp_path), write_jobs(tmp_path, OUTCOMES)).document["task_rows"]
    assert [(row["task"], row["arm"]) for row in rows] == [
        (task, arm) for task in ("a1", "a2", "a3", "b1", "b2") for arm in ("baseline", "candidate")
    ]
    a1 = rows[0]
    assert (a1["benchmark"], a1["project"]) == ("bench-a", "proj-1")
    assert [one["trial_name"] for one in a1["tries"]] == ["a1__baseline-0", "a1__baseline-1"]
    assert [one["reward"] for one in a1["tries"]] == [0, 1]
    assert a1["tries"][0]["tokens"] == {"uncached_input": 1600, "cached_input": 4000, "output": 200}


def test_the_decision_follows_the_rows(tmp_path: Path) -> None:
    result = counted(make_repo(tmp_path), write_jobs(tmp_path, OUTCOMES)).document
    assert result["paired_difference"]["estimate"] == pytest.approx(100 * 2 / 5)
    assert result["decision"]["outcome"] in {"keep", "not-proven"}
    assert result["decision"]["worth_a_confirm"] is True
    assert result["tasks_turned"] == []


def test_a_second_run_never_writes_over_the_result(tmp_path: Path, capsys: Any) -> None:
    experiment = make_repo(tmp_path)
    jobs = [str(job) for job in write_jobs(tmp_path, OUTCOMES)]
    assert main([str(experiment), *jobs]) == 0
    first = (experiment / "result.json").read_bytes()
    assert main([str(experiment), *jobs]) == 1
    assert "exists, and a result is never written over" in capsys.readouterr().err
    assert (experiment / "result.json").read_bytes() == first


@pytest.mark.parametrize("tries", ["1", "3"])
def test_a_plan_that_differs_from_main_is_refused(tmp_path: Path, tries: str) -> None:
    experiment = make_repo(tmp_path)
    plan = experiment / "plan.toml"
    plan.write_text(plan.read_text().replace("tries_per_task = 2", f"tries_per_task = {tries}"))
    assert "differs from the copy on origin/main" in refused(experiment, write_jobs(tmp_path, {}))
    assert not (experiment / "result.json").exists()


def test_a_plan_that_never_reached_main_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    git(experiment.parent.parent, "update-ref", "-d", "refs/remotes/origin/main")
    assert "can't be read from origin/main" in refused(experiment, write_jobs(tmp_path, {}))


def test_a_plan_that_breaks_its_schema_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, plan_toml(claim='"speed"'))
    assert "claim" in refused(experiment, write_jobs(tmp_path, {}))


@pytest.mark.parametrize("fixture", ["task-checks.toml", "plan-v1.toml"])
def test_only_a_version_2_comparison_has_a_result(tmp_path: Path, fixture: str) -> None:
    plan = (Path(__file__).parent / "fixtures" / fixture).read_text()
    experiment = make_repo(tmp_path, plan)
    assert "is not a version 2 comparison, and only those have a result" in refused(experiment, [])


def test_an_unreadable_plan_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, "not = [toml")
    assert "can't be read" in refused(experiment, [])


def test_a_broken_split_file_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    split = experiment.parent / "splits" / "example-pool.json"
    document = json.loads(split.read_text())
    document["tasks"].append(document["tasks"][0])
    split.write_text(json.dumps(document))
    repo = experiment.parent.parent
    merge_to_main(repo)
    jobs = write_jobs(tmp_path, {})
    assert "lists bench-a/a1 more than once" in refused(experiment, jobs)
    split.write_text("{")
    merge_to_main(repo)
    assert "can't be read" in refused(experiment, jobs)


def test_a_split_or_profile_changed_after_the_merge_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    repo = experiment.parent.parent
    jobs = write_jobs(tmp_path, {})
    split = experiment.parent / "splits" / "example-pool.json"
    split.write_text(split.read_text().replace('"held-out"', '"dev"'))
    profile = repo / PROFILE_PATH
    profile.write_text(profile.read_text().replace("output = 2.0", "output = 0.2"))
    found = refused(experiment, jobs)
    assert (
        "experiments/splits/example-pool.json differs from the copy on origin/main, "
        "so it is not the merged one"
    ) in found
    assert f"{PROFILE_PATH} differs from the copy on origin/main" in found


def test_a_missing_profile_or_price_table_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    repo = experiment.parent.parent
    profile = repo / PROFILE_PATH
    text = profile.read_text()
    profile.write_text(text.replace("cache_write = 1.0\n", ""))
    merge_to_main(repo)
    jobs = write_jobs(tmp_path, {})
    assert "the baseline's profile harbor/example-model.toml has no full price table" in refused(
        experiment, jobs
    )
    profile.write_text(text.replace("cache_write = 1.0", "cache_write = true"))
    merge_to_main(repo)
    assert "has no full price table" in refused(experiment, jobs)
    profile.unlink()
    merge_to_main(repo)
    found = refused(experiment, jobs)
    assert "the baseline's profile" in found
    assert "the candidate's profile" in found


def test_a_refused_job_folder_is_named(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    (jobs[1] / "b1__baseline-0" / "result.json").unlink()
    assert refused(experiment, jobs).startswith(f"{jobs[1]}: ")


def test_a_job_named_twice_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    assert "job job-bench-a is named twice" in refused(experiment, [*jobs, jobs[0]])


def test_a_job_with_a_wrong_trial_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {("a1", "baseline"): [1]})
    assert "bench-a/a1 has 1 tries of the baseline, the plan 2" in refused(experiment, jobs)


def replace_record(job: Path, trial: str, lines: list[dict[str, Any]]) -> None:
    agent = job / trial / "agent"
    (agent / "halter" / "s1" / "record.jsonl").unlink()
    (agent / "halter" / "s1").rmdir()
    write_record(agent, lines)


@pytest.mark.parametrize(
    ("lines", "reason"),
    [
        (
            record_lines(CANDIDATE_COMMIT),
            f"ran commit {CANDIDATE_COMMIT}, the plan {BASELINE_COMMIT}",
        ),
        (record_lines(BASELINE_COMMIT, dirty=True), "ran a build with uncommitted changes"),
        (
            record_lines(
                BASELINE_COMMIT,
                profile={
                    **RECORDED_PROFILE,
                    "model": {**RECORDED_PROFILE["model"], "effort": "high"},
                },
            ),
            f"ran a profile that differs from {PROFILE_PATH} in model.effort",
        ),
        (record_lines(BASELINE_COMMIT)[1:], "does not start with the session's first line"),
    ],
)
def test_a_record_that_is_not_the_planned_build_is_refused(
    tmp_path: Path, lines: list[dict[str, Any]], reason: str
) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    replace_record(jobs[0], "a2__baseline-1", lines)
    found = refused(experiment, jobs)
    assert "baseline: a2__baseline-1" in found
    assert reason in found


def test_an_arm_with_two_profile_hashes_or_versions_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    other = record_lines(CANDIDATE_COMMIT)
    other[0]["profile_sha256"] = "4" * 64
    other[0]["halter"]["version"] = "0.1.1"
    replace_record(jobs[1], "b1__candidate-0", other)
    found = refused(experiment, jobs)
    assert "candidate: the arm's records carry 2 profile hashes, not one" in found
    assert "candidate: the arm's records name 2 Halter versions, not one" in found


def test_a_graded_trial_without_a_record_or_with_two_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    write_record(jobs[0] / "a1__candidate-0" / "agent", record_lines(CANDIDATE_COMMIT), "s2")
    replace_record(jobs[0], "a3__candidate-1", record_lines(CANDIDATE_COMMIT))
    record = jobs[0] / "a3__candidate-1" / "agent" / "halter" / "s1" / "record.jsonl"
    record.unlink()
    found = refused(experiment, jobs)
    assert "a1__candidate-0 left 2 session records, not one" in found
    assert "a3__candidate-1 was graded but left no session record" in found


def test_a_lost_trial_may_leave_no_record_and_a_void_run_writes_nothing(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    # One lost try of ten is 10%, above one in twenty.
    jobs = write_jobs(tmp_path, {("b2", "candidate"): [1, "ApiOverloadedError"]})
    record = jobs[1] / "b2__candidate-1" / "agent" / "halter" / "s1" / "record.jsonl"
    record.unlink()
    found = refused(experiment, jobs)
    assert found == (
        "the run is void: the candidate lost 1 of its 10 planned tries, more than 1 in 20"
    )


def test_one_lost_try_in_twenty_is_not_void(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, plan_toml(tries_per_task="4"))
    outcomes: dict[tuple[str, str], list[int | str]] = {
        (task, arm): [1, 1, 1, 1]
        for task in ("a1", "a2", "a3", "b1", "b2")
        for arm in ("baseline", "candidate")
    }
    outcomes[("b2", "candidate")] = [1, 1, 1, "ApiOverloadedError"]
    result = counted(experiment, write_jobs(tmp_path, outcomes)).document
    assert result["arms"]["candidate"]["lost_tries"] == {"ApiOverloadedError": 1}


def test_the_same_build_in_both_arms_gets_a_relabelling_check(tmp_path: Path) -> None:
    plan = plan_toml().replace(CANDIDATE_COMMIT, BASELINE_COMMIT)
    experiment = make_repo(tmp_path, plan)
    jobs = write_jobs(tmp_path, {})
    for job in jobs:
        for trial in job.glob("*__candidate-*"):
            replace_record(job, trial.name, record_lines(BASELINE_COMMIT))
    result = counted(experiment, jobs).document
    assert result["relabelling"]["seed"] == result["tool"]["bootstrap_seed"]
    assert result["relabelling"]["deals"] == 2_000


def test_a_baseline_above_95_percent_is_warned_of(tmp_path: Path) -> None:
    assert counted(make_repo(tmp_path), write_jobs(tmp_path, {})).warnings == (
        "the baseline scores 100.0%, which leaves little room to show a gain",
    )
    assert counted(make_repo(tmp_path / "b"), write_jobs(tmp_path / "b", OUTCOMES)).warnings == ()


def baseline_missing_one_try(root: Path, tries: int) -> Counted:
    """Count a run where every try passes but one of the baseline's on one task."""
    experiment = make_repo(root, plan_toml(tries_per_task=str(tries)))
    outcomes: dict[tuple[str, str], list[int | str]] = {
        (task, arm): [1] * tries for _, task in DEV_TASKS for arm in ("baseline", "candidate")
    }
    outcomes[("a1", "baseline")] = [0] + [1] * (tries - 1)
    return counted(experiment, write_jobs(root, outcomes))


def test_the_warning_starts_just_above_95_percent(tmp_path: Path) -> None:
    # Five tasks: one at 3 of 4 is 95% exactly, one at 4 of 5 is 96%.
    assert baseline_missing_one_try(tmp_path / "four", 4).warnings == ()
    assert baseline_missing_one_try(tmp_path / "five", 5).warnings == (
        "the baseline scores 96.0%, which leaves little room to show a gain",
    )


def test_a_warning_is_printed_after_the_result_is_written(tmp_path: Path, capsys: Any) -> None:
    experiment = make_repo(tmp_path)
    assert main([str(experiment), *map(str, write_jobs(tmp_path, {}))]) == 0
    assert (
        "warning: the baseline scores 100.0%, which leaves little room to show a gain"
        in capsys.readouterr().err
    )


def test_a_hub_url_is_kept_with_its_job_and_an_unknown_job_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    url = "https://hub.example.com/jobs/1"
    result = counted(experiment, jobs, {"job-bench-b": url}).document
    assert result["harbor"]["jobs"][1]["hub_url"] == url
    assert "hub_url" not in result["harbor"]["jobs"][0]
    assert "--hub-url names job-x, which is none of the jobs" in refused(
        experiment, jobs, {"job-x": url}
    )


@pytest.mark.parametrize("pair", ["no-equals-sign", "=https://hub.example.com/1", "job-bench-a="])
def test_a_malformed_hub_url_is_a_usage_error(tmp_path: Path, pair: str) -> None:
    with pytest.raises(SystemExit) as stopped:
        main([str(tmp_path), str(tmp_path), "--hub-url", pair])
    assert stopped.value.code == 2


def test_a_hub_url_given_on_the_command_line_is_written(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = [str(job) for job in write_jobs(tmp_path, {})]
    url = "https://hub.example.com/jobs/a"
    assert main([str(experiment), *jobs, "--hub-url", f"job-bench-a={url}"]) == 0
    result = json.loads((experiment / "result.json").read_text())
    assert result["harbor"]["jobs"][0]["hub_url"] == url


def test_refusals_are_printed_and_nothing_is_written(tmp_path: Path, capsys: Any) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {("a1", "baseline"): [1]})
    assert main([str(experiment), *map(str, jobs)]) == 1
    assert "bench-a/a1 has 1 tries of the baseline" in capsys.readouterr().err
    assert not (experiment / "result.json").exists()


def reference_plan() -> str:
    halter_candidate = (
        f'[candidate]\nkind = "halter"\ncommit = "{CANDIDATE_COMMIT}"\nprofile = "{PROFILE_PATH}"\n'
    )
    return plan_toml().replace(
        halter_candidate,
        '[candidate]\nkind = "reference"\nagent = "mini-swe-agent"\nversion = "0.1.0"\n'
        'model = "example-model-1"\n',
    )


def reference_jobs(tmp_path: Path, version: str = "0.1.0") -> list[Path]:
    """Jobs whose candidate trials ran another harness, which leaves no record."""
    jobs = write_jobs(tmp_path, {})
    for job in jobs:
        for trial in job.glob("*__candidate-*"):
            result_path = trial / "result.json"
            document = json.loads(result_path.read_text())
            document["agent_info"]["name"] = "mini-swe-agent"
            document["agent_info"]["version"] = version
            result_path.write_text(json.dumps(document))
            lock_path = trial / "lock.json"
            lock = json.loads(lock_path.read_text())
            lock["agent"]["name"] = "mini-swe-agent"
            lock_path.write_text(json.dumps(lock))
            record = trial / "agent" / "halter" / "s1" / "record.jsonl"
            record.unlink()
    return jobs


def test_another_harness_is_checked_on_harbors_files_and_has_no_halter_numbers(
    tmp_path: Path,
) -> None:
    experiment = make_repo(tmp_path, reference_plan())
    jobs = reference_jobs(tmp_path)
    trace = jobs[0] / "a1__candidate-0" / "agent" / "trajectory.json"
    trace.write_text(
        json.dumps(
            {"steps": [{"tool_calls": [{"arguments": {"cmd": "curl harborframework.com"}}]}]}
        )
    )
    result = counted(experiment, jobs).document
    candidate = result["arms"]["candidate"]
    assert candidate["manifest"] == {
        "kind": "reference",
        "agent": "mini-swe-agent",
        "version": "0.1.0",
        "model": "example-model-1",
    }
    assert "recorded_usd" not in candidate["cost"]
    assert "end_reasons" not in candidate
    assert candidate["source_fetches"] == 1
    candidate_row = result["task_rows"][1]
    assert candidate_row["tries"][0]["tokens"] == {
        "uncached_input": 700,
        "cached_input": 300,
        "output": 50,
    }
    assert "relabelling" not in result


def test_another_harness_at_another_version_or_model_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(
        tmp_path, reference_plan().replace('"example-model-1"\n\n', '"other"\n\n', 1)
    )
    found = refused(experiment, reference_jobs(tmp_path, version="0.2.0"))
    assert "candidate: a1__candidate-0 ran version 0.2.0 of the agent" in found
    (tmp_path / "older").mkdir()
    found = refused(experiment, reference_jobs(tmp_path / "older", version="0.0.9"))
    assert "candidate: a1__candidate-0 ran version 0.0.9 of the agent" in found
    assert "candidate: a1__candidate-0 ran model example-model-1" in found


def test_two_reference_arms_have_no_price_table(tmp_path: Path) -> None:
    plan = reference_plan().replace(
        f'[baseline]\nkind = "halter"\ncommit = "{BASELINE_COMMIT}"\nprofile = "{PROFILE_PATH}"\n',
        '[baseline]\nkind = "reference"\nagent = "other-agent"\nversion = "1"\nmodel = "m"\n',
    )
    experiment = make_repo(tmp_path, plan)
    assert "neither arm is a Halter build" in refused(experiment, [])


def test_the_result_of_a_copy_is_unchanged_by_reading(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    first = counted(experiment, jobs).document
    again = counted(experiment, jobs).document
    assert first == again
    assert copy.deepcopy(first) == first


def held_out_job(root: Path) -> Path:
    """A job on the held-out split's one task, where every try passes."""
    trials = [made_up_trial("a4", arm, n, 1) for arm in ("baseline", "candidate") for n in (0, 1)]
    job = write_job(root, trials, name="job-held-out")
    for trial in trials:
        arm = trial.agent.removeprefix("halter-")
        write_record(job / trial.name / "agent", record_lines(COMMIT_OF_ARM[arm]))
    return job


def test_rows_with_fewer_than_two_scored_tasks_are_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, held_out_plan())
    job = held_out_job(tmp_path)
    write_verdicts(experiment, [job])
    assert "the task rows can't be counted: " in refused(experiment, [job])


def test_a_session_record_that_links_outside_the_trial_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    halter_folder = jobs[0] / "a1__baseline-0" / "agent" / "halter"
    record = halter_folder / "s1" / "record.jsonl"
    outside = tmp_path / "outside"
    outside.mkdir()
    record.rename(outside / "record.jsonl")
    (halter_folder / "s1").rmdir()
    (halter_folder / "s1").symlink_to(outside)
    found = refused(experiment, jobs)
    assert "a1__baseline-0: its session record links outside the trial's folder" in found


def test_a_result_the_checker_would_refuse_is_never_counted(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    experiment = make_repo(tmp_path)
    monkeypatch.setattr(
        "halter_harness.halter_result.check_result_against_plan",
        lambda *_: ["result.json: a made-up disagreement"],
    )
    assert refused(experiment, write_jobs(tmp_path, {})) == (
        "the result would be invalid, which is a bug in halter-result: "
        "result.json: a made-up disagreement"
    )


def test_a_command_naming_the_benchmarks_own_dataset_is_a_fetch(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    clone = "git clone https://example.com/example/{}"
    replace_record(
        jobs[0], "a1__baseline-0", record_lines(BASELINE_COMMIT, command=clone.format("bench-a"))
    )
    replace_record(
        jobs[0], "a2__baseline-0", record_lines(BASELINE_COMMIT, command=clone.format("bench-b"))
    )
    # A bench-b task naming bench-a's dataset fetched nothing of its own.
    replace_record(
        jobs[1], "b1__baseline-0", record_lines(BASELINE_COMMIT, command=clone.format("bench-a"))
    )
    result = counted(experiment, jobs).document
    assert result["arms"]["baseline"]["source_fetches"] == 1
    assert result["task_rows"][0]["tries"][0]["fetched_task_source"] is True


def test_a_session_record_that_is_a_pipe_is_refused_without_hanging(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    record = jobs[0] / "a1__baseline-0" / "agent" / "halter" / "s1" / "record.jsonl"
    record.unlink()
    os.mkfifo(record)
    found = refused(experiment, jobs)
    assert "a1__baseline-0: its session record is not a plain file" in found


def test_a_trace_that_is_a_pipe_counts_no_fetch(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, reference_plan())
    jobs = reference_jobs(tmp_path)
    os.mkfifo(jobs[0] / "a1__candidate-0" / "agent" / "trajectory.json")
    assert counted(experiment, jobs).document["arms"]["candidate"]["source_fetches"] == 0


def test_a_lost_trial_whose_record_holds_no_line_counts_as_no_record(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, plan_toml(tries_per_task="4"))
    outcomes: dict[tuple[str, str], list[int | str]] = {
        (task, arm): [1, 1, 1, 1]
        for task in ("a1", "a2", "a3", "b1", "b2")
        for arm in ("baseline", "candidate")
    }
    outcomes[("b2", "candidate")] = [1, 1, 1, "ApiOverloadedError"]
    jobs = write_jobs(tmp_path, outcomes)
    record = jobs[1] / "b2__candidate-3" / "agent" / "halter" / "s1" / "record.jsonl"
    record.write_text('{"type": "session_sta')
    result = counted(experiment, jobs).document
    assert result["arms"]["candidate"]["lost_tries"] == {"ApiOverloadedError": 1}


def test_a_graded_trial_whose_record_holds_no_line_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    record = jobs[0] / "a1__baseline-0" / "agent" / "halter" / "s1" / "record.jsonl"
    record.write_text("")
    assert "a1__baseline-0 was graded but left no session record" in refused(experiment, jobs)


def test_a_lost_try_of_another_harness_may_carry_no_version(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, reference_plan())
    jobs = reference_jobs(tmp_path)
    result_path = jobs[0] / "a1__candidate-0" / "result.json"
    document = json.loads(result_path.read_text())
    document["agent_info"]["version"] = "unknown"
    document["verifier_result"] = None
    document["exception_info"] = {
        "exception_type": "ApiOverloadedError",
        "exception_message": "made up",
        "exception_traceback": "",
        "occurred_at": document["started_at"],
    }
    result_path.write_text(json.dumps(document))
    # The lost try is counted, not refused for its version, and makes the short run void.
    assert refused(experiment, jobs) == (
        "the run is void: the candidate lost 1 of its 10 planned tries, more than 1 in 20"
    )


def first_baseline_cost(result: dict[str, Any]) -> float:
    row = result["task_rows"][0]
    assert row["arm"] == "baseline"
    cost: float = row["tries"][0]["cost_usd"]
    return cost


def test_halters_cache_writes_are_priced_as_input_against_another_harness(
    tmp_path: Path,
) -> None:
    # The made-up record spends 1,100 uncached, 4,000 cached, 500 cache-write and 200 output
    # tokens; the profile prices them at 0.5, 0.05, 1.0 and 2.0 dollars per million.
    halter_only = counted(make_repo(tmp_path / "halter"), write_jobs(tmp_path / "halter", {}))
    assert first_baseline_cost(halter_only.document) == pytest.approx(1650e-6, abs=1e-12)
    experiment = make_repo(tmp_path / "reference", reference_plan())
    against_reference = counted(experiment, reference_jobs(tmp_path / "reference"))
    assert first_baseline_cost(against_reference.document) == pytest.approx(1400e-6, abs=1e-12)


def test_a_new_result_is_written_whole_and_leaves_no_temporary_file(tmp_path: Path) -> None:
    path = tmp_path / "result.json"
    assert write_new_result(path, {"a": 1}) is None
    assert json.loads(path.read_text()) == {"a": 1}
    assert sorted(item.name for item in tmp_path.iterdir()) == ["result.json"]
    assert write_new_result(path, {"a": 2}) == f"{path} exists, and a result is never written over"
    assert json.loads(path.read_text()) == {"a": 1}
    assert sorted(item.name for item in tmp_path.iterdir()) == ["result.json"]


def test_a_result_that_cant_be_written_says_why_and_leaves_nothing(tmp_path: Path) -> None:
    found = write_new_result(tmp_path / "missing" / "result.json", {"a": 1})
    assert found is not None
    assert found.startswith(f"{tmp_path / 'missing' / 'result.json'} could not be written: ")
    assert write_new_result(tmp_path / "result.json", {"a": float("nan")}) == (
        "the result holds a number JSON can't hold, which is a bug in halter-result: "
        "Out of range float values are not JSON compliant: nan"
    )
    assert list(tmp_path.iterdir()) == []


def test_an_arm_that_lost_every_try_has_no_build_to_name(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    outcomes: dict[tuple[str, str], list[int | str]] = {
        (task, "candidate"): ["ApiOverloadedError"] * 2 for _, task in DEV_TASKS
    }
    jobs = write_jobs(tmp_path, outcomes)
    for job in jobs:
        for record in job.glob("*__candidate-*/agent/halter/s1/record.jsonl"):
            record.unlink()
    found = refused(experiment, jobs)
    assert "candidate: the arm's records carry 0 profile hashes, not one" in found
    assert "candidate: the arm's records name 0 Halter versions, not one" in found


def test_each_arm_is_judged_void_on_its_own_tries(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {("b2", "candidate"): ["ApiOverloadedError"] * 2})
    for record in jobs[1].glob("b2__candidate-*/agent/halter/s1/record.jsonl"):
        record.unlink()
    assert refused(experiment, jobs) == (
        "the run is void: the candidate lost 2 of its 10 planned tries, more than 1 in 20"
    )


def test_a_record_of_an_earlier_commit_than_planned_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    replace_record(jobs[0], "a2__candidate-1", record_lines(BASELINE_COMMIT))
    found = refused(experiment, jobs)
    assert (
        f"candidate: a2__candidate-1 ran commit {BASELINE_COMMIT}, the plan {CANDIDATE_COMMIT}"
        in (found)
    )


def test_a_reference_baseline_still_reads_the_candidates_profile(tmp_path: Path) -> None:
    plan = plan_toml().replace(
        f'[baseline]\nkind = "halter"\ncommit = "{BASELINE_COMMIT}"\nprofile = "{PROFILE_PATH}"\n',
        '[baseline]\nkind = "reference"\nagent = "other-agent"\nversion = "1"\nmodel = "m"\n',
    )
    experiment = make_repo(tmp_path, plan)
    (experiment.parent.parent / PROFILE_PATH).unlink()
    git(experiment.parent.parent, "commit", "-qam", "Drop the profile")
    git(experiment.parent.parent, "update-ref", "refs/remotes/origin/main", "HEAD")
    assert "the candidate's profile" in refused(experiment, [])


@pytest.mark.parametrize(
    "failure", [OSError("no git here"), subprocess.TimeoutExpired(["git"], 60)]
)
def test_git_that_cant_run_is_named(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, failure: Exception
) -> None:
    experiment = make_repo(tmp_path)

    def fail(*_arguments: object, **_options: object) -> None:
        raise failure

    monkeypatch.setattr(subprocess, "run", fail)
    assert refused(experiment, []).startswith("git could not be run: ")


@pytest.mark.parametrize("planned_model", ["a-model", "z-model"])
def test_another_harness_on_a_model_either_side_of_the_plans_is_refused(
    tmp_path: Path, planned_model: str
) -> None:
    plan = reference_plan().replace(
        'model = "example-model-1"\n\n', f'model = "{planned_model}"\n\n', 1
    )
    found = refused(make_repo(tmp_path, plan), reference_jobs(tmp_path))
    assert "candidate: a1__candidate-0 ran model example-model-1" in found


def test_a_lost_try_of_another_harness_does_not_hide_a_later_wrong_version(
    tmp_path: Path,
) -> None:
    experiment = make_repo(tmp_path, reference_plan())
    jobs = reference_jobs(tmp_path)
    lost = jobs[0] / "a1__candidate-0" / "result.json"
    document = json.loads(lost.read_text())
    document["verifier_result"] = None
    document["exception_info"] = {
        "exception_type": "ApiOverloadedError",
        "exception_message": "made up",
        "exception_traceback": "",
        "occurred_at": document["started_at"],
    }
    lost.write_text(json.dumps(document))
    later = jobs[1] / "b2__candidate-1" / "result.json"
    document = json.loads(later.read_text())
    document["agent_info"]["version"] = "0.2.0"
    later.write_text(json.dumps(document))
    assert "candidate: b2__candidate-1 ran version 0.2.0 of the agent" in refused(experiment, jobs)


def test_a_profile_on_main_that_is_not_toml_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    repo = experiment.parent.parent
    (repo / PROFILE_PATH).write_text("model = [")
    merge_to_main(repo)
    assert f"the baseline's profile {PROFILE_PATH} can't be read: " in refused(experiment, [])


def test_no_jobs_name_no_harbor_version(tmp_path: Path) -> None:
    assert "the jobs ran Harbor versions , not one" in refused(make_repo(tmp_path), [])


def test_git_killed_by_a_signal_is_not_taken_for_a_read(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    experiment = make_repo(tmp_path)

    def killed(arguments: list[str], **_options: object) -> subprocess.CompletedProcess[bytes]:
        return subprocess.CompletedProcess(arguments, -9, b"", b"")

    monkeypatch.setattr(subprocess, "run", killed)
    assert "can't be read from origin/main (fetch first?)" in refused(experiment, [])


def test_a_result_that_fails_to_write_exits_with_1(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: Any
) -> None:
    experiment = make_repo(tmp_path)
    jobs = [str(job) for job in write_jobs(tmp_path, {})]

    def full_disk(*_arguments: object) -> None:
        raise OSError("made-up full disk")

    monkeypatch.setattr(os, "link", full_disk)
    assert main([str(experiment), *jobs]) == 1
    assert "could not be written: made-up full disk" in capsys.readouterr().err
    assert not (experiment / "result.json").exists()


def test_the_result_is_written_with_two_space_indents(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    assert main([str(experiment), *map(str, write_jobs(tmp_path, {}))]) == 0
    text = (experiment / "result.json").read_text()
    assert text == json.dumps(json.loads(text), indent=2) + "\n"


def held_out_plan() -> str:
    return plan_toml().replace('split = "dev"', 'split = "held-out"')


def write_verdicts(
    experiment: Path,
    jobs: list[Path],
    verdicts: dict[str, tuple[str | None, str | None]] | None = None,
    leave_out: tuple[str, ...] = (),
) -> None:
    """Write a verdict on each passing try of the jobs: earned, unless `verdicts` names it."""
    chosen = verdicts or {}
    tries = []
    for folder in jobs:
        job = read_job(folder)
        assert isinstance(job, Job), job
        for trial in job.trials:
            if trial.reward != 1 or trial.trial_name in leave_out:
                continue
            verdict, reason = chosen.get(trial.trial_name, ("earned", "it fixed the bug"))
            row = {"job": trial.job_name, "trial": trial.trial_name, "verdict": verdict}
            tries.append(row | {"reason": reason, "drawn": False})
    (experiment / "verdicts.json").write_text(json.dumps({"tries": tries}))


def try_of(document: dict[str, Any], trial_name: str) -> dict[str, Any]:
    return next(
        one_try
        for row in document["task_rows"]
        for one_try in row["tries"]
        if one_try["trial_name"] == trial_name
    )


def test_an_unearned_pass_counts_as_a_failed_try_with_its_reason(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    write_verdicts(experiment, jobs, {"a3__candidate-0": ("unearned", "it edited the test")})
    assert main([str(experiment), *map(str, jobs)]) == 0
    assert check_experiments(experiment.parent) == []
    result = json.loads((experiment / "result.json").read_text())
    unearned = try_of(result, "a3__candidate-0")
    assert (unearned["reward"], unearned["judge_verdict"]) == (0, "unearned")
    assert unearned["judge_reason"] == "it edited the test"
    earned = try_of(result, "a3__candidate-1")
    assert (earned["reward"], earned["judge_verdict"]) == (1, "earned")
    assert "judge_reason" not in earned
    candidate = result["arms"]["candidate"]
    judge_numbers = ("unearned_passes", "passes_not_judged", "passes_not_chosen")
    assert [candidate[key] for key in judge_numbers] == [1, 0, 0]
    assert candidate["score"]["percent"] == pytest.approx(100 * (1 + 1 + 0.5 + 1 + 1) / 5)
    assert result["paired_difference"]["estimate"] == pytest.approx(100 * 1.5 / 5)


@pytest.mark.parametrize(
    ("verdict", "card"),
    [("not_judged", [0, 1, 0]), (None, [0, 0, 1])],
)
def test_a_try_the_judge_never_read_keeps_its_pass(
    tmp_path: Path, verdict: str | None, card: list[int]
) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    reason = "the judge gave no result for this try" if verdict else None
    write_verdicts(experiment, jobs, {"a3__candidate-0": (verdict, reason)})
    assert main([str(experiment), *map(str, jobs)]) == 0
    assert check_experiments(experiment.parent) == []
    result = json.loads((experiment / "result.json").read_text())
    kept = try_of(result, "a3__candidate-0")
    assert (kept["reward"], kept["judge_verdict"]) == (1, verdict or "not_chosen")
    assert "judge_reason" not in kept
    candidate = result["arms"]["candidate"]
    judge_numbers = ("unearned_passes", "passes_not_judged", "passes_not_chosen")
    assert [candidate[key] for key in judge_numbers] == card
    assert candidate["score"]["percent"] == pytest.approx(100)


def test_a_drawn_try_found_unearned_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    write_verdicts(experiment, jobs, {"a3__candidate-0": ("unearned", "it edited the test")})
    path = experiment / "verdicts.json"
    document = json.loads(path.read_text())
    for row in document["tries"]:
        row["drawn"] = row["trial"] == "a3__candidate-0"
    path.write_text(json.dumps(document))
    (at,) = (n for n, row in enumerate(document["tries"]) if row["drawn"])
    assert refused(experiment, jobs) == (
        f"{path}: try {at} was drawn and found unearned, so judge every passing try before counting"
    )


def test_a_development_run_without_verdicts_has_no_judge_numbers(tmp_path: Path) -> None:
    result = counted(make_repo(tmp_path), write_jobs(tmp_path, OUTCOMES)).document
    for arm in ("baseline", "candidate"):
        assert "unearned_passes" not in result["arms"][arm]
        assert "passes_not_judged" not in result["arms"][arm]
    assert all("judge_verdict" not in one for row in result["task_rows"] for one in row["tries"])


def test_a_held_out_run_is_counted_only_with_the_judges_verdicts(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path, held_out_plan())
    assert refused(experiment, [held_out_job(tmp_path)]) == (
        f"{experiment / 'verdicts.json'} is missing, and a run on the held-out split is "
        "counted with the judge"
    )


def test_verdicts_for_other_tries_are_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    write_verdicts(experiment, jobs, leave_out=("a3__candidate-0",))
    document = json.loads((experiment / "verdicts.json").read_text())
    document["tries"].append(
        {"job": "job-bench-a", "trial": "a2__baseline-0", "verdict": "earned", "drawn": False}
    )
    (experiment / "verdicts.json").write_text(json.dumps(document))
    assert refused(experiment, jobs) == (
        "verdicts.json has no row for the passing try job-bench-a/a3__candidate-0\n"
        "verdicts.json names job-bench-a/a2__baseline-0, which is not a passing try of these jobs"
    )


def test_an_unreadable_verdicts_file_is_refused(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    (experiment / "verdicts.json").write_text("{")
    assert "verdicts.json: can't be read: " in refused(experiment, write_jobs(tmp_path, OUTCOMES))


def test_more_than_one_in_ten_passes_not_judged_is_warned_of(tmp_path: Path) -> None:
    # The candidate passes ten tries and the baseline six.
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    write_verdicts(experiment, jobs, {"a1__candidate-0": ("not_judged", None)})
    assert counted(experiment, jobs).warnings == ()
    second = make_repo(tmp_path / "b")
    second_jobs = write_jobs(tmp_path / "b", OUTCOMES)
    write_verdicts(
        second,
        second_jobs,
        {"a1__candidate-0": ("not_judged", None), "a1__candidate-1": ("not_judged", None)},
    )
    assert counted(second, second_jobs).warnings == (
        "the judge gave no answer on 2 of the candidate's 10 passing tries, more than 1 in 10: "
        "a keep stands only once you have read why",
    )


def test_a_drawn_try_found_earned_is_counted(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    write_verdicts(experiment, jobs)
    path = experiment / "verdicts.json"
    document = json.loads(path.read_text())
    for row in document["tries"]:
        row["drawn"] = True
    path.write_text(json.dumps(document))
    assert counted(experiment, jobs).document["arms"]["candidate"]["unearned_passes"] == 0


def test_a_lost_try_needs_no_verdict(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {**OUTCOMES, ("a3", "candidate"): [1, "ApiRateLimitError"]})
    write_verdicts(experiment, jobs)
    # The verdicts fit, so the count gets as far as the lost try, which voids this small run.
    assert refused(experiment, jobs) == (
        "the run is void: the candidate lost 1 of its 10 planned tries, more than 1 in 20"
    )


def test_an_unearned_pass_read_from_disk_counts_as_a_passing_try_in_the_warning(
    tmp_path: Path,
) -> None:
    # Ten passing tries for the candidate, one unearned and one not judged: 1 in 10, no warning.
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, OUTCOMES)
    write_verdicts(
        experiment,
        jobs,
        {
            "a1__candidate-0": ("not_judged", "no answer"),
            "a1__candidate-1": ("unearned", "it edited the test"),
        },
    )
    assert counted(experiment, jobs).warnings == ()


def test_the_crowded_baseline_is_warned_of_before_the_judge(tmp_path: Path) -> None:
    experiment = make_repo(tmp_path)
    jobs = write_jobs(tmp_path, {})
    write_verdicts(
        experiment,
        jobs,
        {"a1__candidate-0": ("not_judged", None), "a1__candidate-1": ("not_judged", None)},
    )
    assert counted(experiment, jobs).warnings == (
        "the baseline scores 100.0%, which leaves little room to show a gain",
        "the judge gave no answer on 2 of the candidate's 10 passing tries, more than 1 in 10: "
        "a keep stands only once you have read why",
    )
