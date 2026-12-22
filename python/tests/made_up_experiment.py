"""A made-up repository with an experiment, its split and profile, and Harbor jobs that ran it."""

import json
import shutil
import subprocess
from pathlib import Path
from typing import Any

from test_job_folder import MadeUpTrial, write_job

REPO = Path(__file__).resolve().parents[2]
EXPERIMENT = "2027-01-20-shorter-prompt"
BASELINE_COMMIT = "2" * 40
CANDIDATE_COMMIT = "5" * 40
PROFILE_SHA256 = "3" * 64
PROFILE_PATH = "harbor/example-model.toml"

PROFILE_TOML = """\
schema_version = 1

[model]
provider = "openai-compatible"
id = "example-model-1"
base_url = "http://localhost:8080/v1"
api_key_env = "EXAMPLE_API_KEY"
window_tokens = 200_000

[price_usd_per_million_tokens]
input = 0.5
output = 2.0
cache_read = 0.05
cache_write = 1.0
"""

# The profile as the binary writes it into a record's first line: its defaults filled in and a
# missing optional field written as null.
RECORDED_PROFILE: dict[str, Any] = {
    "schema_version": 1,
    "model": {
        "provider": "openai-compatible",
        "id": "example-model-1",
        "base_url": "http://localhost:8080/v1",
        "api_key_env": "EXAMPLE_API_KEY",
        "effort": None,
        "max_output_tokens": 64000,
        "window_tokens": 200000,
    },
    "price_usd_per_million_tokens": {
        "input": 0.5,
        "output": 2.0,
        "cache_read": 0.05,
        "cache_write": 1.0,
    },
}

# Two benchmarks; bench-a's a4 is held out and a5 is dev but drawn last.
SPLIT_TASKS = [
    ("bench-a", "a1", "proj-1", "dev"),
    ("bench-a", "a2", "proj-1", "dev"),
    ("bench-a", "a3", "proj-2", "dev"),
    ("bench-a", "a4", "proj-3", "held-out"),
    ("bench-b", "b1", "proj-4", "dev"),
    ("bench-b", "b2", "proj-5", "dev"),
]
DEV_TASKS = [(bench, name) for bench, name, _, split in SPLIT_TASKS if split == "dev"]


def digest_of(task: str) -> str:
    """A made-up digest that differs for each task."""
    return "sha256:" + (task.encode().hex() * 64)[:64]


def split_document() -> dict[str, Any]:
    """The made-up split file."""
    checks = {"nop": [{"reward": 0}] * 2, "oracle": [{"reward": 1}] * 2}
    return {
        "schema_version": 1,
        "seed": 7,
        "datasets": [
            {
                "benchmark": bench,
                "name": f"example/{bench}",
                "version": "1.0",
                "content_digest": "sha256:" + "d" * 64,
            }
            for bench in ("bench-a", "bench-b")
        ],
        "tasks": [
            {
                "benchmark": bench,
                "name": name,
                "digest": digest_of(name),
                "project": project,
                "split": split,
                "checks": checks,
            }
            for bench, name, project, split in SPLIT_TASKS
        ],
    }


def plan_toml(**changes: str) -> str:
    """A made-up comparison plan, with any top-level line replaced by `changes`."""
    lines = {
        "schema_version": "2",
        "kind": '"comparison"',
        "title": '"Shorter system prompt"',
        "hypothesis": '"A shorter prompt solves as many tasks."',
        "change": '"The prompt drops its second paragraph."',
        "claim": '"score"',
        "tries_per_task": "2",
        "sandbox": '"daytona"',
        "cost_cap_usd": "50",
        "trial_cost_cap_usd": "1.5",
        **changes,
    }
    head = "".join(f"{key} = {value}\n" for key, value in lines.items())
    arms = "".join(
        f'\n[{arm}]\nkind = "halter"\ncommit = "{commit}"\nprofile = "{PROFILE_PATH}"\n'
        for arm, commit in (("baseline", BASELINE_COMMIT), ("candidate", CANDIDATE_COMMIT))
    )
    return (
        head
        + arms
        + (
            '\n[model]\nid = "example-model-1"\nprovider = "example-provider"\n'
            'snapshot = "example-model-1-2027-01-01"\n'
            '\n[tasks]\nsplit_file = "splits/example-pool.json"\nsplit = "dev"\n'
        )
    )


def git(repo: Path, *arguments: str) -> None:
    """Run git in the made-up repository with a made-up author."""
    subprocess.run(
        ["git", "-C", str(repo), "-c", "user.name=Example", "-c", "user.email=a@example.com",
         "-c", "commit.gpgsign=false", *arguments],
        check=True,
        capture_output=True,
    )  # fmt: skip


def make_repo(root: Path, plan: str | None = None) -> Path:
    """Write the made-up repository, commit it and mark the commit as the fetched main branch.

    Returns the experiment's folder.
    """
    repo = root / "repo"
    experiments = repo / "experiments"
    shutil.copytree(REPO / "experiments" / "schema", experiments / "schema")
    (experiments / "splits").mkdir()
    (experiments / "splits" / "example-pool.json").write_text(
        json.dumps(split_document(), indent=2)
    )
    experiment = experiments / EXPERIMENT
    experiment.mkdir()
    (experiment / "plan.toml").write_text(plan or plan_toml())
    (repo / "harbor").mkdir()
    (repo / PROFILE_PATH).write_text(PROFILE_TOML)
    git(repo, "init", "-q")
    merge_to_main(repo, "Add a made-up experiment")
    return experiment


def merge_to_main(repo: Path, message: str = "Change the made-up experiment") -> None:
    """Commit every change in the made-up repository and mark it as the fetched main branch."""
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", message)
    git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")


def record_lines(
    commit: str,
    end_reason: str | None = "completed",
    command: str = "pytest -q",
    profile: dict[str, Any] | None = None,
    dirty: bool = False,
) -> list[dict[str, Any]]:
    """A made-up session record: one reply, one failed call that spent tokens, one command."""
    lines: list[dict[str, Any]] = [
        {
            "type": "session_started",
            "schema_version": 3,
            "halter": {"version": "0.1.0", "commit": commit, "dirty": dirty},
            "profile_sha256": PROFILE_SHA256,
            "profile": RECORDED_PROFILE if profile is None else profile,
        },
        {
            "type": "model_call_failed",
            "usage": {
                "input_tokens": 100,
                "cache_read_tokens": 0,
                "cache_write_tokens": 0,
                "output_tokens": 0,
            },
            "cost_usd": 0.00005,
        },
        {
            "type": "assistant_message",
            "usage": {
                "input_tokens": 1000,
                "cache_read_tokens": 4000,
                "cache_write_tokens": 500,
                "output_tokens": 200,
            },
            "cost_usd": 0.0014,
            "model": "example-model-1",
            "backend": "fp-example",
        },
        {"type": "tool_call_started", "name": "shell", "input": {"command": command}},
    ]
    if end_reason is not None:
        lines.append({"type": "prompt_ended", "reason": end_reason})
    return lines


def write_record(agent_dir: Path, lines: list[dict[str, Any]], session: str = "s1") -> Path:
    """Write a record where the Harbor adapter leaves it."""
    folder = agent_dir / "halter" / session
    folder.mkdir(parents=True)
    path = folder / "record.jsonl"
    path.write_text("".join(json.dumps(line) + "\n" for line in lines))
    return path


AGENT_OF_ARM = {"baseline": "halter-baseline", "candidate": "halter-candidate"}
COMMIT_OF_ARM = {"baseline": BASELINE_COMMIT, "candidate": CANDIDATE_COMMIT}


def made_up_trial(task: str, arm: str, number: int, outcome: int | str) -> MadeUpTrial:
    """A trial of one arm that passed (1), failed (0) or was lost to the named class."""
    lost = isinstance(outcome, str)
    return MadeUpTrial(
        name=f"{task}__{arm}-{number}",
        task=task,
        agent=AGENT_OF_ARM[arm],
        rewards=None if lost else {"reward": outcome},
        exception=outcome if lost else None,
        tokens=None if lost else (1000, 300, 50),
        digest=digest_of(task),
    )


def write_jobs(
    root: Path, outcomes: dict[tuple[str, str], list[int | str]], with_records: bool = True
) -> list[Path]:
    """Write one job per benchmark from each task and arm's outcomes, with a record per trial.

    Tasks and arms not in `outcomes` pass both tries.
    """
    jobs = []
    for bench in ("bench-a", "bench-b"):
        trials = [
            made_up_trial(task, arm, number, outcome)
            for task_bench, task in DEV_TASKS
            if task_bench == bench
            for arm in ("baseline", "candidate")
            for number, outcome in enumerate(outcomes.get((task, arm), [1, 1]))
        ]
        job = write_job(root, trials, name=f"job-{bench}")
        if with_records:
            for trial in trials:
                arm = "baseline" if trial.agent == "halter-baseline" else "candidate"
                write_record(job / trial.name / "agent", record_lines(COMMIT_OF_ARM[arm]))
        jobs.append(job)
    return jobs
