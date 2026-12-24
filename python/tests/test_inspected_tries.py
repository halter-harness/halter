"""Check which finished tries are chosen for the inspector, and what is kept of each."""

import json
from dataclasses import replace
from pathlib import Path

import pytest
from test_job_folder import MadeUpTrial, write_job
from test_mini_swe_record import TRACE

from halter_harness.inspected_tries import (
    CHOOSE,
    READ,
    ChosenTry,
    NotChosen,
    choose,
    folder_of,
    main,
    read_tries,
    write_tries,
)
from halter_harness.job_folder import Job, Trial, read_job

OTHER_DIGEST = "sha256:" + "b" * 64


def finished(
    tmp_path: Path, grades: dict[str, str], agent: str = "halter-baseline", name: str = "job"
) -> Path:
    """A finished job of `agent`: for each task one letter for each try, `x` for a failed one, `.`
    for a passed one and `?` for one with no grade."""
    trials = [
        MadeUpTrial(
            name=f"{task.rsplit('/')[-1]}__{place}",
            task=task,
            agent=agent,
            rewards=None if letter == "?" else {"reward": int(letter == ".")},
            exception="ApiRateLimitError" if letter == "?" else None,
        )
        for task, letters in grades.items()
        for place, letter in enumerate(letters)
    ]
    job = write_job(tmp_path, trials, name=name)
    for trial in trials:
        folder = job / trial.name
        patch = folder / "artifacts/logs/artifacts/model.patch"
        patch.parent.mkdir(parents=True)
        patch.write_text(f"diff of {trial.name}\n")
        if agent == "mini-swe-agent":
            trace = folder / "agent/trajectory.json"
            trace.parent.mkdir(parents=True, exist_ok=True)
            trace.write_text(json.dumps(TRACE))
        else:
            record = folder / "agent/halter/s1/record.jsonl"
            record.parent.mkdir(parents=True)
            record.write_text(f'{{"of": "{trial.name}"}}\n')
    return job


def trials_of(job: Path) -> list[Trial]:
    """The trials of a finished job."""
    read = read_job(job)
    assert isinstance(read, Job), read
    return list(read.trials)


def chosen_from(tmp_path: Path, grades: dict[str, str], seed: str = "s") -> list[ChosenTry]:
    """The tries chosen from one job."""
    return [one for one, _ in choose(trials_of(finished(tmp_path, grades)), seed)]


def test_every_failed_try_is_taken_and_as_many_passed_ones_of_the_same_tasks(
    tmp_path: Path,
) -> None:
    """A task nobody failed is left out. Where a task has too few, others give more."""
    chosen = chosen_from(tmp_path, {"a": "xxx.", "b": "x....", "c": "....", "d": "?x.."})
    grades = {
        task: "".join(".x"[not one.passed] for one in chosen if one.task == task)
        for task in ("a", "b", "c", "d")
    }
    assert grades["a"] == "xxx."
    assert grades["c"] == ""
    assert grades["b"].startswith("x.")
    assert grades["d"].startswith("x.")
    assert sum(one.passed for one in chosen) == 5
    assert [one.number for one in chosen if one.task == "a"] == [1, 2, 3, 4]


def test_a_try_that_left_no_work_is_not_taken(tmp_path: Path) -> None:
    """There is nothing to rebuild."""
    job = finished(tmp_path, {"a": "xx.."})
    (job / "a__0/artifacts/logs/artifacts/model.patch").write_text("")
    (job / "a__2/artifacts/logs/artifacts/model.patch").unlink()
    names = [one.trial for one, _ in choose(trials_of(job), "s")]
    assert names == ["a__1", "a__3"]


def test_the_halves_share_no_task_and_hold_about_as_many_failed_tries(tmp_path: Path) -> None:
    """Whatever the seed. The same seed gives the same tries, and another one others."""
    job = finished(
        tmp_path, {"a": "xxxx....", "b": "x..", "c": "xxxx....", "d": "x...", "e": "x.."}
    )
    trials = trials_of(job)
    draws = {seed: [one for one, _ in choose(trials, seed)] for seed in "12345678"}
    for chosen in draws.values():
        halves = {half: {one.task for one in chosen if one.half == half} for half in (CHOOSE, READ)}
        assert halves[CHOOSE].isdisjoint(halves[READ])
        for tasks in halves.values():
            assert len(tasks & {"a", "c"}) == 1
            assert len(tasks & {"b", "d"}) == 1
    assert len({str(chosen) for chosen in draws.values()}) > 1
    again = [one for one, _ in choose(list(reversed(trials)), "1")]
    assert again == draws["1"]


def test_too_few_passed_tries_or_two_versions_of_a_task_are_refused(tmp_path: Path) -> None:
    """Neither gives a fair count."""
    trials = trials_of(finished(tmp_path, {"a": "xxxx", "b": "x...."}))
    with pytest.raises(NotChosen, match="1 passed tries too few"):
        choose(trials, "s")
    changed = [replace(trials[0], task_digest=OTHER_DIGEST), *trials[1:]]
    with pytest.raises(NotChosen, match="two versions: a"):
        choose(changed, "s")


def test_what_is_written_can_be_read_again(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """Each try has a folder with its record and its changes."""
    jobs = [
        finished(tmp_path, {"org/a": "x."}, name="own"),
        finished(tmp_path, {"org/a": "x."}, agent="mini-swe-agent", name="other"),
    ]
    out = tmp_path / "tries"
    assert main([str(job) for job in jobs] + ["--seed", "s", "--out", str(out)]) == 0
    assert "2 failed and 2 passed tries of 1 tasks" in capsys.readouterr().out
    tries = read_tries(out)
    assert [(one.agent, one.passed) for one in tries[:2]] == [
        ("mini-swe-agent", False),
        ("halter-baseline", False),
    ]
    other, own = (one.folder(out) for one in tries[:2])
    assert own == folder_of(out, "a", 2)
    assert (own / "record.jsonl").read_text() == '{"of": "a__0"}\n'
    assert (own / "changes.patch").read_text() == "diff of a__0\n"
    first = json.loads((other / "record.jsonl").read_text().splitlines()[0])
    assert first["type"] == "session_started"


def test_a_job_named_twice_is_refused(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    """Each of its tries would be inspected and counted twice."""
    job = str(finished(tmp_path, {"org/a": "x."}, name="own"))
    out = tmp_path / "tries"
    assert main([job, job, "--seed", "s", "--out", str(out)]) == 1
    assert "named twice: own" in capsys.readouterr().err
    assert not out.exists()


def test_a_try_that_can_not_be_read_leaves_nothing(tmp_path: Path) -> None:
    """A half-written folder would pass for the whole."""
    job = finished(tmp_path, {"a": "x."})
    chosen = choose(trials_of(job), "s")
    out = tmp_path / "tries"
    record = job / "a__0/agent/halter/s1/record.jsonl"
    elsewhere = tmp_path / "elsewhere.jsonl"
    record.rename(elsewhere)
    record.symlink_to(elsewhere)
    with pytest.raises(NotChosen, match="a__0: record.jsonl"):
        write_tries(chosen, out)
    record.unlink()
    with pytest.raises(NotChosen, match="0 records"):
        write_tries(chosen, out)
    for name in ("s1", "s2"):
        kept = job / f"a__0/agent/halter/{name}/record.jsonl"
        kept.parent.mkdir(exist_ok=True)
        kept.write_text("{}\n")
    with pytest.raises(NotChosen, match="2 records"):
        write_tries(chosen, out)
    assert not out.exists()


def test_a_trace_of_another_shape_is_named(tmp_path: Path) -> None:
    job = finished(tmp_path, {"a": "x."}, agent="mini-swe-agent")
    (job / "a__0/agent/trajectory.json").write_text("{}")
    with pytest.raises(NotChosen, match="a__0: trajectory.json: it is no trace"):
        write_tries(choose(trials_of(job), "s"), tmp_path / "tries")


def test_a_folder_that_is_there_already_is_left_alone(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """The tries of an experiment never change under it."""
    job = finished(tmp_path, {"a": "x."})
    assert main([str(job), "--seed", "s", "--out", str(tmp_path)]) == 1
    assert "exists already" in capsys.readouterr().err
    assert main([str(tmp_path), "--seed", "s", "--out", str(tmp_path / "new")]) == 1
    with pytest.raises(NotChosen, match="no list of tries"):
        read_tries(tmp_path)
