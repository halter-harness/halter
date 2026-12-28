"""List every failed try of finished runs, so that someone can sort them by what went wrong.

For each try the list says which tests failed, how many passed, how the try ended, and how often
each arm of the given jobs solved the same task, other harnesses included. It also splits the names
that a failing test mentions, such as `/api/users` or `retry_limit`, into those that a tool call of
the try held and those that none did. A name that no call held was never tried. A name in a call is
only a hint, since the call may have written the name and not tested it.
"""

import argparse
import json
import re
import sys
from collections import Counter, defaultdict
from collections.abc import Iterable, Sequence
from pathlib import Path
from typing import Any

from halter_harness.arm_reading import trial_record
from halter_harness.job_folder import Job, JobRefused, Trial, read_job
from halter_harness.session_record import SessionRecord
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason
from halter_harness.try_rows import trace_commands

# Far above the longest test report a real grader writes, and far below the machine's memory.
MOST_REPORT_BYTES = 1 << 28
# How much of a failing test's message is shown from each end. Go and Jest say what was wrong at
# the start, Python at the end.
MESSAGE_END_CHARACTERS = 400
# A test that breaks everywhere mentions many names, and the first ones say enough.
MOST_NAMES = 20
# Halter's forms in Harbor all have names that start so.
_HALTER_AGENTS = "halter"

# A word that code would use: it holds a dot, slash, underscore or colon between other characters,
# has a capital inside, or is a command's long option.
_NAME = re.compile(
    r"--[a-z][\w-]+|(?<!\w)/?\w+(?:(?:::|[./_-])\w+)+(?:\(\))?|\b[a-z]+[A-Z]\w*|\b[A-Z][a-z]+[A-Z]\w*"
)
_JOINS = re.compile(r"[._/]|::|[a-z][A-Z]|^--")
# Names that say where a test stands or how it failed, and nothing of what it wanted.
_NOT_WANTED = re.compile(
    r"""^\d            # a time, a version or an address
    | (?:Error|Exception|Failure|Mismatch)$
    | (?:^|[._/:])[tT]ests?(?![a-z]) | [._]test\b    # a test, its file or its library
    | ^self\. | ^assert | (?:^|\.)to(?:Be|Contain|Equal|Have|Match|StrictEqual|Throw)\w*$
    | \.(?:py|go|rs|ts|tsx|js|mjs|jsx)$
    """,
    re.VERBOSE,
)
# What stands before the path of an address, and the colour codes of a terminal.
_HOST = re.compile(r"\b[a-z]+://[^\s/\"']+")
_COLOUR = re.compile(r"\x1b\[[\d;]*m")
# The ways a test ends that say nothing against the work.
_NOT_FAILING = ("passed", "skipped", "pending")


class ListFailed(Exception):
    """A job could not be read, so nothing is listed."""


def failed_tries(job_folders: Sequence[Path]) -> dict[str, Any]:
    """List the failed tries of finished jobs, by task and then by trial.

    Raises ListFailed with every reason when a job can't be read or two have the same name. A lost
    try has no grade and is only counted. A try whose session record or test report can't be read
    is still listed, with the reason under `unread`.
    """
    jobs = _read_jobs(job_folders)
    trials = [trial for job in jobs for trial in job.trials]
    solved = _solved_by_arm(trials)
    failed = sorted(
        (trial for trial in trials if trial.reward == 0),
        key=lambda trial: (trial.task_name, trial.agent_name, trial.job_name, trial.trial_name),
    )
    return {
        "jobs": [_job_counts(job) for job in jobs],
        "failed_tries": [
            _failed_try(trial, solved[trial.task_name, trial.task_digest]) for trial in failed
        ],
    }


def _read_jobs(folders: Sequence[Path]) -> list[Job]:
    """Read every job. Raises ListFailed with the reasons of all that can't be read."""
    read = [read_job(folder) for folder in folders]
    refused = [job for job in read if isinstance(job, JobRefused)]
    if refused:
        raise ListFailed(
            "\n".join(f"{job.folder}: {why}" for job in refused for why in job.reasons)
        )
    jobs = [job for job in read if isinstance(job, Job)]
    twice = sorted(name for name, count in Counter(job.name for job in jobs).items() if count > 1)
    if twice:
        raise ListFailed("\n".join(f"job {name} is named twice" for name in twice))
    return jobs


def _job_counts(job: Job) -> dict[str, Any]:
    """How many of a job's tries were graded, failed and lost."""
    rewards = [trial.reward for trial in job.trials]
    return {
        "name": job.name,
        "graded": len(rewards) - rewards.count(None),
        "failed": rewards.count(0),
        "lost": rewards.count(None),
    }


def _solved_by_arm(trials: Iterable[Trial]) -> dict[tuple[str, str], dict[str, dict[str, int]]]:
    """How often each agent of each job solved a task, for each version of the task on its own.

    Two jobs may give the same agent name to different builds, so their tries are never added up.
    """
    counts: defaultdict[tuple[str, str], dict[str, dict[str, int]]] = defaultdict(dict)
    for trial in trials:
        if trial.reward is None:
            continue
        of_task = counts[trial.task_name, trial.task_digest]
        arm = f"{trial.agent_name} in {trial.job_name}"
        of_arm = of_task.setdefault(arm, {"solved": 0, "graded": 0})
        of_arm["solved"] += trial.reward
        of_arm["graded"] += 1
    return counts


def _failed_try(trial: Trial, solved: dict[str, dict[str, int]]) -> dict[str, Any]:
    """Everything the list says about one failed try."""
    unread = []
    end_reason = None
    if trial.agent_name.startswith(_HALTER_AGENTS):
        record = trial_record(trial)
        if isinstance(record, SessionRecord):
            end_reason = record.end_reason
        else:
            unread.append(record or "it left no session record")
    tests = _read_report(trial.agent_dir.parent)
    if isinstance(tests, str):
        unread.append(tests)
        tests = None
    trace = trace_commands(trial.agent_dir)
    commands = trace.texts if trace.whole else None
    if commands is None:
        unread.append("its trace can't be read whole, so nobody knows which names it tried")
    return {
        "task": trial.task_name,
        "task_digest": trial.task_digest,
        "trial": trial.trial_name,
        "job": trial.job_name,
        "agent": trial.agent_name,
        "end_reason": end_reason,
        "exception": trial.exception_class,
        "minutes": round(trial.minutes, 1),
        "tests": None if tests is None else _test_counts(tests, commands),
        "solved_by_arm": dict(sorted(solved.items())),
        "session_file": _session_file(trial.agent_dir),
        "unread": unread,
    }


def _session_file(agent_dir: Path) -> str | None:
    """The file that tells what a try did: Halter's record, or the trace another agent left.

    None when there is no such file, or more than one record. A link out of the trial is none.
    """
    records = sorted(agent_dir.glob("halter/*/record.jsonl"))
    files = records or [agent_dir / "trajectory.json"]
    if len(files) > 1 or unreadable_reason(files[0], agent_dir, MOST_RECORD_BYTES) is not None:
        return None
    return str(files[0])


def failing_tests(trial_dir: Path) -> list[tuple[str, str]] | str:
    """The name and message of each test that failed a trial's work, or why nobody knows."""
    tests = _read_report(trial_dir)
    if isinstance(tests, str):
        return tests
    return [
        (test["name"], _both_ends(_said(test)))
        for test in tests
        if test["status"] not in _NOT_FAILING
    ]


def _read_report(trial_dir: Path) -> list[dict[str, Any]] | str:
    """Read the tests of the grader's report, or say why it can't be read.

    A grader that ran inside the sandbox left the report where the agent's commands could write.
    """
    folder = trial_dir / "verifier"
    path = folder / "ctrf.json"
    reason = unreadable_reason(path, folder, MOST_REPORT_BYTES)
    if reason is not None:
        return f"the grader's test report {reason}"
    try:
        tests = json.loads(path.read_text())["results"]["tests"]
    except (OSError, ValueError, KeyError, TypeError, RecursionError) as error:
        return f"the grader's test report can't be read: {type(error).__name__}"
    if not isinstance(tests, list) or not all(_is_test(test) for test in tests):
        return "the grader's test report holds something that is no test"
    return tests


def _is_test(test: Any) -> bool:
    """Whether a report's entry has the name and the status of a test."""
    return (
        isinstance(test, dict)
        and isinstance(test.get("name"), str)
        and isinstance(test.get("status"), str)
    )


def _test_counts(tests: list[dict[str, Any]], commands: tuple[str, ...] | None) -> dict[str, Any]:
    """How close a try came, and what is known of each test that failed."""
    failing = [test for test in tests if test["status"] not in _NOT_FAILING]
    return {
        "passed": sum(test["status"] == "passed" for test in tests),
        "failed": len(failing),
        "total": len(tests),
        "failing": [_failing_test(test, commands) for test in failing],
    }


def _failing_test(test: dict[str, Any], commands: tuple[str, ...] | None) -> dict[str, Any]:
    """One failing test, with the names it mentions split by whether a tool call held them."""
    said = _said(test)
    entry: dict[str, Any] = {
        "name": test["name"],
        "status": test["status"],
        "message": _both_ends(said),
    }
    if commands is not None:
        names = names_in(f"{test['name']}\n{said}")
        entry["names_in_calls"] = [name for name in names if _held(name, commands)]
        entry["names_in_no_call"] = [name for name in names if not _held(name, commands)]
    return entry


def _said(test: dict[str, Any]) -> str:
    """What a failing test says was wrong."""
    # Some graders write what was wrong only in the trace, below a message that is always the same.
    parts = [test[key] for key in ("message", "trace") if isinstance(test.get(key), str)]
    return "\n".join(part for part in parts if part)


def _held(name: str, commands: tuple[str, ...]) -> bool:
    return any(name in command for command in commands)


def _both_ends(text: str) -> str:
    """The text, or its two ends with the number of characters left out between them."""
    left_out = len(text) - 2 * MESSAGE_END_CHARACTERS
    if left_out <= 0:
        return text
    start, end = text[:MESSAGE_END_CHARACTERS], text[-MESSAGE_END_CHARACTERS:]
    return f"{start}\n[{left_out} characters left out]\n{end}"


def names_in(text: str) -> list[str]:
    """The first names in a failing test's text that code would use, each of them once.

    Names of tests, their files, their libraries and their errors are left out, since they say
    nothing of what the test wanted.
    """
    # A test that shows a string shows a line end or a tab as two characters, which join a name.
    plain = re.sub(r"\\[nrt]", " ", _HOST.sub(" ", _COLOUR.sub("", text)))
    names = dict.fromkeys(match.removesuffix("()") for match in _NAME.findall(plain))
    wanted = [name for name in names if _JOINS.search(name) and not _NOT_WANTED.search(name)]
    return wanted[:MOST_NAMES]


def main(argv: Sequence[str] | None = None) -> int:
    """Print the list as one JSON object. Exit 0 when listed, 1 when a job can't be read."""
    parser = argparse.ArgumentParser(
        prog="halter-failed-tries",
        description="List every failed try of finished runs, with what its failing tests wanted.",
    )
    parser.add_argument("jobs", type=Path, nargs="+", help="a finished Harbor job folder")
    arguments = parser.parse_args(argv)
    try:
        listed = failed_tries(arguments.jobs)
    except ListFailed as error:
        print(f"halter-failed-tries: {error}", file=sys.stderr)
        return 1
    print(json.dumps(listed, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
