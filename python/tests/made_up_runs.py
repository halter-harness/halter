"""Made-up runs of one build against itself, for the tests of the gate's statistics."""

import math
import random


def same_build_run(
    generator: random.Random, tasks: int, tries: int
) -> list[tuple[list[float], list[float]]]:
    """Return each task's rewards in two arms that share one true pass rate per task.

    Task difficulty is spread widely: a pass rate is the logistic of a normal draw with a spread
    of 2 on the log-odds scale, so many tasks are nearly always or nearly never solved.
    """
    run = []
    for _ in range(tasks):
        pass_rate = 1.0 / (1.0 + math.exp(-2.0 * generator.gauss()))
        arms = [
            [1.0 if generator.random() < pass_rate else 0.0 for _ in range(tries)] for _ in range(2)
        ]
        run.append((arms[0], arms[1]))
    return run


def pass_rate_differences(run: list[tuple[list[float], list[float]]]) -> list[float]:
    """Return each task's candidate pass rate minus its baseline pass rate."""
    return [
        sum(candidate) / len(candidate) - sum(baseline) / len(baseline)
        for baseline, candidate in run
    ]
