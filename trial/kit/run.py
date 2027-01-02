"""Works through the test's tries and writes one line for each to trials.jsonl. Usage: run.py <work folder> <relay address> [--first]

The ten jobs of the public test, in the condition where the desktop is the agent's alone. A round is every job once with
one tool. The seven small jobs have five versions each, which the rounds take in turn. The rounds of the three tools take
turns too, so a slow hour of the model's host touches all of them alike.

--first runs the one small job and one long job with each tool, and says whether the whole test should go on."""
import concurrent.futures
import itertools
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

WORK, RELAY, FIRST = Path(sys.argv[1]).resolve(), sys.argv[2], "--first" in sys.argv
LONG = {"cdb-g02": "desktop-s02", "cdb-g03": "desktop-s03", "cdb-g04": "desktop-s04"}
SMALL = ["mb-09", "mb-10", "mb-11", "ir-01", "ir-02", "ir-03", "ir-04"]
#: How often each tool tries each job, and how it is set up. "old" is how the public results were made.
TOOLS = {"code": (10, {"driver": "code-tool", "tools": "driver"}), "three": (10, {"driver": "cua-three", "tools": "driver"}),
         "old": (5, {})}
AT_ONCE = int(os.environ.get("AT_ONCE", "8"))
ROUNDS = int(os.environ.get("ROUNDS", "10"))
BUDGET_HOURS = float(os.environ.get("BUDGET_HOURS", "6.5"))
LINES, LOCK, STARTED = WORK / "trials.jsonl", threading.Lock(), time.monotonic()


def say(text: str) -> None:
    for path in ("/root/status.txt",) if os.path.isdir("/root/test") else ():
        Path(path).write_text(text + "\n")
    with open(WORK / "times.txt", "a") as out:
        out.write(f"{time.strftime('%H:%M')} {text}\n")
    print(time.strftime("%H:%M:%S", time.gmtime()), text, flush=True)


def job_name(job: str, turn: int) -> tuple[str, str]:
    return (f"{job}-foreground", LONG[job]) if job in LONG else (f"{job}-r{turn % 5 + 1}-foreground", "desktop-benchlab")


def spent() -> float:
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(RELAY + "/", timeout=10) as answer:
        return json.load(answer)["spent"]


def attempt(tool: str, job: str, turn: int) -> dict:
    """One try, in a process of its own, so one that breaks takes no other with it."""
    task, env = job_name(job, turn)
    name = f"{tool}.{job}.{turn}"
    folder = WORK / "logs" / name
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    settings = [f for key, value in TOOLS[tool][1].items() for f in ("--set", f"envs/{env}.{key}={value}")]
    began = time.monotonic()
    with open(folder / "run.log", "w") as log:
        done = subprocess.run(["timeout", "-k", "60", os.environ.get("TRY_SECONDS", "1500"), WORK / "venv/bin/agent-env", "run", WORK / "bundle", "--task", task,
                               "--model", "deepseek-flash", "--no-emulate", *settings], stdout=log, stderr=subprocess.STDOUT, cwd=folder,
                              env={**os.environ, "LITELLM_BASE_URL": f"{RELAY}/{name}", "LITELLM_API_KEY": "made-up"})
    text = (folder / "run.log").read_text(errors="replace")
    found = re.findall(r"(?m), instance (@\S.*?)\s*$", text)
    row = {"tool": tool, "job": job, "turn": turn, "task": task, "exit": done.returncode, "seconds": round(time.monotonic() - began),
           "instance": found[-1] if found else None}
    if found:
        got = subprocess.run([WORK / "venv/bin/agent-env", "task", "get-instance", "--id", found[-1]], capture_output=True, text=True)
        (folder / "instance.json").write_text(got.stdout)
        subprocess.run([WORK / "venv/bin/agent-env", "trajectory", "export", found[-1], "--out", folder / "trajectory"], capture_output=True)
        for picture in folder.glob("trajectory/**/media/*"):  # pictures would make the results too big to carry
            picture.unlink()
    row |= grade(folder, text)
    asked = requests_of(name)
    row |= {"requests": len(asked), "refused": sum(r["status"] != 200 for r in asked), "dollars": round(sum(r["dollars"] for r in asked), 5)}
    if asked and asked[-1]["status"] != 200:  # cut off by the cap, an empty balance or a failure of the host
        row["passed"] = None
    with LOCK, open(LINES, "a") as out:
        out.write(json.dumps(row) + "\n")
    return row


def grade(folder: Path, text: str) -> dict:
    """What the public test's own graders said. Without a verdict of both, the try doesn't count and is made again."""
    marks = dict(re.findall(r"\b(gui_only|grade): ([01](?:\.0)?)\b", (re.findall(r"graded, no single headline \((.*?)\)", text) or [""])[-1]))
    if len(marks) < 2:
        return {"passed": None, "job_done": None, "by_the_rules": None}
    task, rules = float(marks["grade"]) == 1, float(marks["gui_only"]) == 1
    return {"passed": task and rules, "job_done": task, "by_the_rules": rules}


def requests_of(name: str) -> list[dict]:
    ledger = WORK / "spending.jsonl"
    return [r for r in map(json.loads, ledger.read_text().splitlines()) if r["arm"] == name] if ledger.exists() else []


def out_of_money() -> bool:
    ledger = WORK / "spending.jsonl"
    return ledger.exists() and any(json.loads(line)["status"] in (401, 402, 403) for line in ledger.read_text().splitlines()[-20:])


def finished() -> set[tuple[str, str, int]]:
    if not LINES.exists():
        return set()
    return {(r["tool"], r["job"], r["turn"]) for r in map(json.loads, LINES.read_text().splitlines()) if r["passed"] is not None}


def first_look() -> int:
    """Whether the first try of each tool shows a working setup. A failed job is fine, a job that could not be tried is not."""
    rows = [json.loads(line) for line in LINES.read_text().splitlines()]
    wrong = [f"{r['tool']} on {r['job']}: no verdict, see its run.log" for r in rows if r["passed"] is None]
    wrong += [f"{r['tool']} on {r['job']}: the model was asked {r['requests']} times and refused {r['refused']}" for r in rows
              if r["requests"] < 3 or r["refused"] > 1]
    passed = ", ".join(f"{tool} {sum(bool(r['passed']) for r in rows if r['tool'] == tool)} of 2" for tool in TOOLS)
    say(f"PROBLEM: {'; '.join(wrong)}" if wrong else f"The first tries work ({passed} passed, ${spent():.2f} spent). Going on with the whole test.")
    return 1 if wrong else 0


def everything() -> list[tuple[str, str, int]]:
    return [(tool, job, turn) for turn in range(ROUNDS) for tool, (tries, _) in TOOLS.items() if turn < tries for job in [*LONG, *SMALL]]


def main() -> int:
    if FIRST:
        plan = [(tool, job, 0) for job in ("mb-10", "cdb-g02") for tool in TOOLS]
    else:
        plan = everything()
    plan = [step for step in plan if step not in finished()]
    total, count = len(plan), 0
    say(f"Trying {total} jobs, {AT_ONCE} at a time.")
    with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
        waiting = iter(plan)
        running = {pool.submit(attempt, *step) for step in itertools.islice(waiting, AT_ONCE)}
        while running:
            done, running = concurrent.futures.wait(running, return_when=concurrent.futures.FIRST_COMPLETED)
            for each in done:
                each.result()
                count += 1
            late = (time.monotonic() - STARTED) / 3600 > BUDGET_HOURS or out_of_money()
            for _ in done:
                step = None if late else next(waiting, None)
                if step:
                    running.add(pool.submit(attempt, *step))
            say(f"{count} of {total} tries done, ${spent():.2f} spent" + (", and no new ones start: the time or the money is used up" if late else ""))
    if FIRST:
        return first_look()
    again = [step for step in everything() if step not in finished()]
    if again and len(again) <= 25 and not out_of_money() and not os.environ.get("SECOND"):
        say(f"{len(again)} tries had no verdict. Making them once more.")
        return subprocess.run([sys.executable, *sys.argv], env={**os.environ, "SECOND": "1"}).returncode
    say(f"{len(finished())} of {len(everything())} tries have a verdict, ${spent():.2f} spent.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
