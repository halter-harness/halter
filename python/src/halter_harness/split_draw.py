"""Draw a pool's tasks into a development split and a held-out split, a benchmark at a time.

Tasks that failed a check are removed first. The rest are drawn by project, so every task of
a project or a family lands on the same side, and a lesson learned on one can't leak into a
held-out task of the same project.
"""

import random
from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass

from halter_harness.job_folder import CheckTry
from halter_harness.seeded_random import shuffled
from halter_harness.task_pool import PoolTask

# Harbor's agent that does nothing, whose every try must fail, and its agent that runs the
# task's own solution, whose every try must pass.
NOP_AGENT = "nop"
ORACLE_AGENT = "oracle"
EXPECTED_REWARD = {NOP_AGENT: 0, ORACLE_AGENT: 1}
CHECK_NAMES = {NOP_AGENT: "do-nothing", ORACLE_AGENT: "reference solution"}

# Each check runs at least twice, to show that its verdict is steady.
FEWEST_TRIES = 2


@dataclass(frozen=True)
class DrawnTask:
    """A pool task with its split and the outcome of each check."""

    task: PoolTask
    split: str
    removed_because: str | None
    checks: dict[str, tuple[CheckTry, ...]]


def check_problems(pool: Sequence[PoolTask], tries: Sequence[CheckTry]) -> list[str]:
    """Say why the checks can't be used for this pool, or nothing when they can.

    Every try must be of a pool task, by the nop or oracle agent, of the task's content as it
    is now. Every pool task needs at least two tries of each check.
    """
    digests = {task.name: task.digest for task in pool}
    problems: list[str] = []
    counts: dict[tuple[str, str], int] = defaultdict(int)
    for check in tries:
        if check.agent_name not in EXPECTED_REWARD:
            problems.append(f"{check.trial_name}: agent {check.agent_name} is not a task check")
        elif check.task_name not in digests:
            problems.append(f"{check.trial_name}: task {check.task_name} is not in the pool")
        elif check.task_digest != digests[check.task_name]:
            problems.append(f"{check.trial_name}: ran {check.task_name} with different content")
        else:
            counts[check.task_name, check.agent_name] += 1
    for task in pool:
        for agent in EXPECTED_REWARD:
            if counts[task.name, agent] < FEWEST_TRIES:
                problems.append(
                    f"{task.name}: {counts[task.name, agent]} tries of the {CHECK_NAMES[agent]} "
                    f"check, and it needs {FEWEST_TRIES}"
                )
    return problems


def removal_reason(checks: dict[str, tuple[CheckTry, ...]]) -> str | None:
    """Say why a task's checks remove it from the pool, or None when it passed both."""
    reasons: list[str] = []
    for agent, expected in EXPECTED_REWARD.items():
        for check in checks[agent]:
            if check.error is not None:
                reasons.append(f"the {CHECK_NAMES[agent]} check ended with {check.error}")
            elif check.reward != expected:
                reasons.append(f"the {CHECK_NAMES[agent]} check scored {check.reward:g}")
    # A task fails the same way on every try more often than not, so say each reason once.
    return "; ".join(dict.fromkeys(reasons)) or None


def draw_benchmark(
    pool: Sequence[PoolTask], tries: Sequence[CheckTry], seed: int
) -> list[DrawnTask]:
    """Draw one benchmark's tasks, in the split file's order.

    The projects of the tasks that passed both checks are sorted by name and shuffled with the
    seed. The development split takes whole projects in that order until it holds a third of
    those tasks, and the held-out split takes the rest. The drawn tasks come in that order,
    each project's tasks by name, and the removed tasks follow by name.
    """
    checks = _checks_by_task(tries)
    kept: dict[str, list[PoolTask]] = defaultdict(list)
    removed: list[DrawnTask] = []
    for task in sorted(pool, key=lambda task: task.name):
        reason = removal_reason(checks[task.name])
        if reason is None:
            kept[task.project].append(task)
        else:
            removed.append(DrawnTask(task, "removed", reason, checks[task.name]))

    kept_count = sum(len(tasks) for tasks in kept.values())
    drawn: list[DrawnTask] = []
    dev_count = 0
    for project in shuffled(sorted(kept), random.Random(seed)):
        # A third, counted in whole numbers: the split stops at the first project that
        # brings it to at least a third of the kept tasks.
        split = "dev" if dev_count * 3 < kept_count else "held-out"
        for task in kept[project]:
            drawn.append(DrawnTask(task, split, None, checks[task.name]))
        if split == "dev":
            dev_count += len(kept[project])
    return drawn + removed


def _checks_by_task(tries: Sequence[CheckTry]) -> dict[str, dict[str, tuple[CheckTry, ...]]]:
    """Group the tries by task and then by check, each in the order given.

    A task with no try of a check gets an empty tuple for it, which `check_problems` reports
    before any draw.
    """
    grouped: dict[str, dict[str, list[CheckTry]]] = defaultdict(lambda: defaultdict(list))
    for check in tries:
        grouped[check.task_name][check.agent_name].append(check)
    return defaultdict(
        lambda: {agent: () for agent in EXPECTED_REWARD},
        {
            task: {agent: tuple(by_agent[agent]) for agent in EXPECTED_REWARD}
            for task, by_agent in grouped.items()
        },
    )
