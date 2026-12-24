"""Runs the checks of the prices and prints their report number when all pass."""

import hashlib
import sys
import time

import prices

CHECKS = [
    ("total", ([400, 350],), 750),
    ("total", ([],), 0),
    ("with_discount", (400, 10), 360),
    ("with_discount", (999, 50), 499),
]

passed = []
for name, given, wanted in CHECKS:
    time.sleep(1)
    got = getattr(prices, name)(*given)
    if got != wanted:
        print(f"{name}{given} is {got} and should be {wanted}")
        sys.exit(1)
    passed.append(f"{name} {got}")
print("All checks passed. Report number", hashlib.sha256(", ".join(passed).encode()).hexdigest()[:8])
