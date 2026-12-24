"""Count made-up runs whose tries were graded twice, and refuse every way they don't fit."""

import hashlib
import json
import shutil
from collections.abc import Callable, Sequence
from dataclasses import dataclass, replace
from pathlib import Path
from typing import Any

import pytest
from made_up_experiment import (
    COMMIT_OF_ARM,
    DEV_TASKS,
    digest_of,
    made_up_trial,
    make_repo,
    merge_to_main,
    plan_toml,
    record_lines,
    write_record,
)
from test_job_folder import MadeUpTrial, write_job
from test_second_grades import PATCH, image, save, tell_of_copies

from halter_harness.check_experiments import check_experiments
from halter_harness.graded_twice import main

ARM_OF = {"addition": "candidate", "alternative": "baseline"}


@dataclass(frozen=True)
class Grades:
    """How one made-up try was graded: in the run, at the first done, and at the end again.

    `first` is None for a try whose work stayed the same after the first done.
    """

    live: int = 1
    first: int | str | None = None
    end: int | str = 1
    end_again: int | str | None = None
    """The second grade of a copied container's end, when it is not the first one again."""


SAME = Grades()
FIXED = Grades(live=1, first=0, end=1)
BROKEN = Grades(live=0, first=1, end=0)
FAILED = Grades(live=0, end=0)


def twice_plan(alternative: bool = True) -> str:
    """The made-up comparison plan as one of a run graded twice."""
    plan = (
        plan_toml(kind='"graded-twice"', sandbox='"docker"')
        .replace('claim = "score"\n', "")
        .replace("[baseline]", "[alternative]")
        .replace("[candidate]", "[addition]")
    )
    if alternative:
        return plan
    before, _, after = plan.partition("[alternative]")
    named = 'alternative_result = "2027-01-01-finish-check"\n'
    return named + before + after[after.index("[addition]") :]


def record_with_a_first_done(commit: str) -> list[dict[str, Any]]:
    """A record whose line 2 is the first done, and one more reply that cost tokens after it."""
    lines = record_lines(commit)
    lines.insert(-1, lines[2])
    return [{"seq": number, **line} for number, line in enumerate(lines)]


def write_run(
    root: Path,
    grades: dict[tuple[str, str], list[Grades]],
    arms: list[str],
    tasks: Sequence[tuple[str, str]] = tuple(DEV_TASKS),
    copied: Sequence[str] = (),
) -> list[Path]:
    """Write the run's job of each benchmark and the jobs that graded its tries again.

    Tasks and arms not in `grades` pass twice and stay the same. The tries of a benchmark in
    `copied` kept copies of their containers in place of patches.
    """
    jobs = []
    for bench in sorted({task_bench for task_bench, _ in tasks}):
        tries = [
            (made_up_trial(task, ARM_OF[arm], number, graded.live), ARM_OF[arm], graded)
            for task_bench, task in tasks
            if task_bench == bench
            for arm in arms
            for number, graded in enumerate(grades.get((task, arm), [SAME, SAME]))
        ]
        job = write_job(root, [trial for trial, _, _ in tries], name=f"job-{bench}")
        (job / "config.json").write_text("{}")
        for trial, arm, graded in tries:
            write_record(job / trial.name / "agent", record_with_a_first_done(COMMIT_OF_ARM[arm]))
            if bench in copied:
                first = "end" if graded.first is None else "first"
                tell_of_copies(job / trial.name, first, "end", done_seq=2)
            else:
                patch = b"end\n" if graded.first is None else b"first\n"
                save(job / trial.name, first=patch, done_seq=2)
        if bench in copied:
            write_grades_of_copies(job, "end", tries)
            write_grades_of_copies(job, "first", [one for one in tries if one[2].first is not None])
            jobs.append(job)
            continue
        write_regrade(job, "end", {trial.name: graded.end for trial, _, graded in tries}, tries)
        firsts = {t.name: graded.first for t, _, graded in tries if graded.first is not None}
        if firsts:
            write_regrade(job, "first", firsts, tries)
        jobs.append(job)
    return jobs


def write_regrade(
    job: Path, part: str, outcomes: dict[str, Any], tries: list[tuple[MadeUpTrial, str, Grades]]
) -> None:
    """Write the job Harbor's regrade leaves for one of the folders to grade again."""
    source = job.parent / "second-grades" / job.name / part
    task_of = {trial.name: trial.task for trial, _, _ in tries}
    trials = [
        MadeUpTrial(
            name=f"again-{name}",
            task=task_of[name],
            digest=digest_of(task_of[name]),
            rewards=None if isinstance(outcome, str) else {"reward": outcome},
            exception=outcome if isinstance(outcome, str) else None,
            grades_again=source / name,
        )
        for name, outcome in outcomes.items()
    ]
    regrade = write_job(job.parent, trials, name=f"{job.name}-{part}")
    for name in outcomes:
        patch = regrade / f"again-{name}" / PATCH
        patch.parent.mkdir(parents=True)
        patch.write_bytes(f"{part}\n".encode())


def write_grades_of_copies(
    job: Path, part: str, tries: list[tuple[MadeUpTrial, str, Grades]]
) -> None:
    """Write the job that grades the copies of a job's containers: an end twice, a first once."""
    trials = []
    for trial, _, graded in tries:
        again = graded.end if graded.end_again is None else graded.end_again
        for number, grade in enumerate([graded.end, again] if part == "end" else [graded.first]):
            trials.append(
                MadeUpTrial(
                    name=f"{trial.task}__{part}-{trial.name}-{number}",
                    task=trial.task,
                    agent="nop",
                    rewards=None if isinstance(grade, str) else {"reward": grade or 0},
                    exception=grade if isinstance(grade, str) else None,
                    task_folder=f"{trial.name}@{image(part).removeprefix('sha256:')}",
                )
            )
    if trials:
        write_job(job.parent, trials, name=f"{job.name}-{part}")


@dataclass
class Run:
    """A made-up experiment with its finished jobs."""

    experiment: Path
    jobs: list[Path]

    def count(self) -> int:
        return main([str(self.experiment), *map(str, self.jobs)])

    def result(self) -> dict[str, Any]:
        assert self.count() == 0
        document: dict[str, Any] = json.loads((self.experiment / "graded-twice.json").read_text())
        return document


def make_run(root: Path, grades: dict[tuple[str, str], list[Grades]] | None = None) -> Run:
    return Run(make_repo(root, twice_plan()), write_run(root, grades or {}, list(ARM_OF)))


GAINING = {
    ("a1", "addition"): [FIXED, SAME],
    ("b1", "addition"): [FIXED, FIXED],
    ("b2", "addition"): [FAILED, BROKEN],
    ("a2", "alternative"): [FIXED, SAME],
}


def test_a_run_gives_what_each_arm_gained_after_the_first_done(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path, GAINING)
    result = run.result()
    # Development tasks are looked at anyway, so a broken try gets no warning there.
    assert "warning" not in capsys.readouterr().out
    told = {
        (one["said_done"], one["end_reason"]) for row in result["task_rows"] for one in row["tries"]
    }
    assert told == {(True, "completed")}

    addition, alternative = result["arms"]["addition"], result["arms"]["alternative"]
    # Five tasks of two tries: +50 on a1, +100 on b1 and -50 on b2.
    assert addition["gain"]["estimate"] == pytest.approx(20)
    assert addition["first_percent"] == pytest.approx(100 * (0.5 + 1 + 1 + 0 + 0.5) / 5)
    assert addition["end_percent"] == pytest.approx(100 * (1 + 1 + 1 + 1 + 0) / 5)
    assert alternative["gain"]["estimate"] == pytest.approx(10)
    assert (addition["tries"], addition["lost"], addition["changed"]) == (10, 0, 4)
    assert addition["fixed"] == ["a1__candidate-0", "b1__candidate-0", "b1__candidate-1"]
    assert addition["broken"] == ["b2__candidate-1"]
    assert [entry["benchmark"] for entry in addition["gain"]["per_benchmark"]] == [
        "bench-a",
        "bench-b",
    ]
    assert result["same_state"] == {"tries": 20, "differing": [], "copies_unlike_live": []}
    assert result["decision"] == {
        "outcome": "goes-on",
        "ranges_above_zero": False,
        "big_enough": True,
        "beats_alternative": True,
        "alternative_gain": pytest.approx(10),
    }
    assert result["manifests"]["addition"]["commit"] == COMMIT_OF_ARM["candidate"]
    assert result["manifests"]["alternative"]["commit"] == COMMIT_OF_ARM["baseline"]
    assert check_experiments(run.experiment.parent) == []


def make_copied_run(root: Path, grades: dict[tuple[str, str], list[Grades]]) -> Run:
    """A run whose second benchmark is graded in its containers."""
    jobs = write_run(root, grades, list(ARM_OF), copied=["bench-b"])
    return Run(make_repo(root, twice_plan()), jobs)


def test_tries_graded_from_copies_count_like_those_graded_from_patches(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    for name in ("patches", "copies"):
        (tmp_path / name).mkdir()
    from_patches = make_run(tmp_path / "patches", GAINING).result()
    run = make_copied_run(tmp_path / "copies", GAINING)
    from_copies = run.result()

    assert from_copies["arms"] == from_patches["arms"]
    assert from_copies["decision"] == from_patches["decision"]
    assert from_copies["same_state"] == {"tries": 20, "differing": [], "copies_unlike_live": []}
    again = {
        row["benchmark"]: {one.get("end_again_reward") for one in row["tries"]}
        for row in from_copies["task_rows"]
        if row["task"] in ("a2", "b1")
    }
    assert again == {"bench-a": {None}, "bench-b": {1}}
    assert "holds no running processes" not in capsys.readouterr().out
    assert check_experiments(run.experiment.parent) == []


def test_a_try_whose_copies_miss_what_the_run_had_is_named_and_does_not_stop_the_run(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    needs_a_server = Grades(live=1, first=0, end=0)
    result = make_copied_run(tmp_path, {("b1", "addition"): [needs_a_server] * 2}).result()

    named = ["b1__candidate-0", "b1__candidate-1"]
    assert result["same_state"] == {"tries": 20, "differing": [], "copies_unlike_live": named}
    told = capsys.readouterr().out
    assert "holds no running processes" in told
    assert ", ".join(named) in told


def test_copies_of_one_end_that_are_graded_differently_too_often_refuse_the_run(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    unsteady = Grades(live=1, end=1, end_again=0)
    run = make_copied_run(tmp_path, {("b1", "addition"): [unsteady, SAME]})

    assert run.count() == 1
    assert "grading twice is not ready: 1 of 20 tries" in capsys.readouterr().err


def change_task_folder(trial: Path, change: Callable[[str], str]) -> None:
    result = json.loads((trial / "result.json").read_text())
    task = result["config"]["task"]
    task["path"] = change(task["path"])
    (trial / "result.json").write_text(json.dumps(result))


def change_agent(trial: Path) -> None:
    result = json.loads((trial / "result.json").read_text())
    result["agent_info"]["name"] = "oracle"
    (trial / "result.json").write_text(json.dumps(result))


@pytest.mark.parametrize(
    ("change", "reason"),
    [
        (
            lambda trial: change_task_folder(trial, lambda path: path[:-64] + "0" * 64),
            "graded another copy than b1__candidate-0 kept",
        ),
        (
            lambda trial: change_task_folder(trial, lambda path: path.replace("-0@", "-1@")),
            "grades b1__candidate-0 1 times, not 2",
        ),
        (
            lambda trial: change_task_folder(trial, lambda path: path.replace("-0@", "-1@")),
            "grades b1__candidate-1 3 times, not 2",
        ),
        (change_agent, "ran oracle on the copy of b1__candidate-0 before it was graded"),
    ],
)
def test_a_grading_of_another_copy_is_refused(
    tmp_path: Path,
    change: Callable[[Path], None],
    reason: str,
    capsys: pytest.CaptureFixture[str],
) -> None:
    run = make_copied_run(tmp_path, {})
    change(run.jobs[1].with_name("job-bench-b-end") / "b1__end-b1__candidate-0-0")

    assert run.count() == 1
    assert reason in capsys.readouterr().err


@pytest.mark.parametrize("grading", ["first", "end", "end_again"])
def test_a_try_with_one_of_its_gradings_lost_is_lost(
    tmp_path: Path, grading: str, capsys: pytest.CaptureFixture[str]
) -> None:
    lost = replace(FIXED, **{grading: "EnvironmentStartTimeoutError"})
    run = make_copied_run(tmp_path, {("b1", "addition"): [lost, SAME]})

    assert run.count() == 1
    assert "the addition lost 1 of its 10 planned tries" in capsys.readouterr().err


def test_the_cost_by_the_first_done_leaves_out_what_came_after(tmp_path: Path) -> None:
    result = make_run(tmp_path).result()

    # At the plan's prices each reply cost 0.0016, and the failed call before them 0.00005.
    cost = result["arms"]["addition"]["cost"]
    assert cost["first_usd"] == pytest.approx(10 * 0.00165)
    assert cost["end_usd"] == pytest.approx(10 * 0.00325)
    assert cost["extra_percent"] == pytest.approx(100 * 0.0016 / 0.00165)


def test_a_helper_that_looked_at_the_work_counts_in_the_cost_after_the_first_done(
    tmp_path: Path,
) -> None:
    run = make_run(tmp_path)
    lines = record_with_a_first_done(COMMIT_OF_ARM["candidate"])
    usage = {**dict.fromkeys(lines[2]["usage"], 0), "output_tokens": 70}
    looked = [
        {"type": "helper_started", "helper": 1, "role": "inspector"},
        {"type": "helper_ended", "helper": 1, "used": {"usage": usage, "cost_usd": 0.004}},
    ]
    record = [*lines[:3], *looked, *lines[3:]]
    trial = run.jobs[0] / "a1__candidate-0" / "agent"
    shutil.rmtree(trial / "halter")
    write_record(trial, [{**line, "seq": number} for number, line in enumerate(record)])

    cost = run.result()["arms"]["addition"]["cost"]
    assert cost["first_usd"] == pytest.approx(10 * 0.00165)
    assert cost["end_usd"] == pytest.approx(10 * 0.00325 + 0.004)


def test_a_result_is_never_written_over(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    run = make_run(tmp_path)
    run.result()

    assert run.count() == 1
    assert "never written over" in capsys.readouterr().err


def test_a_run_whose_second_grades_of_one_state_differ_too_often_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    flips = Grades(live=1, end=0)
    run = make_run(tmp_path, {("a1", "addition"): [flips, SAME]})

    assert run.count() == 1
    told = capsys.readouterr().err
    assert "grading twice is not ready: 1 of 20 tries" in told
    assert "a1__candidate-0" in told
    assert not (run.experiment / "graded-twice.json").exists()


@pytest.mark.parametrize(
    ("arm", "with_patch"), [("addition", True), ("addition", False), ("alternative", True)]
)
def test_a_try_whose_second_grading_failed_is_lost_and_too_many_make_the_run_void(
    tmp_path: Path, arm: str, with_patch: bool, capsys: pytest.CaptureFixture[str]
) -> None:
    lost = Grades(end="RegradeError")
    run = make_run(tmp_path, {("a1", arm): [lost, SAME]})
    if not with_patch:
        # Harbor gives up on such a try before it copies what it should grade.
        (run.jobs[0].with_name("job-bench-a-end") / "again-a1__candidate-0" / PATCH).unlink()

    assert run.count() == 1
    assert f"the {arm} lost 1 of its 10 planned tries" in capsys.readouterr().err


def test_a_second_grading_of_another_patch_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path, GAINING)
    graded = run.jobs[0].with_name("job-bench-a-first") / "again-a1__candidate-0"
    (graded / PATCH).write_bytes(b"another\n")

    assert run.count() == 1
    assert "graded another patch than a1__candidate-0 saved" in capsys.readouterr().err


def test_a_second_grading_by_another_version_of_the_task_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path, GAINING)
    folder = run.jobs[0].with_name("job-bench-a-end") / "again-a1__candidate-0"
    lock = folder / "lock.json"
    lock.write_text(lock.read_text().replace(digest_of("a1"), digest_of("a2")))

    assert run.count() == 1
    assert "graded a1__candidate-0 with another task digest" in capsys.readouterr().err


def test_a_try_without_its_second_grade_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path, GAINING)
    shutil.rmtree(run.jobs[0].with_name("job-bench-a-first"))

    assert run.count() == 1
    assert "job-bench-a-first" in capsys.readouterr().err


def test_a_second_grading_of_a_try_it_was_not_asked_for_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path, GAINING)
    # The work of a1 did not change after all, so it has no first state to grade.
    save(run.jobs[0] / "a1__candidate-0", first=b"end\n", done_seq=2)

    assert run.count() == 1
    assert "grades a1__candidate-0, which it should not" in capsys.readouterr().err


@pytest.mark.parametrize("with_patch", [True, False])
def test_a_try_without_a_first_state_counts_as_lost(
    tmp_path: Path, with_patch: bool, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path)
    trial = run.jobs[0] / "a1__candidate-0"
    save(trial, first=b"first\n", done_seq=2, problem="a made-up problem")
    if not with_patch:
        # Then it could not be graded again either.
        (trial / PATCH).unlink()
        ends = run.jobs[0].with_name("job-bench-a-end")
        shutil.rmtree(ends / "again-a1__candidate-0")
        lock = json.loads((ends / "lock.json").read_text())
        lock["trials"].pop()
        (ends / "lock.json").write_text(json.dumps(lock))

    assert run.count() == 1
    assert "the addition lost 1 of its 10 planned tries" in capsys.readouterr().err


def test_a_plan_that_was_not_merged_is_refused(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path)
    with (run.experiment / "plan.toml").open("a") as file:
        file.write("# changed\n")

    assert run.count() == 1
    assert "differs from the copy on origin/main" in capsys.readouterr().err


def test_a_comparison_is_not_counted_as_graded_twice(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert main([str(make_repo(tmp_path)), str(tmp_path)]) == 1
    assert "is not the plan of a run graded twice" in capsys.readouterr().err


def test_an_addition_alone_is_held_against_the_earlier_result(tmp_path: Path) -> None:
    first = make_run(tmp_path / "first", GAINING)
    first.result()
    experiment = make_repo(tmp_path, twice_plan(alternative=False))
    earlier = experiment.parent / "2027-01-01-finish-check"
    shutil.copytree(first.experiment, earlier)
    merge_to_main(experiment.parent.parent)
    grades = {("a1", "addition"): [FIXED, SAME]}
    run = Run(experiment, write_run(tmp_path, grades, ["addition"]))

    result = run.result()
    assert set(result["arms"]) == {"addition"}
    assert result["decision"]["alternative_gain"] == pytest.approx(10)
    # Ten points against ten: a tie does not beat the alternative.
    assert result["decision"]["beats_alternative"] is False
    assert result["decision"]["outcome"] == "stops"
    assert check_experiments(experiment.parent) == []


def run_against_an_earlier_one(root: Path, change: Callable[[Path], None]) -> Run:
    """A run of the addition alone, with the earlier experiment it names changed and merged."""
    first = make_run(root / "first", GAINING)
    first.result()
    experiment = make_repo(root, twice_plan(alternative=False))
    earlier = experiment.parent / "2027-01-01-finish-check"
    shutil.copytree(first.experiment, earlier)
    change(earlier)
    merge_to_main(experiment.parent.parent)
    return Run(experiment, write_run(root, {}, ["addition"]))


@pytest.mark.parametrize(
    ("line", "other"),
    [
        ('id = "example-model-1"', 'id = "other-model"'),
        ('provider = "example-provider"', 'provider = "other-provider"'),
        ('snapshot = "example-model-1-2027-01-01"', 'snapshot = "example-model-1-2026-01-01"'),
    ],
)
def test_an_earlier_result_on_another_model_does_not_stand_in(
    tmp_path: Path, line: str, other: str, capsys: pytest.CaptureFixture[str]
) -> None:
    def change(earlier: Path) -> None:
        plan = (earlier / "plan.toml").read_text()
        assert line in plan
        (earlier / "plan.toml").write_text(plan.replace(line, other))

    assert run_against_an_earlier_one(tmp_path, change).count() == 1
    assert "2027-01-01-finish-check: measured the alternative on " in capsys.readouterr().err


@pytest.mark.parametrize("arms", [None, [], {}])
def test_a_malformed_earlier_result_is_refused(
    tmp_path: Path, arms: object, capsys: pytest.CaptureFixture[str]
) -> None:
    def change(earlier: Path) -> None:
        result = json.loads((earlier / "graded-twice.json").read_text())
        (earlier / "graded-twice.json").write_text(json.dumps({**result, "arms": arms}))

    assert run_against_an_earlier_one(tmp_path, change).count() == 1
    assert "2027-01-01-finish-check/graded-twice.json: arms" in capsys.readouterr().err


def test_an_earlier_experiment_without_a_result_does_not_stand_in(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = run_against_an_earlier_one(tmp_path, lambda _: None)
    (run.experiment.parent / "2027-01-01-finish-check" / "graded-twice.json").unlink()

    assert run.count() == 1
    assert "2027-01-01-finish-check" in capsys.readouterr().err


def test_the_checker_reports_an_earlier_experiment_that_is_gone(tmp_path: Path) -> None:
    run = run_against_an_earlier_one(tmp_path, lambda _: None)
    run.result()
    shutil.rmtree(run.experiment.parent / "2027-01-01-finish-check")

    (problem,) = check_experiments(run.experiment.parent)
    assert "holds no gain of the alternative" in problem


def test_an_earlier_result_without_an_alternative_does_not_stand_in(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    def change(earlier: Path) -> None:
        result = json.loads((earlier / "graded-twice.json").read_text())
        del result["arms"]["alternative"]
        (earlier / "graded-twice.json").write_text(json.dumps(result))

    assert run_against_an_earlier_one(tmp_path, change).count() == 1
    assert "holds no gain of the alternative: it had none" in capsys.readouterr().err


@pytest.mark.parametrize("file", ["plan.toml", "graded-twice.json"])
def test_an_earlier_result_that_was_not_merged_does_not_stand_in(
    tmp_path: Path, file: str, capsys: pytest.CaptureFixture[str]
) -> None:
    run = run_against_an_earlier_one(tmp_path, lambda _: None)
    with (run.experiment.parent / "2027-01-01-finish-check" / file).open("a") as opened:
        opened.write("\n")

    assert run.count() == 1
    told = capsys.readouterr().err
    assert f"2027-01-01-finish-check/{file} differs from the copy on origin/main" in told


def write_verdicts(run: Run, unearned: str = "", not_judged: Sequence[str] = ()) -> None:
    """Write a verdict on every passing try of the run: earned, but for the tries named."""
    verdicts = [
        {
            "job": job.name,
            "trial": folder.name,
            "verdict": {unearned: "unearned", **dict.fromkeys(not_judged, "not_judged")}.get(
                folder.name, "earned"
            ),
            "reason": "It copied the answer.",
            "drawn": False,
        }
        for job in run.jobs
        for folder in sorted(job.iterdir())
        if folder.is_dir()
        and json.loads((folder / "result.json").read_text())["verifier_result"]["rewards"]
        == {"reward": 1}
    ]
    (run.experiment / "verdicts.json").write_text(json.dumps({"tries": verdicts}))


def test_a_pass_the_judge_found_unearned_counts_as_failed_at_both_points(tmp_path: Path) -> None:
    run = make_run(tmp_path, {("a1", "addition"): [FIXED, SAME]})
    write_verdicts(run, unearned="a1__candidate-0")

    result = run.result()
    assert result["arms"]["addition"]["fixed"] == []
    assert result["arms"]["addition"]["end_percent"] == pytest.approx(90)
    assert result["same_state"]["differing"] == []
    (row,) = [r for r in result["task_rows"] if (r["task"], r["arm"]) == ("a1", "addition")]
    assert row["tries"][0]["judge_reason"] == "It copied the answer."


def test_a_grade_the_grader_did_not_repeat_shows_also_when_the_judge_took_the_pass_away(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    run = make_run(tmp_path, {("a1", "addition"): [Grades(live=1, end=0), SAME]})
    write_verdicts(run, unearned="a1__candidate-0")

    assert run.count() == 1
    assert "grading twice is not ready: 1 of 20 tries" in capsys.readouterr().err


def test_a_held_out_run_of_the_addition_alone_is_counted_and_tells_what_nobody_judged(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    first = make_run(tmp_path / "first")
    first.result()
    plan = twice_plan(alternative=False).replace('split = "dev"', 'split = "held-out"')
    experiment = make_repo(tmp_path, plan)
    split = experiment.parent / "splits" / "example-pool.json"
    split.write_text(split.read_text().replace('"dev"', '"held-out"'))
    shutil.copytree(first.experiment, experiment.parent / "2027-01-01-finish-check")
    merge_to_main(experiment.parent.parent)
    every_task = [("bench-a", "a4"), *DEV_TASKS]
    run = Run(experiment, write_run(tmp_path, GAINING, ["addition"], tasks=every_task))
    write_verdicts(run, not_judged=["a1__candidate-0", "a2__candidate-0"])
    capsys.readouterr()

    result = run.result()
    assert result["decision"]["outcome"] == "not-kept"
    told = capsys.readouterr().out
    assert "the judge gave no answer on 2 of the addition's 10 passing tries" in told
    assert "passed at the first done and then failed: b2__candidate-1" in told
    verdicts = [one.get("judge_verdict") for row in result["task_rows"] for one in row["tries"]]
    assert sorted(map(str, verdicts)) == ["None"] * 2 + ["earned"] * 8 + ["not_judged"] * 2


def test_a_held_out_run_is_not_counted_without_the_judge(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    experiment = make_repo(tmp_path, twice_plan().replace('split = "dev"', 'split = "held-out"'))
    jobs = write_run(tmp_path, {}, list(ARM_OF), tasks=[("bench-a", "a4")])

    assert Run(experiment, jobs).count() == 1
    assert "a held-out run is counted with the judge" in capsys.readouterr().err


@pytest.mark.parametrize(
    ("change", "problem"),
    [
        (lambda result: result["arms"]["addition"]["gain"].update(estimate=30.0), "gain/estimate"),
        (lambda result: result["decision"].update(outcome="stops"), "decision/outcome"),
        (lambda result: result["task_rows"].pop(), "has no row for bench-b/b2"),
        (lambda result: result["tool"].update(bootstrap_seed=1), "its seed and draws"),
        (lambda result: result.pop("decision"), "'decision' is a required property"),
        (lambda result: result["manifests"].pop("alternative"), "holds other arms than the plan"),
        (
            lambda result: result["manifests"]["addition"].update(commit="9" * 40),
            "the addition ran another commit",
        ),
    ],
)
def test_the_checker_finds_a_changed_result(tmp_path: Path, change: Any, problem: str) -> None:
    run = make_run(tmp_path, GAINING)
    result = run.result()
    change(result)
    (run.experiment / "graded-twice.json").write_text(json.dumps(result))

    assert problem in "\n".join(check_experiments(run.experiment.parent))


def test_a_comparison_can_not_have_the_result_of_a_run_graded_twice(tmp_path: Path) -> None:
    run = make_run(tmp_path, GAINING)
    result = run.result()
    plan = (Path(__file__).parent / "fixtures" / "plan.toml").read_bytes()
    (run.experiment / "plan.toml").write_bytes(plan)
    result["plan_sha256"] = hashlib.sha256(plan).hexdigest()
    (run.experiment / "graded-twice.json").write_text(json.dumps(result))

    (problem,) = check_experiments(run.experiment.parent)
    assert "only the plan of a run graded twice can have it" in problem
