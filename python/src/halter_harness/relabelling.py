"""The relabelling check: how often the paired interval keeps a run of one build against itself.

When both arms are the same build, the tries of a task can be dealt into the two arms in any
way. Dealing them at random many times and applying the paired interval to each deal shows how
often the keep rule fires when nothing differs. At a 90% level that should be about 1 deal in 20.
"""

import math
import random
from collections.abc import Sequence

from halter_harness.seeded_random import shuffled
from halter_harness.student_t import t_interval


def relabelled_keeps(
    tasks: Sequence[tuple[Sequence[float], Sequence[float]]],
    deals: int,
    seed: int,
    level_percent: int,
) -> int:
    """Return how many of `deals` random deals the paired t interval keeps.

    Each task is a pair: the baseline's graded rewards and the candidate's. A deal shuffles a
    task's rewards and gives the baseline as many as it had, so each arm keeps its count of tries.
    A deal is kept when the lower edge of the interval on the per-task differences in pass rate,
    candidate minus baseline, is above zero. The same tasks, deals and seed give the same count on
    any Python version. Raises ValueError for fewer than two tasks, a task with no reward in an
    arm, fewer than one deal, or a level outside 1 to 99.
    """
    if deals < 1:
        raise ValueError(f"the check needs at least one deal, not {deals}")
    if any(not baseline or not candidate for baseline, candidate in tasks):
        raise ValueError("every task needs at least one graded reward in each arm")
    generator = random.Random(seed)
    kept = 0
    for _ in range(deals):
        differences = []
        for baseline, candidate in tasks:
            dealt = shuffled([*baseline, *candidate], generator)
            to_baseline = len(baseline)
            differences.append(
                math.fsum(dealt[to_baseline:]) / len(candidate)
                - math.fsum(dealt[:to_baseline]) / to_baseline
            )
        if t_interval(differences, level_percent).low > 0:
            kept += 1
    return kept
