"""Count the caught and missed breaks of a Cosmic Ray session, read from `cosmic-ray dump`.

Usage: cosmic-ray dump SESSION | python scripts/count_python_breaks.py
Prints one line and exits 0 when every break was caught, 2 when one was missed, and 3 when one
could not be tried. A break skipped because it lies outside the changed lines is not counted.
"""

import json
import sys


def main() -> int:
    """Read one work item and its result per line, and print the counts."""
    caught = missed = not_tried = 0
    for line in sys.stdin:
        _item, result = json.loads(line)
        if result is None:
            not_tried += 1
        elif result["worker_outcome"] == "skipped":
            continue
        elif result["worker_outcome"] != "normal":
            # Cosmic Ray failed to write or load the break, so no test judged it.
            not_tried += 1
        elif result["test_outcome"] == "survived":
            missed += 1
        elif result["test_outcome"] == "killed":
            # The tests failed or ran past their time limit, which a module broken so badly
            # it no longer loads also does.
            caught += 1
        else:
            # "incompetent": the test command itself could not be started.
            not_tried += 1
    tried = caught + missed
    counts = f"{tried} tried, {caught} caught, {missed} missed"
    if not_tried:
        counts += f", {not_tried} not tried"
    print(f"Python breaks on changed lines: {counts}")
    if not_tried:
        return 3
    if missed:
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
