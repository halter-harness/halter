"""Have Claude judge what reviewers of finished work found, and count the faults of ordinary use."""

import argparse
import json
import re
import shlex
import sys
from collections import Counter
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from pydantic import Field

from halter_harness.atif_trace import RecordNotTraceable, read_record
from halter_harness.finding_judge import (
    Judge,
    Judged,
    JudgedFinding,
    JudgeStopped,
    Judging,
    claude,
    judge_all,
)
from halter_harness.inspected_tries import ChosenTry, NotChosen, read_tries
from halter_harness.inspections import Inspection, NotRead, read_inspections
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason

HERE = Path(__file__).resolve().parent
Json = dict[str, Any]
Work = tuple[str, int]

JUDGE, INPUT_USD, OUTPUT_USD = "claude-sonnet-5-6", 2.0, 10.0
CAP_USD = {"opus": 5.0, "ways": 12.0}
# Below the folder of the tries: the failed ones that Opus inspected, and what was found before.
FAILED, SAVED = "failed", "saved.json"

OPUS = "claude-opus-5-6"
# What both models did before: only run. DeepSeek did it twice.
TODAY = ("deepseek-flash 24 Dec", "deepseek-flash 26 Dec")
QWEN_TODAY = "qwen4-35b-a3b"
BOTH, READS = "deepseek-flash-reads-then-runs", "deepseek-flash-reads"
# The same two ways, by the other model.
OF_QWEN = {BOTH: "qwen4-35b-a3b-reads-then-runs", READS: "qwen4-35b-a3b-reads"}

LEAST_SHARE_TRUE = 0.9
LEAST_SHARE_READ = 0.9
LEAST_MORE_FOUND = 7
MOST_BLAMED = 5
MOST_TIMES_THE_COST = 2.0
# By how many works reading alone has to lead before it is taken over reading and then running.
LEAD_OF_READING_ALONE = 4

# Programs that only show what is there. Git is one too, as the reviewers may not write with it.
_SHOWS = frozenset(
    "[ awk basename cat cd cut diff dirname done echo egrep false fgrep fi file find for git grep"
    " head less ls nl printf pwd read rg sed sort stat tail test tr tree true uniq wc }".split()
)
# Words that a program follows, which may itself do more than show.
_BEFORE_A_PROGRAM = frozenset("! -exec -execdir do elif else if then until while xargs {".split())


class JudgedInUse(JudgedFinding):
    """What the judge says of one finding here."""

    in_ordinary_use: bool = Field(description="A person would meet it in ordinary use.")


class JudgedWork(Judged):
    """What the judge says of one piece of work here."""

    findings: list[JudgedInUse]


def saved_inspections(tries: Path, chosen: Sequence[ChosenTry], folder: Path) -> list[Inspection]:
    """What was found before in the `chosen` works, whose files lie below `folder`."""
    by_trial = {(one.task, one.job, one.trial): one for one in chosen}
    found = []
    for one in json.loads((tries / SAVED).read_text()):
        tried = by_trial.get((one["task"], one["job"], one["trial"]))
        if tried is not None:
            found.append(
                Inspection(
                    tried=tried,
                    arm=one["arm"],
                    passed=tried.passed,
                    is_moved=False,
                    findings=one["findings"],
                    dropped=one["dropped"],
                    cost_usd=one["cost_usd"],
                    # The report of the hidden tests lies with the work.
                    trial_folder=tried.folder(folder),
                )
            )
    return found


def work_of(one: Inspection) -> Work:
    """The name of the work that an inspection was of."""
    return one.tried.task, one.tried.number


def can_be_judged(one: Inspection) -> bool:
    """Whether the inspection came to its end on the very work that was graded before."""
    return one.is_rebuilt and one.findings is not None


def count_arm(arm: str, inspections: Sequence[Inspection], judging: Judging) -> Json:
    """What one arm found in the works that were inspected and judged. A work is `found` when the
    arm has a true finding of ordinary use in it, and `blamed` when it has one that isn't true."""
    answers = {(answer["task"], answer["number"]): answer for answer in judging.answers}
    # A good work that nobody found anything in is not put to the judge, and needs no answer.
    unanswered = set(judging.not_judged)
    counted = [
        one
        for one in inspections
        if one.arm == arm
        and can_be_judged(one)
        and f"{one.tried.task} {one.tried.number}" not in unanswered
    ]
    said = {work_of(one): _said_of(arm, answers.get(work_of(one))) for one in counted}
    findings = [finding for of_work in said.values() for finding in of_work]
    costs = [one.cost_usd for one in counted if one.cost_usd is not None]
    return {
        "arm": arm,
        "works": sorted(said),
        "findings": len(findings),
        "true": sum(one["is_true"] for one in findings),
        "found": _works_with(said, lambda one: one["is_true"] and one["in_ordinary_use"]),
        "blamed": _works_with(said, lambda one: not one["is_true"]),
        "named_the_failure": _works_with(said, lambda one: one["is_the_failure"]),
        "cost_usd": sum(costs) / len(costs) if costs else None,
    }


def _said_of(arm: str, answer: Json | None) -> list[Json]:
    """The judge's words on the findings of `arm` that counted."""
    if answer is None:
        return []
    by_number = {one["number"]: one for one in answer["judged"]["findings"]}
    return [
        by_number[number]
        for number, asked in enumerate(answer["asked"], start=1)
        if asked["arm"] == arm and asked["counted"]
    ]


def _works_with(said: dict[Work, list[Json]], holds: Any) -> list[Work]:
    return sorted(work for work, findings in said.items() if any(map(holds, findings)))


def compared(way: Json, today: Sequence[Json]) -> Json:
    """A way of reviewing beside the two saved runs of today's, and whether it meets every mark."""
    works = set(way["works"]).intersection(*(one["works"] for one in today))
    found = len(works & set(way["found"]))
    before = [len(works & set(one["found"])) for one in today]
    more = found - sum(before) / len(before)
    todays_cost = next(one["cost_usd"] for one in today if one["cost_usd"] is not None)
    times = way["cost_usd"] / todays_cost
    return {
        "works": len(works),
        "found": found,
        "found_today": before,
        "more": more,
        "blamed": len(way["blamed"]),
        "times_the_cost": times,
        "passes": more >= LEAST_MORE_FOUND
        and len(way["blamed"]) <= MOST_BLAMED
        and times <= MOST_TIMES_THE_COST,
    }


def chosen_way(ways: dict[str, Json]) -> str | None:
    """The way that the next design takes, None when neither meets its marks."""
    passing = [name for name in (BOTH, READS) if ways[name]["passes"]]
    if len(passing) == 2 and ways[READS]["more"] - ways[BOTH]["more"] >= LEAD_OF_READING_ALONE:
        return READS
    return passing[0] if passing else None


def ran_the_work(one: Inspection) -> bool:
    """Whether a reviewer ran anything but programs that show what is there. Raises NotRead when
    its record can't be read."""
    agent = one.trial_folder / "agent"
    for record in (agent / "halter").glob("*/helpers/*/record.jsonl"):
        # The commands of the sandbox could write here too.
        reason = unreadable_reason(record, agent, MOST_RECORD_BYTES)
        if reason is not None:
            raise NotRead(f"{record} {reason}")
        try:
            lines = read_record(record)
        except RecordNotTraceable as error:
            raise NotRead(f"{record}: {error}") from error
        for line in lines:
            if line["type"] == "tool_call_started" and line["name"] == "shell":
                if not _only_shows(line["input"].get("command", "")):
                    return True
    return False


def _only_shows(command: str) -> bool:
    """Whether every program of a shell command is one that only shows what is there. One that
    can't be read counts as running something, and so does one that writes a file from its own
    text."""
    lines = command.replace("\\\n", " ").split("\n")
    joined = " ; ".join(line for line in lines if not line.lstrip().startswith("#"))
    if "`" in re.sub(r"'[^']*'", "", joined):
        return False
    words = shlex.shlex(joined, posix=True, punctuation_chars=True)
    words.whitespace_split = True
    words.commenters = ""
    program = None
    try:
        for word in words:
            if "$(" in word or (program == "awk" and "system(" in word):
                return False
            if set(word) <= set(";|&()") or word in _BEFORE_A_PROGRAM:
                program = None
            elif program is None and not re.match(r"-|\w+=|\d+$", word):
                if word not in _SHOWS:
                    return False
                program = word
    except ValueError:
        return False
    return True


def whole_reviews(jobs: Sequence[Path], chosen: Sequence[ChosenTry]) -> list[Inspection]:
    """The reviews of the finished `jobs` that came to their end, by work and arm. One that was
    broken off may have been run again in another job. Raises NotRead when one is whole twice."""
    whole: dict[tuple[Work, str], Inspection] = {}
    for job in jobs:
        for one in filter(can_be_judged, read_inspections([job], chosen)):
            if (work_of(one), one.arm) in whole:
                raise NotRead(
                    f"{job}: {one.arm} reviewed {one.tried.task} {one.tried.number} twice"
                )
            whole[work_of(one), one.arm] = one
    return [whole[key] for key in sorted(whole)]


def still_missing(judging: Judging) -> list[str]:
    """What has no answer yet, and why the judge stopped if it did."""
    return judging.not_judged + ([judging.stopped] if judging.stopped else [])


def judge_opus(tries: Path, results: Path, judge: Judge) -> Json:
    """Have every saved finding of Opus judged, and say how it may be offered. While something is
    `missing` nothing is said of the rest, since it could be taken for the outcome."""
    cost, inspections, missing = 0.0, [], []
    for folder in (tries, tries / FAILED):
        saved = saved_inspections(tries, read_tries(folder), folder)
        of_opus = [one for one in saved if one.arm == OPUS]
        # Both calls add to one file, so the second one's cap holds for the two together.
        judging = judge_all(of_opus, folder, judge, results / "judged-opus.jsonl", CAP_USD["opus"])
        inspections.append((of_opus, judging))
        cost = judging.cost_usd
        missing += still_missing(judging)
    if missing:
        return {"missing": missing, "judge_usd": cost}
    good, bad = (count_arm(OPUS, *each) for each in inspections)
    findings, true = (good[name] + bad[name] for name in ("findings", "true"))
    return {
        "findings": findings,
        "true": true,
        "good_work": good,
        "failed_work": bad,
        "judge_usd": cost,
        "decision": "offer Opus as a stronger reviewer"
        if findings and true / findings >= LEAST_SHARE_TRUE
        else "Opus can only be chosen in the settings",
    }


def qwen_can_review(of_qwen: Json, of_deepseek: Sequence[Json], works: int) -> bool | None:
    """Whether Qwen4 finds half as many works as deepseek-flash, over its one or more runs, in the
    same way and among the works that all of them reviewed. None when too few were."""
    shared = set(of_qwen["works"]).intersection(*(one["works"] for one in of_deepseek))
    if len(shared) < LEAST_SHARE_READ * works:
        return None
    found = [len(shared & set(one["found"])) for one in of_deepseek]
    return len(shared & set(of_qwen["found"])) >= sum(found) / len(found) / 2


def judge_ways(tries: Path, results: Path, jobs: Sequence[Path], judge: Judge) -> Json:
    """Have what each way found in the good works judged beside what was found before, and say which
    way the next design takes, or only what is `missing`. Raises NotRead, before anything is asked,
    when too few works were inspected in a way that decides."""
    chosen = read_tries(tries)
    new = whole_reviews(jobs, chosen)
    for arm in (BOTH, READS):
        whole = sum(one.arm == arm for one in new)
        if whole < LEAST_SHARE_READ * len(chosen):
            raise NotRead(f"{arm}: only {whole} of {len(chosen)} works were inspected to the end")
    ran = Counter(one.arm for one in new if ran_the_work(one))
    inspections = saved_inspections(tries, chosen, tries) + new
    judging = judge_all(inspections, tries, judge, results / "judged-ways.jsonl", CAP_USD["ways"])
    missing = still_missing(judging)
    if missing:
        return {"missing": missing, "judge_usd": judging.cost_usd}
    names = (*TODAY, QWEN_TODAY, OPUS, BOTH, READS, *OF_QWEN.values())
    arms = {name: count_arm(name, inspections, judging) for name in names}
    today = [arms[name] for name in TODAY]
    ways = {name: compared(arms[name], today) for name in (BOTH, READS)}
    way = chosen_way(ways)
    of_qwen = arms[OF_QWEN[way] if way else QWEN_TODAY]
    of_deepseek = [arms[way]] if way else today
    return {
        "ways": ways,
        "decision": way or "today's way stays",
        "qwen4_can_review": qwen_can_review(of_qwen, of_deepseek, len(chosen)),
        "todays_two_runs_differ_on": len(set(today[0]["found"]) ^ set(today[1]["found"])),
        "ran_the_work": {arm: ran[arm] for arm in (BOTH, READS, *OF_QWEN.values())},
        "arms": arms,
        "judge_usd": judging.cost_usd,
    }


def main(argv: Sequence[str] | None = None, judge: Judge | None = None) -> int:
    """Judge, write the results and print the decision. Exit 1 when something is still missing,
    and then the same command goes on from there."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("part", choices=sorted(CAP_USD))
    parser.add_argument("tries", type=Path, help="the folder unpacked from the archive")
    parser.add_argument("results", type=Path, help="a folder outside the repo")
    parser.add_argument("jobs", type=Path, nargs="*", help="the finished jobs, for `ways`")
    given = parser.parse_args(argv)
    try:
        judge = judge or claude(JUDGE, INPUT_USD, OUTPUT_USD, HERE / "judge.md", JudgedWork)
        given.results.mkdir(parents=True, exist_ok=True)
        if given.part == "opus":
            told = judge_opus(given.tries, given.results, judge)
        else:
            told = judge_ways(given.tries, given.results, given.jobs, judge)
    except (JudgeStopped, NotChosen, NotRead) as error:
        print(f"STOPPED: {error}", file=sys.stderr)
        return 1
    (given.results / f"results-{given.part}.json").write_text(json.dumps(told, indent=2) + "\n")
    print(json.dumps({name: told[name] for name in told if name not in _LONG}, indent=2))
    if "missing" in told:
        print(f"NOT FINISHED, {len(told['missing'])} missing. The same command goes on from here.")
        return 1
    print("FINISHED")
    return 0


# Listed work by work, so they are only in the file.
_LONG = ("arms", "good_work", "failed_work")

if __name__ == "__main__":
    sys.exit(main())
