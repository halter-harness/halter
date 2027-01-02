"""Runs the two tests of this folder, and says what they show.

    uv run --project python python \\
        experiments/2027-01-02-workers-and-an-explorer/measure.py first RESULTS HALTER

`first` gives one try of everything, which counts as the first of the whole run. It says whether
the rest can start and what that will cost. `full` does the rest. Both go on where they stopped
when they are started again with the same RESULTS, and both write RESULTS/results.json. `full` packs
it with the records into RESULTS/results-workers-and-explorer.tar.gz.

HALTER is the installed program, and RESULTS a folder in no Git repository. DEEPSEEK_API_KEY,
DEEPINFRA_API_KEY and ANTHROPIC_API_KEY have to be in the environment. Everything stops at the cost
cap, and nothing new starts in DeepSeek's peak hours.
"""

import argparse
import fcntl
import json
import os
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import tomllib
from collections.abc import Callable, Sequence
from concurrent.futures import ThreadPoolExecutor
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any, TextIO

import port_tries
import question_sessions
from halter_harness.file_questions import NotAsked
from kept_tries import HERE, Bench, Try, attempts, builds, give, outcome, records, spent_usd
from pass_marks import FEWEST_COMPACTIONS, judge_ports, judge_questions

CAP_USD: float = tomllib.loads((HERE / "plan.toml").read_text())["cost_cap_usd"]
# Every session ends here, since the calls that are open then still cost something.
MOST_BEFORE_THE_END_USD = CAP_USD - 1.0
# How many tries each model gets each way, by test.
PORT_TRIES = {"deepseek-flash": 5, "qwen4-35b-a3b": 3, "claude-haiku-5-5": 3}
SESSIONS = {"deepseek-flash": 6, "qwen4-35b-a3b": 6}
# Nothing starts that would likely run into DeepSeek's peak hours.
BEFORE_THE_PEAK = timedelta(minutes=45)
_SECONDS_BETWEEN_LOOKS = 10
_PLAYS: dict[str, Callable[[Bench, Try, Path], dict[str, Any]]] = {
    port_tries.TEST: port_tries.play,
    question_sessions.TEST: question_sessions.play,
}


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


def planned() -> list[Try]:
    """Every try of the whole run. The letter in a name stands for a test, a model and a way."""
    tries = []
    letters = iter("abcdefghijklmnopqrstuvwxyz")
    for test, ways, by_model in (
        (port_tries.TEST, port_tries.WAYS, PORT_TRIES),
        (question_sessions.TEST, question_sessions.WAYS, SESSIONS),
    ):
        for model, most in by_model.items():
            for way, letter in zip(ways, letters, strict=False):
                tries += [
                    Try(test, model, way, number, f"{letter}{number}")
                    for number in range(1, most + 1)
                ]
    return tries


def run(bench: Bench, tries: Sequence[Try], every: Sequence[Try]) -> str | None:
    """Gives `tries`, and returns why it stopped before the end, if it did.

    Each test of each model goes by itself, beside the others. In it, the ways of one number run at
    the same time, so that a slow hour of the host slows all of them.
    """
    stopped: list[str] = []
    over = threading.Event()

    def is_spent() -> bool:
        if spent_usd(bench.out, every) < MOST_BEFORE_THE_END_USD:
            return False
        stopped.append("the cost cap is reached")
        bench.stop_all()
        return True

    def look_at_the_cost() -> None:
        while not over.wait(_SECONDS_BETWEEN_LOOKS) and not is_spent():
            pass

    def may_start(model: str) -> bool:
        now = datetime.now(UTC)
        if model != "deepseek-flash" or not (is_peak(now) or is_peak(now + BEFORE_THE_PEAK)):
            return True
        stopped.append("DeepSeek's peak hours are near")
        return False

    def give_one(one: Try) -> None:
        try:
            give(bench, one, _PLAYS[one.test], lambda: may_start(one.model))
        except BaseException:
            # A fault of this program ends every session, so none goes on with no one to count it.
            bench.stop_all()
            raise

    def lane(test: str, model: str) -> None:
        mine = [one for one in tries if (one.test, one.model) == (test, model)]
        for number in sorted({one.number for one in mine}):
            left = [one for one in mine if one.number == number and not outcome(bench.out, one)]
            if not left:
                continue
            if bench.stop.is_set() or is_spent() or not may_start(model):
                return
            with ThreadPoolExecutor(len(left)) as pool:
                list(pool.map(give_one, left))

    lanes = dict.fromkeys((one.test, one.model) for one in tries)
    watching = threading.Thread(target=look_at_the_cost)
    watching.start()
    try:
        with ThreadPoolExecutor(len(lanes)) as pool:
            running = [pool.submit(lane, *which) for which in lanes]
            try:
                for one in running:
                    one.result()
            except BaseException:
                # Ctrl-C ends every session too.
                bench.stop_all()
                raise
    finally:
        over.set()
        watching.join()
    return stopped[0] if stopped else None


def read_first(out: Path, every: Sequence[Try]) -> dict[str, Any]:
    """What the first tries show: what they cost, what the whole run will, and what stands against
    it. A model of which no port passed is left out of the other tries of the ports."""
    found = {one: outcome(out, one) for one in every if one.number == 1}
    missing = [one.name for one, done in found.items() if done is None]
    against = [f"these first tries are missing: {', '.join(missing)}"] if missing else []
    left_out = [
        model
        for model in PORT_TRIES
        if not missing
        and not any(
            done["passed"]
            for one, done in found.items()
            if done and (one.test, one.model) == (port_tries.TEST, model)
        )
    ]
    for one, done in found.items():
        if done and one.way == question_sessions.ALONE and done["compactions"] < FEWEST_COMPACTIONS:
            against.append(
                f"the session {one.name} was too short: {done['compactions']} compactions"
            )
    rest = sum(
        done["cost_usd"] * sum(_is_alike(one, other) and other.number > 1 for other in every)
        for one, done in found.items()
        if done and not (one.test == port_tries.TEST and one.model in left_out)
    )
    spent = spent_usd(out, list(found))
    if spent + rest > MOST_BEFORE_THE_END_USD:
        against.append(f"the whole run would cost ${spent + rest:.2f}, too close to the cap")
    return {
        "can_start": not against,
        "against_it": against,
        "left_out_of_the_ports": left_out,
        "spent_usd": spent,
        "expected_rest_usd": rest,
    }


def _is_alike(one: Try, other: Try) -> bool:
    return (one.test, one.model, one.way) == (other.test, other.model, other.way)


def results(out: Path, every: Sequence[Try]) -> dict[str, Any]:
    """What the tries so far show, with the outcome of each."""
    done = {one: outcome(out, one) for one in every}
    first = read_first(out, every)
    found: dict[str, Any] = {port_tries.TEST: {}, question_sessions.TEST: {}}
    for test, models, ways, judge in (
        (port_tries.TEST, PORT_TRIES, port_tries.WAYS, judge_ports),
        (question_sessions.TEST, SESSIONS, question_sessions.WAYS, judge_questions),
    ):
        for model in models:
            kept = {
                way: [
                    what
                    for one, what in done.items()
                    if what and (one.test, one.model, one.way) == (test, model, way)
                ]
                for way in ways
            }
            found[test][model] = judge(kept)
    for model in first["left_out_of_the_ports"]:
        found[port_tries.TEST][model]["why"] = ["none of its first three ports passed"]
    lost = {
        one.name: len(attempts(out, one)) - (done[one] is not None)
        for one in every
        if len(attempts(out, one)) > (done[one] is not None)
    }
    return {
        **found,
        "first": first,
        "cost_usd": spent_usd(out, every),
        "lost_attempts": lost,
        "missing": [one.name for one in every if done[one] is None],
        "halter": sorted({f"{commit}{'-dirty' * dirty}" for commit, dirty in builds(out, every)}),
        "tries": [{**vars(one), "outcome": what} for one, what in done.items()],
    }


def pack(out: Path) -> Path:
    """Puts the results, the records and the ports into one file. Raises NotAsked when a key is in
    one of them."""
    packed = out / "results-workers-and-explorer.tar.gz"
    wanted = [out / "results.json"]
    for attempt in (path for one in planned() for path in attempts(out, one)):
        wanted += [attempt / "done.json", *records(attempt), *attempt.glob("check-of-*.txt")]
        wanted += (attempt / "ports").glob("**/*.rs")
    keys = [os.environ[name].encode() for name in _key_names(HERE / "profiles")]
    # A file that is reached through a link lies somewhere else, and may be anything.
    wanted = [path for path in wanted if path.is_file() and path.resolve() == path]
    for path in wanted:
        if any(key in path.read_bytes() for key in keys):
            raise NotAsked(f"{path} holds a key, so nothing was packed")
    with tarfile.open(packed, "w:gz") as archive:
        for path in sorted(set(wanted)):
            archive.add(path, path.relative_to(out))
    return packed


def _key_names(profiles: Path) -> list[str]:
    read = [tomllib.loads(path.read_text()) for path in sorted(profiles.glob("*.toml"))]
    return sorted({one["model"]["api_key_env"] for one in read})


def prepare(halter: str, out: Path, profiles: Path, every: Sequence[Try]) -> Bench:
    """Checks the machine and puts the projects in place. Raises NotAsked when something is not as
    the tests need it."""
    found = shutil.which(halter)
    if found is None:
        raise NotAsked(f"there is no program {halter}")
    for name in _key_names(profiles):
        if not os.environ.get(name):
            raise NotAsked(f"{name} is not set")
    if any((above / ".git").exists() for above in (out, *out.parents)):
        raise NotAsked(f"{out} is in a Git repository. Give a folder outside of any.")
    for folder in {tempfile.gettempdir(), "/tmp"}:
        if out.is_relative_to(Path(folder).resolve()):
            raise NotAsked(f"{out} is in a temporary folder, which Halter hides from commands")
    needs = "import sys; sys.exit(sys.version_info < (3, 10))"
    if shutil.which("cargo") is None or subprocess.run(["python3", "-c", needs]).returncode:
        raise NotAsked("the ports need cargo and a python3 from 3.10 on")
    for one in every:
        (out / "tries" / one.name).mkdir(parents=True, exist_ok=True)
    port_tries.prepare(out)
    question_sessions.prepare(out)
    bench = Bench(Path(os.path.abspath(found)), out, profiles, [one.name for one in every])
    port_tries.try_the_check(bench)
    return bench


def hold(out: Path) -> TextIO:
    """Keeps any other run away from `out` until the file is closed or this program ends. Raises
    NotAsked when one is there already, since both would pay for the same tries."""
    lock = (out / "in-use").open("w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        lock.close()
        raise NotAsked(f"another run is using {out}") from None
    return lock


def main(argv: Sequence[str] | None = None) -> int:
    """Runs a step. Returns 1 when something is missing or stands against the whole run."""
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("step", choices=("first", "full"))
    parser.add_argument("results", type=Path)
    parser.add_argument("halter")
    parser.add_argument("--profiles", type=Path, default=HERE / "profiles", help="for a stand-in")
    given = parser.parse_args(argv)
    out, every = given.results.resolve(), planned()
    # A terminal that closes ends the sessions too. Ctrl-C is set as well, since a program that was
    # started in the background would ignore it.
    for number in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, signal.default_int_handler)
    try:
        if is_peak(datetime.now(UTC)):
            raise NotAsked("DeepSeek charges its peak prices now, until 04:00 or 10:00 UTC")
        bench = prepare(given.halter, out, given.profiles.resolve(), every)
        held = hold(out)
        tries = [one for one in every if one.number == 1]
        if given.step == "full":
            first = read_first(out, every)
            if not first["can_start"]:
                raise NotAsked(f"the whole run can't start: {'; '.join(first['against_it'])}")
            left_out = first["left_out_of_the_ports"]
            tries = [
                one for one in every if not (one.test == port_tries.TEST and one.model in left_out)
            ]
        stopped = run(bench, tries, every)
    except (NotAsked, OSError) as error:
        print(f"measure: {error}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("\nStopped. The same command goes on from here.", file=sys.stderr)
        return 130
    held.close()
    found = results(out, every)
    (out / "results.json").write_text(json.dumps(found, indent=1) + "\n")
    if stopped:
        print(f"Stopped: {stopped}.")
    print(f"${found['cost_usd']:.2f} so far, at the prices of the profiles.")
    if given.step == "first":
        first = found["first"]
        print(f"The rest should cost about ${first['expected_rest_usd']:.2f}.")
        print("The whole run can start." if first["can_start"] else "The whole run can't start:")
        print("\n".join([*first["against_it"], *_left_out(first)]))
        return 0 if first["can_start"] else 1
    for test in (port_tries.TEST, question_sessions.TEST):
        for model, judged in found[test].items():
            verdict = {True: "passes", False: "does not pass", None: "is not decided"}
            why = f": {'; '.join(judged['why'])}" if judged["why"] else ""
            print(f"{test}, {model}: {verdict[judged['passes']]}{why}")
    missing = [one.name for one in tries if one.name in found["missing"]]
    if missing:
        print(f"These tries are missing: {', '.join(missing)}. The same command gives them again.")
    print(f"Packed in {pack(out)}")
    return 1 if missing else 0


def _left_out(first: dict[str, Any]) -> list[str]:
    return [f"{model} is left out of the ports" for model in first["left_out_of_the_ports"]]


if __name__ == "__main__":
    sys.exit(main())
