"""Sort made-up jobs' trials by task and arm, and refuse what the plan didn't plan."""

from pathlib import Path

import pytest
from made_up_experiment import made_up_trial, split_document, write_jobs
from test_job_folder import write_job

from halter_harness.job_folder import Job, read_job
from halter_harness.job_trials import SortedTrials, sorted_trials
from halter_harness.paired_tasks import Arm
from halter_harness.planned_tasks import PlannedTask, planned_tasks

TASKS = planned_tasks(split_document(), "dev", None)
ARMS = {"halter-baseline": Arm.BASELINE, "halter-candidate": Arm.CANDIDATE}


def read(folders: list[Path]) -> list[Job]:
    jobs = [read_job(folder) for folder in folders]
    assert all(isinstance(job, Job) for job in jobs), jobs
    return jobs  # type: ignore[return-value]


def sort(jobs: list[Job], tasks: tuple[PlannedTask, ...] = TASKS) -> SortedTrials | list[str]:
    return sorted_trials(jobs, tasks, ARMS, 2)


def problems_of(jobs: list[Job], tasks: tuple[PlannedTask, ...] = TASKS) -> str:
    found = sort(jobs, tasks)
    assert isinstance(found, list), found
    return "\n".join(found)


def test_each_planned_task_and_arm_gets_its_tries_and_each_job_its_benchmark(
    tmp_path: Path,
) -> None:
    found = sort(read(write_jobs(tmp_path, {}, with_records=False)))
    assert isinstance(found, SortedTrials), found
    assert set(found.by_task_and_arm) == {(task, arm) for task in TASKS for arm in Arm}
    a1 = found.by_task_and_arm[(TASKS[0], Arm.CANDIDATE)]
    assert sorted(trial.trial_name for trial in a1) == ["a1__candidate-0", "a1__candidate-1"]
    assert [(entry.job.name, entry.benchmark) for entry in found.jobs] == [
        ("job-bench-a", "bench-a"),
        ("job-bench-b", "bench-b"),
    ]
    assert found.harbor_version == "0.28.0"


def test_a_trial_of_a_task_outside_the_plan_is_refused(tmp_path: Path) -> None:
    jobs = write_jobs(tmp_path, {}, with_records=False)
    extra = write_job(tmp_path, [made_up_trial("a4", "baseline", 0, 1)], name="job-extra")
    assert "a4__baseline-0 ran a4, which is not one of the plan's tasks" in problems_of(
        read([*jobs, extra])
    )


@pytest.mark.parametrize("planned_digit", ["0", "f"])
def test_a_trial_with_another_digest_is_refused(tmp_path: Path, planned_digit: str) -> None:
    jobs = read(write_jobs(tmp_path, {}, with_records=False))
    tasks = tuple(
        PlannedTask(t.benchmark, t.name, "sha256:" + planned_digit * 64, t.project)
        if t.name == "b2"
        else t
        for t in TASKS
    )
    found = problems_of(jobs, tasks)
    assert "b2__baseline-0 ran b2 with another digest than the split file's" in found


def test_a_trial_of_an_unknown_agent_is_refused(tmp_path: Path) -> None:
    jobs = read(write_jobs(tmp_path, {}, with_records=False))
    found = sorted_trials(jobs, TASKS, {"halter-baseline": Arm.BASELINE}, 2)
    assert isinstance(found, list)
    assert "a1__candidate-0 ran agent halter-candidate, which is neither arm (halter-baseline)" in (
        "\n".join(found)
    )


def test_a_missing_or_extra_try_is_refused(tmp_path: Path) -> None:
    outcomes: dict[tuple[str, str], list[int | str]] = {
        ("a2", "candidate"): [1],
        ("b1", "baseline"): [1, 0, 1],
    }
    found = problems_of(read(write_jobs(tmp_path, outcomes, with_records=False)))
    assert "bench-a/a2 has 1 tries of the candidate, the plan 2" in found
    assert "bench-b/b1 has 3 tries of the baseline, the plan 2" in found


def test_a_planned_task_with_no_job_is_refused(tmp_path: Path) -> None:
    jobs = read(write_jobs(tmp_path, {}, with_records=False))[:1]
    found = problems_of(jobs)
    assert "bench-b/b1 has 0 tries of the baseline, the plan 2" in found


def test_a_job_spanning_two_benchmarks_is_refused(tmp_path: Path) -> None:
    trials = [made_up_trial("a1", "baseline", 0, 1), made_up_trial("b1", "baseline", 0, 1)]
    found = problems_of(read([write_job(tmp_path, trials, name="mixed")]))
    assert "mixed: holds tasks of 2 benchmarks, not one" in found


def test_a_job_with_no_planned_task_is_refused(tmp_path: Path) -> None:
    trials = [made_up_trial("a4", "baseline", 0, 1)]
    found = problems_of(read([write_job(tmp_path, trials, name="stray")]))
    assert "stray: holds tasks of 0 benchmarks, not one" in found


def test_two_jobs_of_one_benchmark_are_refused(tmp_path: Path) -> None:
    jobs = write_jobs(tmp_path, {}, with_records=False)
    again = write_job(tmp_path, [made_up_trial("a1", "baseline", 9, 1)], name="job-again")
    found = problems_of(read([*jobs, again]))
    assert "job-again: ran bench-a, which job-bench-a ran as well" in found


def test_tasks_sharing_a_name_across_benchmarks_are_refused(tmp_path: Path) -> None:
    jobs = read(write_jobs(tmp_path, {}, with_records=False))
    twin = PlannedTask("bench-b", "a1", "sha256:" + "e" * 64, "proj-9")
    assert "the plan's tasks share the name a1 across benchmarks" in problems_of(
        jobs, (*TASKS, twin)
    )


def test_jobs_of_two_harbor_versions_are_refused(tmp_path: Path) -> None:
    first, second = read(write_jobs(tmp_path, {}, with_records=False))
    newer = Job(second.name, second.lock_sha256, "0.29.0", second.trials)
    assert "the jobs ran Harbor versions 0.28.0, 0.29.0, not one" in problems_of([first, newer])
    unnamed = Job(second.name, second.lock_sha256, None, second.trials)
    assert "job-bench-b: its lock names no Harbor version" in problems_of([first, unnamed])


def test_every_bad_job_is_named_not_only_the_first(tmp_path: Path) -> None:
    mixed = [made_up_trial("a1", "baseline", 0, 1), made_up_trial("b1", "baseline", 0, 1)]
    first = write_job(tmp_path, mixed, name="mixed-1")
    second = write_job(tmp_path, mixed, name="mixed-2")
    found = problems_of(read([first, second]))
    assert "mixed-1: holds tasks of 2 benchmarks" in found
    assert "mixed-2: holds tasks of 2 benchmarks" in found


def test_every_repeat_of_a_benchmark_is_named(tmp_path: Path) -> None:
    jobs = write_jobs(tmp_path, {}, with_records=False)
    again = [
        write_job(tmp_path, [made_up_trial("a1", "baseline", n, 1)], name=f"again-{n}")
        for n in (8, 9)
    ]
    found = problems_of(read([*jobs, *again]))
    assert "again-8: ran bench-a, which job-bench-a ran as well" in found
    assert "again-9: ran bench-a, which job-bench-a ran as well" in found
