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
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

WORK, RELAY, FIRST = Path(sys.argv[1]), sys.argv[2], "--first" in sys.argv
LONG = {"cdb-g02": "desktop-s02", "cdb-g03": "desktop-s03", "cdb-g04": "desktop-s04"}
SMALL = ["mb-09", "mb-10", "mb-11", "ir-01", "ir-02", "ir-03", "ir-04"]
#: How often each tool tries each job, and how it is set up. "old" is how the public results were made.
TOOLS = {"code": (10, {"driver": "code-tool", "tools": "driver"}), "three": (10, {"driver": "cua-three", "tools": "driver"}),
         "old": (5, {})}
AT_ONCE = int(os.environ.get("AT_ONCE", "6"))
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
    folder.mkdir(parents=True, exist_ok=True)
    settings = [f for key, value in TOOLS[tool][1].items() for f in ("--set", f"envs/{env}.{key}={value}")]
    began = time.monotonic()
    with open(folder / "run.log", "w") as log:
        done = subprocess.run(["timeout", "-k", "60", os.environ.get("TRY_SECONDS", "1500"), WORK / "venv/bin/agent-env", "run", WORK / "bundle", "--task", task,
                               "--model", "deepseek-flash", "--no-emulate", *settings], stdout=log, stderr=subprocess.STDOUT, cwd=folder,
                              env={**os.environ, "LITELLM_BASE_URL": f"{RELAY}/{name}", "LITELLM_API_KEY": "made-up"})
    text = (folder / "run.log").read_text(errors="replace")
    found = re.findall(r"instance ([0-9a-zA-Z_-]{8,})", text)
    row = {"tool": tool, "job": job, "turn": turn, "task": task, "exit": done.returncode, "seconds": round(time.monotonic() - began),
           "instance": found[-1] if found else None}
    if found:
        got = subprocess.run([WORK / "venv/bin/agent-env", "task", "get-instance", "--id", found[-1]], capture_output=True, text=True)
        (folder / "instance.json").write_text(got.stdout)
        subprocess.run([WORK / "venv/bin/agent-env", "trajectory", "export", found[-1], "--out", folder / "trajectory"], capture_output=True)
        for picture in folder.glob("trajectory/**/media/*"):  # pictures would make the results too big to carry
            picture.unlink()
    row |= grade(folder, text)
    with LOCK, open(LINES, "a") as out:
        out.write(json.dumps(row) + "\n")
    return row


def grade(folder: Path, text: str) -> dict:
    """What the public test's own graders said, and whether the try counts at all."""
    return {"passed": None}


def finished() -> set[tuple[str, str, int]]:
    if not LINES.exists():
        return set()
    return {(r["tool"], r["job"], r["turn"]) for r in map(json.loads, LINES.read_text().splitlines())}


def main() -> int:
    jobs = [*LONG, *SMALL]
    if FIRST:
        plan = [(tool, job, 0) for job in ("mb-10", "cdb-g02") for tool in TOOLS]
    else:
        plan = [(tool, job, turn) for turn in range(10) for tool, (tries, _) in TOOLS.items() if turn < tries for job in jobs]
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
            late = (time.monotonic() - STARTED) / 3600 > BUDGET_HOURS
            for _ in done:
                step = None if late else next(waiting, None)
                if step:
                    running.add(pool.submit(attempt, *step))
            say(f"{count} of {total} tries done, ${spent():.2f} spent" + (", and no new ones start: time is up" if late else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
