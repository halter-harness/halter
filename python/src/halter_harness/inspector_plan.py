"""Read which inspectors a measurement tries, and lay their inspections out as Harbor jobs.

The file `inspector.toml` beside the plan names them. An arm is one inspector: a profile, its
instructions and the half of the tasks it works on. Harbor runs each agent of a job on each of its
tasks, so a job holds a block of tries: the same numbers of every task in it.
"""

import hashlib
import tomllib
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.inspected_tries import (
    CHOOSE,
    READ,
    TRIES_FILE,
    ChosenTry,
    read_tries,
)
from halter_harness.inspections import NotRead
from halter_harness.job_files import HalterArm, RunSettings, inspection_job
from halter_harness.reports_to_check import read_reports

ARMS_FILE = "inspector.toml"
# Where the tries are, from the repository's folder. Git ignores it, since they hold real traces.
TRIES_FOLDER = "inspected-tries"
# In the experiment's `kept_folder`: the instructions that did best on the first half.
CHOSEN_FILE = "chosen-instructions.md"

# A session that is carried on ends well before its task's own time limit of 90 minutes. That leaves
# time for the commands of the reports. A limit that came in the middle of one would leave the work
# half put back when it is graded.
_MOST_SECONDS_CARRIED_ON = 3600


class BadInspectorPlan(Exception):
    """The file of the arms or the tries can't be used, for the reasons given."""


@dataclass(frozen=True)
class InspectorArm:
    """One inspector: its profile and its instructions, both files. With no instructions it gets the
    ones the first half chooses. `most_passed` is how many of each task's passed tries it inspects
    at most, None for all. One that `checks_reports` gets the reports that lie beside each try.

    One that `carries_on` inspects nothing: the model that made the try goes on with its own
    session, and the instructions are the next message to it. With `gives_reports` the reports
    stand below that."""

    name: str
    half: str
    profile: Path
    instructions: Path | None
    most_passed: int | None
    checks_reports: bool
    carries_on: bool
    gives_reports: bool

    @property
    def needs_reports(self) -> bool:
        """Whether each try needs reports beside it. A session that is carried on without them is
        held against them all the same."""
        return self.checks_reports or self.carries_on


@dataclass(frozen=True)
class JudgeSettings:
    """The Claude model that judges the findings, its prices and the most it may cost."""

    model: str
    input_usd_per_million: float
    output_usd_per_million: float
    cost_cap_usd: float


@dataclass(frozen=True)
class InspectorPlan:
    """The arms, the commit of the Halter they run, the judge and the tries. There is no judge when
    nobody is to judge the findings."""

    commit: str
    trial_cost_cap_usd: float
    judge: JudgeSettings | None
    arms: tuple[InspectorArm, ...]
    tries: tuple[ChosenTry, ...]
    tries_folder: Path
    kept_folder: Path
    """What this experiment keeps of its judging. Another one over the same tries has its own."""

    def of_half(self, half: str) -> list[InspectorArm]:
        """The arms that work on `half`."""
        return [arm for arm in self.arms if arm.half == half]


def has_arms(experiment: Path) -> bool:
    """Whether the experiment measures inspectors."""
    return (experiment / ARMS_FILE).is_file()


def read_arms(experiment: Path) -> dict[str, Any]:
    """The file of the arms as it is written. Raises BadInspectorPlan when it can't be read."""
    try:
        return tomllib.loads((experiment / ARMS_FILE).read_text())
    except (OSError, ValueError) as error:
        raise BadInspectorPlan(f"{experiment / ARMS_FILE} can't be read: {error}") from error


def profiles_of(experiment: Path) -> list[tuple[str, Path]]:
    """Each arm's name and profile."""
    try:
        return [(arm["name"], experiment / arm["profile"]) for arm in read_arms(experiment)["arm"]]
    except (KeyError, TypeError) as error:
        raise BadInspectorPlan(f"{experiment / ARMS_FILE}: {error!r} is missing") from error


def read_inspector_plan(experiment: Path) -> InspectorPlan:
    """The arms of the experiment's folder, and the tries that lie in the repository's folder.

    Raises BadInspectorPlan when the tries are not the ones the file names, no arm is named, the
    half of an arm has no try, an arm names no half or a file that is not there, a try has no
    reports for an arm that needs them, or an arm waits for a choice that nobody makes. One of the
    halves may have no arm, and then it is left alone.
    """
    written = read_arms(experiment)
    tries_folder = experiment.parent.parent / TRIES_FOLDER
    try:
        listed = hashlib.sha256((tries_folder / TRIES_FILE).read_bytes()).hexdigest()
        if listed != written["tries_sha256"]:
            raise BadInspectorPlan(f"{tries_folder} holds other tries than {ARMS_FILE} names")
        plan = InspectorPlan(
            commit=written["commit"],
            trial_cost_cap_usd=written["trial_cost_cap_usd"],
            judge=JudgeSettings(**written["judge"]) if "judge" in written else None,
            arms=tuple(_arm(arm, experiment) for arm in written.get("arm", [])),
            tries=tuple(read_tries(tries_folder)),
            tries_folder=tries_folder,
            kept_folder=tries_folder / f"judged-{experiment.name}",
        )
    except OSError as error:
        raise BadInspectorPlan(f"the tries can't be read: {error}") from error
    except (KeyError, TypeError) as error:
        raise BadInspectorPlan(f"{experiment / ARMS_FILE}: {error!r} is missing") from error
    repeated = [name for name, count in Counter(arm.name for arm in plan.arms).items() if count > 1]
    problems = [f"two arms are named {name}" for name in repeated]
    problems += [
        f"{arm.name}: no half is named {arm.half}"
        for arm in plan.arms
        if arm.half not in (CHOOSE, READ)
    ]
    if not plan.arms:
        problems.append(f"{ARMS_FILE} names no arm")
    problems += [
        f"no try is in the half {half}"
        for half in (CHOOSE, READ)
        if plan.of_half(half) and not any(one.half == half for one in plan.tries)
    ]
    if not plan.of_half(CHOOSE):
        problems += [
            f"{arm.name}: no arm works on the half {CHOOSE}, so no instructions are chosen for it"
            for arm in plan.of_half(READ)
            if arm.instructions is None
        ]
    if plan.judge is None:
        problems += [
            f"{arm.name}: without a judge no instructions are chosen for it"
            for arm in plan.of_half(READ)
            if arm.instructions is None
        ]
    problems += [
        f"{arm.name}: the half {CHOOSE} chooses the instructions, so it can't wait for them"
        for arm in plan.of_half(CHOOSE)
        if arm.instructions is None
    ]
    files = [file for arm in plan.arms for file in (arm.profile, arm.instructions)]
    problems += [f"{file} is not there" for file in files if file and not file.is_file()]
    checked = {arm.half for arm in plan.arms if arm.needs_reports}
    for one in plan.tries:
        if one.half in checked:
            try:
                read_reports(one.folder(tries_folder))
            except NotRead as error:
                problems.append(str(error))
    if problems:
        raise BadInspectorPlan("\n".join(problems))
    return plan


def _arm(arm: dict[str, Any], experiment: Path) -> InspectorArm:
    chosen = arm["instructions"] == "chosen"
    return InspectorArm(
        name=arm["name"],
        half=arm["half"],
        profile=experiment / arm["profile"],
        instructions=None if chosen else experiment / arm["instructions"],
        most_passed=arm.get("most_passed_tries_of_a_task"),
        checks_reports=arm.get("checks_reports", False),
        carries_on=arm.get("carries_on", False),
        gives_reports=arm.get("gives_reports", False),
    )


@dataclass(frozen=True)
class Block:
    """A block of tries: every number in `numbers` of every task in `tasks`, by name and digest."""

    tasks: tuple[tuple[str, str], ...]
    numbers: range


def blocks(tries: Sequence[ChosenTry], half: str, most_passed: int | None) -> list[Block]:
    """The tries of `half` as blocks that hold each of them once. Of each task all failed tries are
    in, and `most_passed` of the passed ones at most."""
    counts: Counter[tuple[str, str]] = Counter()
    passed: Counter[str] = Counter()
    for one in sorted(tries, key=lambda one: (one.task, one.number)):
        passed[one.task] += one.passed
        if one.half == half and (most_passed is None or passed[one.task] <= most_passed):
            counts[one.task, one.digest] += 1
    # A task's failed tries have the lowest numbers, so its first ones are the ones that are in.
    ends = sorted(set(counts.values()))
    return [
        Block(
            tasks=tuple(sorted(task for task, count in counts.items() if count >= end)),
            numbers=range(start + 1, end + 1),
        )
        for start, end in zip([0, *ends], ends, strict=False)
    ]


def planned_tries(plan: InspectorPlan, half: str) -> dict[str, int]:
    """How many tries each arm that works on `half` is to inspect."""
    return {
        arm.name: sum(
            len(block.tasks) * len(block.numbers)
            for block in blocks(plan.tries, half, arm.most_passed)
        )
        for arm in plan.of_half(half)
    }


def inspection_jobs(
    plan: InspectorPlan, half: str, run: RunSettings, halters: dict[str, HalterArm]
) -> list[dict[str, Any]]:
    """The jobs of the arms that work on `half`. `halters` gives each arm's build and model host.

    Arms that inspect the same tries share their jobs, so they work side by side.
    """
    jobs = []
    arms = plan.of_half(half)
    for most_passed in dict.fromkeys(arm.most_passed for arm in arms):
        together = [arm for arm in arms if arm.most_passed == most_passed]
        for block in blocks(plan.tries, half, most_passed):
            agents = [
                _agent(plan, arm, number, halters[arm.name])
                for number in block.numbers
                for arm in together
            ]
            part = f"{half}-{len(jobs) + 1}"
            jobs.append(inspection_job(run, part, agents, block.tasks))
    return jobs


def _agent(
    plan: InspectorPlan, arm: InspectorArm, number: int, halter: HalterArm
) -> dict[str, Any]:
    """The inspections of one arm of try `number` of each task, as a Harbor agent."""
    settings = {
        "binaries": str(halter.binaries),
        "profile": str(halter.profile),
        "max_cost_usd": plan.trial_cost_cap_usd,
        "tries": str(plan.tries_folder),
        "number": number,
        "arm": arm.name,
        "instructions": str(arm.instructions or plan.of_half(CHOOSE)[0].instructions),
    }
    if arm.checks_reports:
        settings["checks_reports"] = True
    if arm.instructions is None:
        # The job is laid out before the first half is judged, and that may fail to choose.
        settings["chosen_instructions"] = str(plan.kept_folder / CHOSEN_FILE)
    agent = "inspector_agent:InspectorAgent"
    if arm.carries_on:
        agent = "carried_on_agent:CarriedOnAgent"
        settings["gives_reports"] = arm.gives_reports
        settings["max_seconds"] = _MOST_SECONDS_CARRIED_ON
    return {
        "import_path": f"halter_harness.{agent}",
        "kwargs": settings,
        "extra_allowed_hosts": [halter.model_host],
    }
