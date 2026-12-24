"""Check the folders that get a job's tries graded again, on made-up jobs."""

import json
from hashlib import sha256
from pathlib import Path
from typing import Any

import pytest
from test_job_folder import MadeUpTrial, write_job
from test_plan_jobs import write_task
from test_task_pool import harbor_digest

from halter_harness.first_state import GRADED_PATCH, Changed, NotSaved, Unchanged, first_state
from halter_harness.second_grades import main

PATCH = "artifacts/logs/artifacts/model.patch"


def save(trial: Path, end: bytes = b"end\n", first: bytes | None = None, **note: Any) -> None:
    """Write what the adapter and Harbor leave of a try, with `first` as its first patch."""
    (trial / PATCH).parent.mkdir(parents=True, exist_ok=True)
    (trial / PATCH).write_bytes(end)
    collected = {"source": "/logs/artifacts", "destination": "artifacts/logs/artifacts"}
    skipped = {"source": "/logs/artifacts/model.patch", "destination": PATCH}
    (trial / "artifacts" / "manifest.json").write_text(
        json.dumps([{**collected, "status": "ok"}, {**skipped, "status": "skipped"}])
    )
    (trial / "config.json").write_text('{"made": "up"}')
    saved = trial / "agent" / "first-done"
    saved.mkdir(parents=True, exist_ok=True)
    (saved / "end.patch").write_bytes(end)
    if first is not None:
        (saved / "first.patch").write_bytes(first)
    digest = None if first is None else sha256(first).hexdigest()
    whole = {"done_seq": None if first is None else 7, "first_sha256": digest, "problem": None}
    tell(trial, {**whole, **note})


def tell(trial: Path, saved: dict[str, Any]) -> None:
    """Write how the saving went into the trial's result, as Harbor does for the adapter."""
    result = trial / "result.json"
    told = json.loads(result.read_text()) if result.exists() else {}
    told["agent_result"] = {**(told.get("agent_result") or {}), "metadata": {"first_done": saved}}
    result.write_text(json.dumps(told))


class Harbor:
    """Stands in for Harbor: keeps each command and gives back a status."""

    def __init__(self) -> None:
        self.commands: list[list[str]] = []
        self.statuses: list[int] = []

    def __call__(self, command: list[str]) -> int:
        self.commands.append(command)
        return self.statuses.pop(0) if self.statuses else 0


@pytest.fixture
def harbor() -> Harbor:
    return Harbor()


@pytest.fixture
def job(tmp_path: Path) -> Path:
    """A job with a try that changed after its first done, one that did not and a lost one."""
    digest = harbor_digest(write_task(tmp_path / "tasks", "example/parser", 900.0))
    names = ("changed", "same", "lost")
    trials = [MadeUpTrial(name=name, task="example/parser", digest=digest) for name in names]
    trials[2].rewards, trials[2].exception = None, "ApiRateLimitError"
    (tmp_path / "jobs").mkdir()
    folder = write_job(tmp_path / "jobs", trials)
    (folder / "config.json").write_text('{"job": "config"}')
    save(folder / "changed", first=b"first\n")
    save(folder / "same", first=b"end\n")
    return folder


def grade_again(job: Path, harbor: Harbor) -> int:
    return main([str(job), "--tasks", str(job.parent.parent / "tasks")], harbor)


def sources(job: Path) -> Path:
    return job.parent.parent / "second-grades" / "example-job"


def names_in(folder: Path) -> list[str]:
    return sorted(path.name for path in folder.iterdir())


def test_every_graded_try_is_graded_again_and_the_changed_ones_as_they_first_stood(
    job: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    assert grade_again(job, harbor) == 0

    ends, firsts = sources(job) / "end", sources(job) / "first"
    assert names_in(ends) == ["changed", "config.json", "same"]
    assert (ends / "changed" / PATCH).read_bytes() == b"end\n"
    assert names_in(firsts) == ["changed", "config.json"]
    assert (firsts / "changed" / PATCH).read_bytes() == b"first\n"
    # What Harbor's regrade needs of a job and of a try.
    assert (firsts / "config.json").read_text() == '{"job": "config"}'
    for name in ("config.json", "result.json"):
        assert (firsts / "changed" / name).read_bytes() == (job / "changed" / name).read_bytes()
    manifest = json.loads((firsts / "changed" / "artifacts" / "manifest.json").read_text())
    assert [entry["status"] for entry in manifest] == ["ok", "ok"]
    # The finished job stays as it was, and nothing in the jobs folder looks like another job.
    assert (job / "changed" / PATCH).read_bytes() == b"end\n"
    assert names_in(job.parent) == ["example-job"]
    assert names_in(sources(job).parent) == ["example-job"]

    tasks = str(job.parent.parent / "tasks")
    assert harbor.commands == [
        ["harbor", "job", "regrade", str(source), "--task-path", tasks]
        + ["--job-name", f"example-job-{part}", "--jobs-dir", str(job.parent)]
        + ["--env", "docker", "--n-concurrent", "12"]
        for part, source in (("end", ends), ("first", firsts))
    ]
    told = capsys.readouterr().out
    assert "left out" not in told
    assert f"{ends} (2 tries)" in told
    assert f"{firsts} (1 tries)" in told


def test_a_job_whose_tries_all_stayed_the_same_has_only_its_ends_graded(
    job: Path, harbor: Harbor
) -> None:
    save(job / "changed", first=b"end\n")

    assert grade_again(job, harbor) == 0
    assert [command[3] for command in harbor.commands] == [str(sources(job) / "end")]


def test_a_try_whose_first_done_was_not_saved_is_named_and_graded_at_its_end(
    job: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    save(job / "changed", first=b"first\n", problem="a made-up problem")

    assert grade_again(job, harbor) == 0
    assert "1 tries are left out:\n  changed: no first grade: a made-up" in capsys.readouterr().out
    assert names_in(sources(job) / "end") == ["changed", "config.json", "same"]


@pytest.mark.parametrize("lacks", [PATCH, "artifacts/manifest.json"])
def test_a_try_the_grader_can_not_be_given_again_does_not_stop_the_others(
    job: Path, harbor: Harbor, lacks: str, capsys: pytest.CaptureFixture[str]
) -> None:
    (job / "changed" / lacks).unlink()

    assert grade_again(job, harbor) == 0
    told = capsys.readouterr().out
    assert "1 tries are left out:\n  changed: " in told
    assert f"{sources(job) / 'end'} (1 tries)" in told
    assert names_in(sources(job) / "end") == ["config.json", "same"]


@pytest.mark.parametrize("manifest", ["{", "[1]", '[{"no": "destination"}]'])
def test_a_try_with_a_strange_manifest_is_named(
    job: Path, harbor: Harbor, manifest: str, capsys: pytest.CaptureFixture[str]
) -> None:
    (job / "same" / "artifacts" / "manifest.json").write_text(manifest)

    assert grade_again(job, harbor) == 0
    assert "same: manifest.json can't be read" in capsys.readouterr().out


def test_a_patch_that_links_out_of_its_try_is_not_copied(
    job: Path, harbor: Harbor, tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    outside = tmp_path / "outside"
    outside.write_text("end\n")
    (job / "same" / PATCH).unlink()
    (job / "same" / PATCH).symlink_to(outside)

    assert grade_again(job, harbor) == 0
    assert "same: model.patch links outside" in capsys.readouterr().out
    assert not (sources(job) / "end" / "same").exists()


def test_what_an_artifact_links_to_is_not_copied(job: Path, harbor: Harbor, tmp_path: Path) -> None:
    outside = tmp_path / "outside"
    outside.write_text("made-up private words")
    (job / "same" / "artifacts" / "logs" / "artifacts" / "more").symlink_to(outside)

    assert grade_again(job, harbor) == 0
    copy = sources(job) / "end" / "same" / "artifacts" / "logs" / "artifacts" / "more"
    assert copy.is_symlink()


def test_a_grading_that_fails_is_told_and_the_other_still_runs(
    job: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    harbor.statuses = [1, 0]

    assert grade_again(job, harbor) == 1
    assert len(harbor.commands) == 2
    assert "1 of 2 gradings failed" in capsys.readouterr().err


def test_a_job_is_prepared_once(
    job: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    assert grade_again(job, harbor) == 0
    assert grade_again(job, harbor) == 1
    assert len(harbor.commands) == 2
    assert "second-grades/example-job exists" in capsys.readouterr().err


def test_a_task_that_changed_since_the_job_ran_is_refused(
    job: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    (job.parent.parent / "tasks" / "parser" / "instruction.md").write_text("Another task.\n")

    assert grade_again(job, harbor) == 1
    assert "example/parser differs from the version the job names" in capsys.readouterr().err
    assert (harbor.commands, sources(job).exists()) == ([], False)


def test_an_unfinished_job_is_refused(
    tmp_path: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    assert grade_again(write_job(tmp_path, [MadeUpTrial()], finished=False), harbor) == 1
    assert "has not finished" in capsys.readouterr().err


def test_a_job_with_only_lost_tries_is_refused(
    tmp_path: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    lost = MadeUpTrial(rewards=None, exception="ApiRateLimitError")

    assert grade_again(write_job(tmp_path, [lost]), harbor) == 1
    assert "holds no graded try" in capsys.readouterr().err


def test_a_folder_that_can_not_be_written_is_refused_and_leaves_nothing(
    job: Path, harbor: Harbor, capsys: pytest.CaptureFixture[str]
) -> None:
    (job / "config.json").unlink()

    assert grade_again(job, harbor) == 1
    assert "can't be written" in capsys.readouterr().err
    assert (harbor.commands, sources(job).exists()) == ([], False)


def test_a_folder_left_half_written_is_written_again(job: Path, harbor: Harbor) -> None:
    (sources(job).with_name("example-job-unfinished") / "end" / "old").mkdir(parents=True)

    assert grade_again(job, harbor) == 0
    assert names_in(sources(job).parent) == ["example-job"]
    assert not (sources(job) / "end" / "old").exists()


def test_a_try_tells_whether_its_work_changed_after_the_first_done(tmp_path: Path) -> None:
    save(tmp_path / "changed", first=b"first\n")
    save(tmp_path / "long", first=b"a long patch\n" * 100)
    save(tmp_path / "same", first=b"end\n")
    save(tmp_path / "never")

    assert first_state(tmp_path / "changed") == Changed(7, b"first\n")
    assert first_state(tmp_path / "long") == Changed(7, b"a long patch\n" * 100)
    assert first_state(tmp_path / "same") == Unchanged(7)
    assert first_state(tmp_path / "never") == Unchanged(None)


@pytest.mark.parametrize(
    ("file", "content", "reason"),
    [
        ("agent/first-done/end.patch", b"other\n", "is not the one the grader was given"),
        ("agent/first-done/end.patch", b"another\n", "is not the one the grader was given"),
        ("agent/first-done/first.patch", b"other\n", "was changed after it was saved"),
        ("agent/first-done/first.patch", b"z\n", "was changed after it was saved"),
        ("agent/first-done/first.patch", b"end\n", "was changed after it was saved"),
        ("result.json", b"[]", "result.json doesn't tell"),
        ("result.json", b"{", "result.json doesn't tell"),
        ("result.json", b'{"agent_result": {"metadata": null}}', "result.json doesn't tell"),
        ("agent/first-done/end.patch", None, "end.patch can't be read"),
        ("agent/first-done/first.patch", None, "first.patch can't be read"),
        ("result.json", None, "result.json doesn't tell"),
        (str(GRADED_PATCH), None, "model.patch can't be read"),
    ],
)
def test_a_try_with_a_wrong_or_missing_file_has_no_first_state(
    tmp_path: Path, file: str, content: bytes | None, reason: str
) -> None:
    save(tmp_path, first=b"first\n")
    (tmp_path / file).unlink()
    if content is not None:
        (tmp_path / file).write_bytes(content)

    state = first_state(tmp_path)
    assert isinstance(state, NotSaved)
    assert reason in state.reason
    assert str(tmp_path) not in state.reason
