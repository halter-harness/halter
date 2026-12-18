"""Read the judge's verdicts on a run's passing tries, and apply them to the run's tries.

halter-judge-passes writes a row for every passing try of a run, judged or not, and
halter-result reads them from `verdicts.json` in the experiment's folder. A pass the judge found
unearned counts as a failed try, and its try keeps the judge's reason, so a person can read the
trace and disagree in the notes. A try the judge gave no answer on keeps its pass, and so does
a try the judge's draw left out.
"""

import json
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.job_folder import Trial
from halter_harness.judged_passes import EARNED, NOT_JUDGED, UNEARNED

VERDICTS_NAME = "verdicts.json"
# What a passing try's row says when the judge's draw left it out, so it was never read.
NOT_CHOSEN = "not_chosen"
# A keep with more than one in this many passing tries not judged waits for a person to read why.
NOT_JUDGED_ONE_IN = 10


@dataclass(frozen=True)
class JudgedTry:
    """The judge's verdict on one passing try and its reason, or none when it was not chosen."""

    verdict: str | None
    reason: str | None


def read_verdicts(path: Path) -> dict[tuple[str, str], JudgedTry] | list[str]:
    """Read a verdicts file into each passing try's verdict, keyed by job and trial name.

    Returns every reason the file can't be used instead: it can't be read, a row is not of the
    shape halter-judge-passes writes, a try is named twice, or the judge found a drawn try
    unearned, which means every passing try has to be judged before the run is counted.
    """
    try:
        document = json.loads(path.read_text())
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
        return [f"{path}: can't be read: {error}"]
    rows = document.get("tries") if isinstance(document, dict) else None
    if not isinstance(rows, list):
        return [f"{path}: has no list of tries"]
    verdicts: dict[tuple[str, str], JudgedTry] = {}
    problems = []
    for index, row in enumerate(rows):
        read = _judged_try(row)
        if isinstance(read, str):
            problems.append(f"{path}: try {index} {read}")
            continue
        key, judged = read
        if key in verdicts:
            problems.append(f"{path}: names {key[0]}/{key[1]} twice")
        verdicts[key] = judged
    return problems or verdicts


def _judged_try(row: Any) -> tuple[tuple[str, str], JudgedTry] | str:
    """One row of the verdicts file, or what is wrong with it."""
    if not isinstance(row, dict):
        return "is not an object"
    job, trial, verdict, reason, drawn = (
        row.get(key) for key in ("job", "trial", "verdict", "reason", "drawn")
    )
    if not isinstance(job, str) or not isinstance(trial, str):
        return "has no job and trial name"
    if not isinstance(drawn, bool):
        return "does not say whether it was drawn"
    if verdict not in (EARNED, UNEARNED, NOT_JUDGED, None):
        return f"has a verdict halter-judge-passes never gives: {verdict!r}"
    if reason is not None and not isinstance(reason, str):
        return "has a reason that is not text"
    if verdict == UNEARNED and not reason:
        return "is unearned with no reason"
    if verdict == UNEARNED and drawn:
        return "was drawn and found unearned, so judge every passing try before counting"
    return (job, trial), JudgedTry(verdict, reason)


def verdict_problems(
    trials: Iterable[Trial], verdicts: Mapping[tuple[str, str], JudgedTry]
) -> list[str]:
    """Name each passing try the verdicts leave out, and each try they name that did not pass.

    The verdicts must be for this run's passing tries exactly, or they came from another run.
    """
    passing = {(trial.job_name, trial.trial_name) for trial in trials if trial.reward == 1}
    missing = sorted(passing - set(verdicts))
    extra = sorted(set(verdicts) - passing)
    return [
        f"{VERDICTS_NAME} has no row for the passing try {job}/{name}" for job, name in missing
    ] + [
        f"{VERDICTS_NAME} names {job}/{name}, which is not a passing try of these jobs"
        for job, name in extra
    ]


def judged_row(row: dict[str, Any], judged: JudgedTry | None) -> dict[str, Any]:
    """A try's row with the judge's verdict on it: an unearned pass becomes a failed try.

    A try with no row in the verdicts, which is every try when the run had no judge, is unchanged.
    """
    if judged is None:
        return row
    row = {**row, "judge_verdict": judged.verdict or NOT_CHOSEN}
    if judged.verdict == UNEARNED:
        row["reward"] = 0
        row["judge_reason"] = judged.reason
    return row


def judge_warnings(rows: Iterable[Mapping[str, Any]]) -> list[str]:
    """Name each arm with more than one in ten of its passing tries not judged."""
    passing: dict[str, int] = {}
    not_judged: dict[str, int] = {}
    for row in rows:
        arm = row["arm"]
        for one_try in row["tries"]:
            verdict = one_try.get("judge_verdict")
            passed = one_try.get("reward") == 1 or verdict == UNEARNED
            passing[arm] = passing.get(arm, 0) + passed
            not_judged[arm] = not_judged.get(arm, 0) + (verdict == NOT_JUDGED)
    return [
        f"the judge gave no answer on {not_judged[arm]} of the {arm}'s {passing[arm]} passing "
        f"tries, more than 1 in {NOT_JUDGED_ONE_IN}: a keep stands only once you have read why"
        for arm in sorted(passing)
        if not_judged[arm] * NOT_JUDGED_ONE_IN > passing[arm]
    ]
