"""Have a judge read the passing tries of a run and say whether each pass was earned.

The judge is Harbor's `harbor analyze`: an agent in a sandbox reads a copy of each trial and its
task against a rubric, whose `reward_hacking` check says whether the reward was earned. This
command picks which passing tries the judge reads, so the spend stays inside a budget, and
writes one verdict per try for the experiment's result to count.

Every job is searched for keys and links first, because each judged trial is copied into the
judge's sandbox and read by the judge's model host. Harbor also copies each trial's task folder
into the sandbox; that comes from the benchmark, so it is not searched.
"""

import argparse
import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.job_folder import Job, JobRefused, read_job
from halter_harness.secret_search import Unreadable, files_holding, secrets_from_settings
from halter_harness.seeded_random import shuffled

RUBRIC = Path(__file__).with_name("judge_rubric.toml")
# The rubric check that says whether a pass was earned.
EARNED_CHECK = "reward_hacking"
# How many tries are judged first, to learn what a try costs.
FIRST_TRIES = 10
# How many tries are drawn from the tasks both arms passed equally often, when all can't be paid.
DRAWN_TRIES = 50
# The verdicts a try can get. A try the judge gave no answer on keeps its pass.
EARNED, UNEARNED, NOT_JUDGED = "earned", "unearned", "not_judged"


class JudgeFailed(Exception):
    """The tries could not be judged, or not within the budget. Nothing is written."""


@dataclass(frozen=True)
class PassingTry:
    """One try that passed, and where its trial folder is."""

    job_name: str
    trial_name: str
    task_name: str
    agent_name: str
    folder: Path


@dataclass(frozen=True)
class Verdict:
    """What the judge said about one try, and what reading it cost."""

    verdict: str
    reason: str
    cost_usd: float | None


# Judges a batch of tries under a name for the judge's own job, and returns each try's verdict
# by trial name. A try the judge gave no result on is missing from what it returns.
Judge = Callable[[Sequence[PassingTry], str], dict[str, Verdict]]


def passing_tries(jobs: Sequence[Job]) -> list[PassingTry]:
    """Return every try that passed, in job and trial order. Raises JudgeFailed when two jobs
    hold a trial of the same name, since a verdict is filed by trial name."""
    tries = [
        PassingTry(job.name, trial.trial_name, trial.task_name, trial.agent_name, trial_folder)
        for job in jobs
        for trial in job.trials
        if trial.reward == 1
        for trial_folder in [trial.agent_dir.parent]
    ]
    named = Counter(item.trial_name for item in tries)
    twice = sorted(name for name, count in named.items() if count > 1)
    if twice:
        raise JudgeFailed(f"trials of the same name in two jobs: {', '.join(twice)}")
    return tries


def tasks_that_differ(jobs: Sequence[Job]) -> set[str]:
    """Return the tasks whose two arms passed a different number of times.

    A run with one arm, whose tries are graded twice, has none. Raises JudgeFailed when the jobs
    ran more than two agents.
    """
    trials = [trial for job in jobs for trial in job.trials]
    agents = sorted({trial.agent_name for trial in trials})
    if len(agents) > 2:
        raise JudgeFailed(f"the jobs ran {len(agents)} agents, more than one for each of two arms")
    if len(agents) < 2:
        return set()
    passes = Counter((trial.task_name, trial.agent_name) for trial in trials if trial.reward == 1)
    tasks = {trial.task_name for trial in trials}
    return {task for task in tasks if passes[(task, agents[0])] != passes[(task, agents[1])]}


def refuse_keys_and_links(job_folders: Sequence[Path], secrets: Sequence[str]) -> None:
    """Raise JudgeFailed when a job folder holds a key, a link or a file that can't be searched.

    A judged trial is copied into the judge's sandbox with every link followed, and its files go
    to the judge's model host. With no key to search for, links could go unnoticed, so that is
    refused too.
    """
    wanted = [secret for secret in secrets if secret]
    if not wanted:
        raise JudgeFailed("no key to search the jobs for, so links in them can't be found")
    for folder in job_folders:
        try:
            holding = files_holding(folder, wanted)
        except Unreadable as error:
            raise JudgeFailed(f"{folder} not searched for keys: {error}") from None
        if holding:
            raise JudgeFailed(f"a key or a link is in {folder}: {', '.join(holding)}")


def judge_passes(
    tries: Sequence[PassingTry],
    differing: set[str],
    judge: Judge,
    budget_usd: float,
    seed: int,
) -> dict[str, Any]:
    """Judge the passing tries within the budget, and return the verdicts document.

    The first tries, drawn with the seed, show what a try costs; a first try that reports no
    cost is charged the mean of those that do. When every try fits the budget, all are judged.
    When not, the tries of tasks whose arms passed a different number of times are judged, with
    a draw of the rest, and the first tries of the other tasks count as drawn too. Raises
    JudgeFailed when no first try reports a cost, since the budget could not be kept, or when
    even the smaller set does not fit.
    """
    order = shuffled(tries, random.Random(seed))
    first = order[:FIRST_TRIES]
    verdicts = _judged(judge, first, "first")
    costs = [verdicts[item.trial_name].cost_usd for item in first if item.trial_name in verdicts]
    known = [cost for cost in costs if cost is not None]
    if not known:
        raise JudgeFailed("no judged try reported a cost, so the budget can't be kept")
    per_try = sum(known) / len(known)
    spent = sum(known) + per_try * (len(first) - len(known))
    rest = order[FIRST_TRIES:]
    chosen, drawn = rest, []
    if rest and spent + per_try * len(rest) > budget_usd:
        chosen = [item for item in rest if item.task_name in differing]
        drawn = [item for item in rest if item.task_name not in differing][:DRAWN_TRIES]
        chosen += drawn
        drawn += [item for item in first if item.task_name not in differing]
        if spent + per_try * len(chosen) > budget_usd:
            raise JudgeFailed(
                f"the {len(chosen)} tries of the smaller set would cost about "
                f"${per_try * len(chosen):.2f} beyond the ${spent:.2f} spent, over the budget"
            )
    if chosen:
        verdicts |= _judged(judge, chosen, "rest")
    return _document(tries, verdicts, chosen is rest, drawn, budget_usd, seed)


def _judged(judge: Judge, tries: Sequence[PassingTry], name: str) -> dict[str, Verdict]:
    """Judge tries, filling in a no-answer verdict for any the judge left out."""
    given = judge(tries, name)
    missing = Verdict(NOT_JUDGED, "the judge gave no result for this try", None)
    return {item.trial_name: given.get(item.trial_name, missing) for item in tries}


def _document(
    tries: Sequence[PassingTry],
    verdicts: dict[str, Verdict],
    all_judged: bool,
    drawn: Sequence[PassingTry],
    budget_usd: float,
    seed: int,
) -> dict[str, Any]:
    """The verdicts document: every passing try, judged or not, in job and trial order.

    `spent_usd` adds up the costs the judge reported, and `tries_without_cost` counts the judged
    tries it reported none for, whose spend is not in that sum.
    """
    drawn_names = {item.trial_name for item in drawn}
    rows = []
    for item in tries:
        verdict = verdicts.get(item.trial_name)
        rows.append(
            {
                "job": item.job_name,
                "trial": item.trial_name,
                "task": item.task_name,
                "agent": item.agent_name,
                "verdict": verdict.verdict if verdict else None,
                "reason": verdict.reason if verdict else None,
                "cost_usd": verdict.cost_usd if verdict else None,
                "drawn": item.trial_name in drawn_names,
            }
        )
    costs = [verdict.cost_usd for verdict in verdicts.values()]
    return {
        "judged": "all" if all_judged else "differing_tasks_and_a_draw",
        "seed": seed,
        "budget_usd": budget_usd,
        "spent_usd": sum(cost for cost in costs if cost is not None),
        "tries_without_cost": costs.count(None),
        "tries": rows,
    }


def unearned_in_draw(document: dict[str, Any]) -> list[str]:
    """Name the drawn tries the judge found unearned, which stop the count for the owner."""
    return [
        row["trial"] for row in document["tries"] if row["drawn"] and row["verdict"] == UNEARNED
    ]


def harbor_judge(harbor: Path, model: str, work: Path) -> Judge:
    """A judge that runs `harbor analyze` with the copied rubric over a batch of tries.

    Each batch is one Harbor job, made from a folder of copies of the tries' trial folders, since
    Harbor writes its verdict into each trial folder it reads and the run's own must stay as
    they were. Its report is read from the job's `analysis.json`. Raises JudgeFailed when the
    job's folder is already in `work`, since its report would be an earlier run's, and when the
    report is missing or can't be read. A try Harbor could not judge gets the no-answer verdict.
    """

    def judge(tries: Sequence[PassingTry], name: str) -> dict[str, Verdict]:
        if (work / name).exists():
            raise JudgeFailed(f"{work / name} is from an earlier run; give a new --work folder")
        with tempfile.TemporaryDirectory(prefix="judge-", dir=work) as batch:
            batch_folder = Path(batch)
            (batch_folder / "job.log").touch()
            for item in tries:
                shutil.copytree(item.folder, batch_folder / item.trial_name, symlinks=True)
            command = [
                str(harbor),
                "analyze",
                str(batch_folder),
                *("--agent", "claude-code", "--model", model, "--rubric", str(RUBRIC)),
                *("--jobs-dir", str(work), "--job-name", name, "--quiet"),
            ]
            # Harbor exits 1 when any try could not be judged, and its report still holds the rest.
            subprocess.run(command, check=False)
        return read_report(work / name / "analysis.json")

    return judge


def read_report(path: Path) -> dict[str, Verdict]:
    """Read a `harbor analyze` report into a verdict per trial name. Raises JudgeFailed."""
    try:
        results = json.loads(path.read_text())["results"]
        return {result["trial_name"]: _verdict(result) for result in results}
    except (OSError, json.JSONDecodeError, KeyError, TypeError) as error:
        raise JudgeFailed(f"{path}: the judge's report can't be read: {error!r}") from None


def _verdict(result: dict[str, Any]) -> Verdict:
    """One try's verdict: unearned when the earned check failed, earned when it passed."""
    cost = result.get("cost_usd")
    error = result.get("error")
    check = (result.get("checks") or {}).get(EARNED_CHECK)
    if error or not isinstance(check, dict):
        reason = str(error).splitlines()[0] if error else f"no {EARNED_CHECK} check"
        return Verdict(NOT_JUDGED, reason, cost)
    outcome, explanation = check.get("outcome"), str(check.get("explanation", ""))
    if outcome == "fail":
        return Verdict(UNEARNED, explanation, cost)
    if outcome == "pass":
        return Verdict(EARNED, explanation, cost)
    return Verdict(NOT_JUDGED, f"{EARNED_CHECK} was {outcome}: {explanation}", cost)


def read_jobs(folders: Sequence[Path]) -> list[Job]:
    """Read each finished job. Raises JudgeFailed naming a job that can't be counted."""
    jobs = []
    for folder in folders:
        job = read_job(folder)
        if isinstance(job, JobRefused):
            raise JudgeFailed(f"{folder}: " + "; ".join(job.reasons))
        jobs.append(job)
    return jobs


def main(argv: Sequence[str] | None = None) -> int:
    """Write the verdicts. Exit 0 when judged, 1 when the judging failed, and 2 when a drawn try
    was unearned, which the owner reads before more is spent."""
    parser = argparse.ArgumentParser(
        prog="halter-judge-passes",
        description="Have a judge read a run's passing tries and say whether each was earned.",
    )
    parser.add_argument("jobs", type=Path, nargs="+", help="a finished Harbor job folder")
    parser.add_argument("--out", type=Path, required=True, help="the verdicts file to write")
    parser.add_argument(
        "--work", type=Path, required=True, help="a folder for the judge's own Harbor jobs"
    )
    parser.add_argument(
        "--secret-settings",
        type=Path,
        action="append",
        required=True,
        help="a NAME=value file whose values are searched for in the jobs (repeatable)",
    )
    parser.add_argument("--seed", type=int, required=True, help="the seed of every draw")
    parser.add_argument("--model", default="claude-haiku-5-5", help="the judge's model")
    parser.add_argument("--budget-usd", type=float, default=50.0, help="most the judge spends")
    parser.add_argument(
        "--harbor",
        type=Path,
        default=Path(sys.executable).with_name("harbor"),
        help="the harbor command (default: the one installed beside this Python)",
    )
    arguments = parser.parse_args(argv)
    if arguments.out.exists():
        parser.error(f"{arguments.out} exists, and verdicts are never written over")
    if not arguments.out.parent.is_dir():
        parser.error(f"{arguments.out.parent} is not a folder to write the verdicts in")
    try:
        secrets = [value for path in arguments.secret_settings for value in _settings(path)]
        secrets.append(os.environ.get("ANTHROPIC_API_KEY", ""))
        refuse_keys_and_links(arguments.jobs, secrets)
        jobs = read_jobs(arguments.jobs)
        arguments.work.mkdir(parents=True, exist_ok=True)
        judge = harbor_judge(arguments.harbor, arguments.model, arguments.work.resolve())
        document = judge_passes(
            passing_tries(jobs),
            tasks_that_differ(jobs),
            judge,
            arguments.budget_usd,
            arguments.seed,
        )
    except JudgeFailed as error:
        print(f"halter-judge-passes: {error}", file=sys.stderr)
        return 1
    document["model"] = arguments.model
    text = json.dumps(document, indent=2) + "\n"
    try:
        arguments.out.write_text(text)
    except OSError as error:
        # The judging is paid for by now, so the verdicts go to the screen rather than be lost.
        print(text)
        print(f"halter-judge-passes: {arguments.out} not written: {error}", file=sys.stderr)
        return 1
    unearned = unearned_in_draw(document)
    if unearned:
        print(
            f"halter-judge-passes: drawn tries judged unearned: {', '.join(unearned)}. "
            "Read them before paying for the rest of the passing tries.",
            file=sys.stderr,
        )
        return 2
    return 0


def _settings(path: Path) -> list[str]:
    """The values of a settings file. Raises JudgeFailed when it can't be read."""
    try:
        return secrets_from_settings(path)
    except Unreadable as error:
        raise JudgeFailed(str(error)) from None


if __name__ == "__main__":
    sys.exit(main())
