"""Counts the test's tries. Usage: count.py <folder with trials.jsonl and spending.jsonl>"""
import json
import math
import sys
from collections import defaultdict
from pathlib import Path

folder = Path(sys.argv[1])
latest = {}
for line in (folder / "trials.jsonl").read_text().splitlines():
    row = json.loads(line)
    key = (row["tool"], row["job"], row["turn"])
    if row["passed"] is not None or key not in latest:
        latest[key] = row
rows = [r for r in latest.values() if r["passed"] is not None]
spending = [json.loads(line) for line in (folder / "spending.jsonl").read_text().splitlines()] if (folder / "spending.jsonl").exists() else []


def score(tool, turns=range(10)):
    some = [r for r in rows if r["tool"] == tool and r["turn"] in turns]
    return sum(r["passed"] for r in some), len(some)


def chance(a, n, b, m):
    """Fisher's exact test, both sides: how often a gap at least this unlikely comes up with equal tools."""
    def p(k): return math.comb(n, k) * math.comb(m, a + b - k) / math.comb(n + m, a + b)
    return sum(p(k) for k in range(max(0, a + b - m), min(n, a + b) + 1) if p(k) <= p(a) * (1 + 1e-9))


print(f"{len(latest)} tries, {len(latest) - len(rows)} without a verdict")
print(f"{'tool':8}{'passed':>12}{'job done':>10}{'rules':>8}{'requests':>10}{'minutes':>9}{'$ a try':>9}{'cached':>8}")
for tool in ("code", "three", "old"):
    some = [r for r in rows if r["tool"] == tool]
    if not some:
        continue
    used = [s for s in spending if s["arm"].startswith(tool + ".")]
    fresh, cached = sum(s["new"] for s in used), sum(s["cached"] for s in used)
    print(f"{tool:8}{'%d of %d' % score(tool):>12}{sum(r['job_done'] for r in some):>10}{sum(r['by_the_rules'] for r in some):>8}"
          f"{sum(r['requests'] for r in some) / len(some):>10.1f}{sum(r['seconds'] for r in some) / len(some) / 60:>9.1f}"
          f"{sum(r['dollars'] for r in some) / len(some):>9.4f}{cached / max(1, fresh + cached):>8.0%}")
print("\nby job, passed of tries")
jobs = defaultdict(dict)
for r in rows:
    jobs[r["job"]].setdefault(r["tool"], []).append(r["passed"])
for job, by in sorted(jobs.items()):
    print(f"{job:10}" + "".join(f"{tool} {sum(by.get(tool, []))}/{len(by.get(tool, []))}   " for tool in ("code", "three", "old")))
(a, n), (b, m) = score("code"), score("three")
if n and m:
    gap = 100 * (a / n - b / m)
    print(f"\ncode minus three: {gap:+.1f} points, chance of such a gap between equal tools {chance(a, n, b, m):.3f}")
    print("PASSED the mark of 15 points" if gap >= 15 else "did NOT pass the mark of 15 points")
(a, n), (b, m) = score("old"), score("three", range(5))
if n and m:
    print(f"old against the first five rounds of three: {a} of {n} and {b} of {m}")
