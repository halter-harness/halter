"""Tests for the list of failed tries, on made-up jobs."""

import json
import os
import time
from pathlib import Path
from typing import Any

import pytest
from made_up_experiment import record_lines, write_record
from test_job_folder import DIGEST, MadeUpTrial, write_job

from halter_harness.failed_tries import (
    MESSAGE_END_CHARACTERS,
    MOST_NAMES,
    ListFailed,
    failed_tries,
    failing_tests,
    main,
    names_in,
)

COMMIT = "2" * 40


def made_up_try(number: int = 0, reward: int = 0, **changes: Any) -> MadeUpTrial:
    agent = changes.get("agent", "halter-baseline")
    return MadeUpTrial(
        name=f"add-users__{agent}-{number}", task="add-users", rewards={"reward": reward}, **changes
    )


def entry_of(name: str, message: str | None = None, status: str = "failed") -> dict[str, Any]:
    entry = {"name": name, "status": status}
    return entry if message is None else {**entry, "message": message}


def write_report(trial: Path, tests: Any) -> Path:
    folder = trial / "verifier"
    folder.mkdir(exist_ok=True)
    path = folder / "ctrf.json"
    path.write_text(json.dumps({"results": {"tests": tests}}))
    return path


def write_trace(trial: Path, *commands: str) -> None:
    steps = [{"tool_calls": [{"arguments": {"command": command}}]} for command in commands]
    (trial / "agent").mkdir(exist_ok=True)
    (trial / "agent" / "trajectory.json").write_text(json.dumps({"steps": steps}))


def one_failed_try(tmp_path: Path, tests: Any, *commands: str) -> dict[str, Any]:
    """List a job of one failed Halter try that left everything a try can leave."""
    trial = made_up_try()
    job = write_job(tmp_path, [trial])
    write_record(job / trial.name / "agent", record_lines(COMMIT))
    write_report(job / trial.name, tests)
    write_trace(job / trial.name, *commands)
    (only,) = failed_tries([job])["failed_tries"]
    return only


def test_a_failed_try_says_what_failed_how_close_it_was_and_how_it_ended(tmp_path: Path) -> None:
    listed = one_failed_try(
        tmp_path,
        [
            entry_of("old", status="passed"),
            entry_of("new", status="passed"),
            entry_of("slow", status="skipped"),
            entry_of("listing", "GET /api/users/list gave 404"),
        ],
        "curl /api/users",
    )
    assert listed == {
        "task": "add-users",
        "task_digest": DIGEST,
        "trial": "add-users__halter-baseline-0",
        "job": "example-job",
        "agent": "halter-baseline",
        "end_reason": "completed",
        "exception": None,
        "minutes": 12.5,
        "tests": {
            "passed": 2,
            "failed": 1,
            "total": 4,
            "failing": [
                {
                    "name": "listing",
                    "status": "failed",
                    "message": "GET /api/users/list gave 404",
                    "names_in_calls": [],
                    "names_in_no_call": ["/api/users/list"],
                }
            ],
        },
        "solved_by_arm": {"halter-baseline in example-job": {"solved": 0, "graded": 1}},
        "session_file": str(only_record(tmp_path)),
        "unread": [],
    }


def only_record(folder: Path) -> Path:
    (record,) = folder.glob("*/*/agent/halter/*/record.jsonl")
    return record


def test_the_session_file_of_another_agent_is_its_trace(tmp_path: Path) -> None:
    trial = made_up_try(agent="mini-swe-agent")
    job = write_job(tmp_path, [trial])
    write_trace(job / trial.name, "ls")
    (listed,) = failed_tries([job])["failed_tries"]
    assert listed["session_file"] == str(job / trial.name / "agent" / "trajectory.json")


def test_a_session_file_that_is_missing_doubled_or_a_link_out_is_not_named(tmp_path: Path) -> None:
    trials = [made_up_try(number) for number in range(3)]
    job = write_job(tmp_path, trials)
    missing, doubled, linked = (job / trial.name / "agent" for trial in trials)
    missing.mkdir(exist_ok=True)
    for session in ("one", "two"):
        (doubled / "halter" / session).mkdir(parents=True)
        (doubled / "halter" / session / "record.jsonl").write_text("{}\n")
    (linked / "halter" / "one").mkdir(parents=True)
    outside = tmp_path / "outside.jsonl"
    outside.write_text("{}\n")
    (linked / "halter" / "one" / "record.jsonl").symlink_to(outside)
    listed = failed_tries([job])["failed_tries"]
    assert [one["session_file"] for one in listed] == [None, None, None]


def test_a_name_that_any_call_held_counts_as_held(tmp_path: Path) -> None:
    listed = one_failed_try(
        tmp_path,
        [entry_of("limits", "retry_limit was 3, maxTries was 4")],
        "ls",
        "grep retry_limit config.py",
    )
    (failing,) = listed["tests"]["failing"]
    assert failing["names_in_calls"] == ["retry_limit"]
    assert failing["names_in_no_call"] == ["maxTries"]


def test_names_are_read_from_a_tests_name_its_message_and_its_trace(tmp_path: Path) -> None:
    traced = {**entry_of("Limits.setLimit is kept", "maxTries"), "trace": "retry_limit was 3"}
    silent = {**entry_of("plain", ""), "trace": "it broke"}
    both, only_trace = one_failed_try(tmp_path, [traced, silent])["tests"]["failing"]
    assert both["message"] == "maxTries\nretry_limit was 3"
    assert both["names_in_no_call"] == ["Limits.setLimit", "maxTries", "retry_limit"]
    assert only_trace["message"] == "it broke"


def test_a_name_with_other_letters_than_english_ones_is_found_in_a_call(tmp_path: Path) -> None:
    failing = one_failed_try(tmp_path, [entry_of("a", "größe_limit")], "grep größe_limit x")
    assert failing["tests"]["failing"][0]["names_in_calls"] == ["größe_limit"]


def test_a_test_that_was_cut_off_counts_as_failing(tmp_path: Path) -> None:
    entries = [entry_of("a", status="passed"), entry_of("b", status="other")]
    tests = one_failed_try(tmp_path, entries + [entry_of("c", status="pending")])["tests"]
    assert (tests["passed"], tests["failed"], tests["total"]) == (1, 1, 3)
    assert [(one["name"], one["status"]) for one in tests["failing"]] == [("b", "other")]


def test_a_test_that_says_nothing_has_an_empty_message(tmp_path: Path) -> None:
    (failing,) = one_failed_try(tmp_path, [entry_of("plain")])["tests"]["failing"]
    assert failing["message"] == ""


def test_a_long_message_keeps_both_ends(tmp_path: Path) -> None:
    start, end = "s" * MESSAGE_END_CHARACTERS, "e" * MESSAGE_END_CHARACTERS
    tests = [entry_of("long", start + "middle" + end), entry_of("fits", start + end)]
    long, fits = one_failed_try(tmp_path, tests)["tests"]["failing"]
    assert long["message"] == f"{start}\n[6 characters left out]\n{end}"
    assert fits["message"] == start + end


def test_only_failed_tries_are_listed_and_lost_ones_are_counted(tmp_path: Path) -> None:
    trials = [
        made_up_try(0, reward=1),
        made_up_try(1),
        MadeUpTrial(name="b__0", task="b", rewards=None, exception="ApiError"),
        MadeUpTrial(name="a__0", task="a", rewards={"reward": 0}),
    ]
    listed = failed_tries([write_job(tmp_path, trials)])
    assert listed["jobs"] == [{"name": "example-job", "graded": 3, "failed": 2, "lost": 1}]
    assert [one["task"] for one in listed["failed_tries"]] == ["a", "add-users"]


def test_another_harness_that_solved_the_task_is_named_with_its_job(tmp_path: Path) -> None:
    ours = write_job(tmp_path, [made_up_try(0), made_up_try(1, reward=1)], name="ours")
    theirs = write_job(
        tmp_path,
        [
            made_up_try(0, reward=1, agent="other-harness"),
            made_up_try(1, reward=1, agent="other-harness"),
            made_up_try(2, reward=1, agent="other-harness", digest="sha256:" + "b" * 64),
            made_up_try(3, agent="halter-baseline", exception="ApiError"),
        ],
        name="theirs",
    )
    (failed,) = failed_tries([ours, theirs])["failed_tries"]
    assert failed["solved_by_arm"] == {
        "halter-baseline in ours": {"solved": 1, "graded": 2},
        "other-harness in theirs": {"solved": 2, "graded": 2},
    }


def test_a_failed_try_of_another_harness_needs_no_session_record(tmp_path: Path) -> None:
    trial = made_up_try(agent="other-harness", exception="AgentTimeoutError")
    job = write_job(tmp_path, [trial])
    write_report(job / trial.name, [entry_of("listing", "retry_limit")])
    write_trace(job / trial.name, "ls")
    (failed,) = failed_tries([job])["failed_tries"]
    assert (failed["end_reason"], failed["exception"]) == (None, "AgentTimeoutError")
    assert failed["unread"] == []


def test_a_try_that_left_nothing_is_listed_with_what_could_not_be_read(tmp_path: Path) -> None:
    (failed,) = failed_tries([write_job(tmp_path, [made_up_try()])])["failed_tries"]
    record, report, trace = failed["unread"]
    assert "left no session record" in record
    assert report.startswith("the grader's test report can't be read")
    assert trace.startswith("its trace can't be read whole")
    assert failed["tests"] is None


def test_without_a_trace_no_name_is_said_to_be_missing_from_the_calls(tmp_path: Path) -> None:
    trial = made_up_try()
    job = write_job(tmp_path, [trial])
    write_report(job / trial.name, [entry_of("limits", "retry_limit was 3")])
    (failed,) = failed_tries([job])["failed_tries"]
    assert failed["tests"]["failing"] == [
        {"name": "limits", "status": "failed", "message": "retry_limit was 3"}
    ]


@pytest.mark.parametrize(
    "report",
    [
        "{cut",
        "[]",
        '{"results": {}}',
        '{"results": {"tests": {"name": "a", "status": "failed"}}}',
        '{"results": {"tests": ["failed"]}}',
        '{"results": {"tests": [{"status": "failed"}]}}',
        '{"results": {"tests": [{"name": "a"}]}}',
    ],
)
def test_a_broken_report_is_named_and_the_try_still_listed(tmp_path: Path, report: str) -> None:
    trial = made_up_try()
    job = write_job(tmp_path, [trial])
    write_report(job / trial.name, []).write_text(report)
    (failed,) = failed_tries([job])["failed_tries"]
    assert failed["tests"] is None
    assert any(reason.startswith("the grader's test report") for reason in failed["unread"])


def test_a_report_that_links_out_of_the_trial_is_not_read(tmp_path: Path) -> None:
    trial = made_up_try()
    job = write_job(tmp_path, [trial])
    report = write_report(job / trial.name, [entry_of("secret")])
    report.rename(tmp_path / "elsewhere.json")
    os.symlink(tmp_path / "elsewhere.json", report)
    (failed,) = failed_tries([job])["failed_tries"]
    assert failed["tests"] is None
    assert "the grader's test report links outside the trial's folder" in failed["unread"]


@pytest.mark.parametrize(
    ("text", "names"),
    [
        ("got /api/users/list and users.list", ["/api/users/list", "users.list"]),
        ("call scope.initialize() twice, scope.initialize() again", ["scope.initialize"]),
        ("--max-tries wants maxTries or MaxTries", ["--max-tries", "maxTries", "MaxTries"]),
        ("wasm::trap in retry_limit", ["wasm::trap", "retry_limit"]),
        (r"first\nretry_limit", ["retry_limit"]),
        ("plain words, a well-known one, Capital", []),
        ("12:30:01 at 127.0.0.1 took 0.25s", []),
        ("AssertionError in tests.users.test_list at tests/users.py:12", []),
        ("TestListUsers in /app/users/list.go and lib/list.go", []),
        ("client_test.TestList in ansi_test", []),
        ("GET http://localhost:8000/api/users gave 404", ["/api/users"]),
        ("/app/output/result.json is missing", ["/app/output/result.json"]),
        ("/api/testimonials with use_testnet", ["/api/testimonials", "use_testnet"]),
        ("\x1b[31mretry_limit\x1b[0m", ["retry_limit"]),
        (r"first\tmax_tries", ["max_tries"]),
        ("self.fail assertEqual expect(a).toEqual", []),
    ],
)
def test_names_are_those_that_say_what_the_test_wanted(text: str, names: list[str]) -> None:
    assert names_in(text) == names


def test_only_the_first_names_are_kept() -> None:
    names = [f"name_{letter}" for letter in "abcdefghijklmnopqrstuvwxyz"]
    assert names_in(" ".join(names)) == names[:MOST_NAMES]


def test_a_long_run_of_letters_is_read_at_once() -> None:
    started = time.process_time()
    assert names_in("a" * 200_000) == []
    assert time.process_time() - started < 1


def test_an_unfinished_job_lists_nothing_and_says_why(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    job = write_job(tmp_path, [made_up_try()], finished=False)
    good = write_job(tmp_path, [made_up_try()], name="good")
    with pytest.raises(ListFailed, match="has not finished"):
        failed_tries([job, good])
    assert main([str(good), str(job)]) == 1
    printed = capsys.readouterr()
    assert printed.out == ""
    assert f"{job}: the job has not finished" in printed.err


def test_two_jobs_of_one_name_are_refused(tmp_path: Path) -> None:
    job = write_job(tmp_path, [made_up_try()])
    with pytest.raises(ListFailed, match="job example-job is named twice"):
        failed_tries([job, job])


@pytest.mark.parametrize("planted", ["[" * 200_000, "9" * 5_000])
def test_files_that_a_command_filled_with_junk_stop_nothing(tmp_path: Path, planted: str) -> None:
    trial = made_up_try()
    job = write_job(tmp_path, [trial])
    record = write_record(job / trial.name / "agent", record_lines(COMMIT))
    record.write_text(planted + "\n" + record.read_text())
    write_report(job / trial.name, []).write_text(planted)
    write_trace(job / trial.name)
    (job / trial.name / "agent" / "trajectory.json").write_text(planted)
    (failed,) = failed_tries([job])["failed_tries"]
    record_reason, *others = failed["unread"]
    assert record_reason.startswith(f"{trial.name}: ")
    assert len(others) == 2


def test_the_command_prints_the_list(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    job = write_job(tmp_path, [made_up_try()])
    assert main([str(job)]) == 0
    assert json.loads(capsys.readouterr().out) == failed_tries([job])


def test_the_tests_that_failed_one_try_are_told_with_their_messages(tmp_path: Path) -> None:
    job = write_job(tmp_path, [made_up_try()])
    [trial] = [path for path in job.iterdir() if path.is_dir()]
    assert isinstance(failing_tests(trial), str)
    long = "a" * 5000 + "z"
    write_report(
        trial,
        [entry_of("wrong", long), entry_of("cut", status="other"), entry_of("ok", status="passed")],
    )
    told = failing_tests(trial)
    assert not isinstance(told, str)
    assert [name for name, _ in told] == ["wrong", "cut"]
    assert told[0][1].endswith("z")
    assert len(told[0][1]) < len(long)
