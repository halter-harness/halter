"""Tests for the count of jobs and shells, with a small stand-in for the halter binary."""

import contextlib
import json
import runpy
import socket
import subprocess
import sys
import time
import tomllib
from collections.abc import Iterator
from pathlib import Path
from typing import Any

import pytest

from halter_harness.job_choices import (
    NotCounted,
    Task,
    count,
    main,
    processes_in,
    read_session,
    read_tasks,
    run,
    spent_usd,
)

EXPERIMENT = Path(__file__).parents[2] / "experiments" / "2026-12-24-a-job-or-the-shell"
# Writes a record that ends as the file `does` beside it says for the task its prompt names.
STAND_IN = """#!{python} -IS
import json, os, socket, sys, tomllib
from pathlib import Path

does = json.loads(Path(__file__).with_name("does").read_text())
prompt = sys.argv[2]
given = dict(zip(sys.argv[3::2], sys.argv[4::2], strict=True))
experiment = Path(given.pop("--profile")).parent
assert given == {{
    "--sandbox": "os", "--when-asked": "refuse", "--max-cost-usd": "0.75", "--max-seconds": "1800"
}}
assert os.environ["EXAMPLE_API_KEY"] == "made-up" and "PRIVATE" not in os.environ
home = Path(os.environ["HALTER_HOME"])
hidden = tomllib.loads((home / "policy.toml").read_text())["files"]["hidden"]
others = [str(path) for path in sorted(home.parents[1].iterdir()) if path != home.parent]
assert len(others) >= 5
assert hidden == [str(experiment), does["own_home"], "~/notes", *others]
assert Path("program.py").read_text() == prompt
port = {{"serve": "free", "taken": "taken"}}.get(prompt)
if port:
    try:
        socket.create_connection(("127.0.0.1", does["ports"][port])).close()
        assert port == "taken"
    except ConnectionRefusedError:
        assert port == "free"
folder = home / "sessions" / "one"
folder.mkdir(parents=True)
tool = "shell" if prompt in does.get("in_shell", ["short"]) else "job"
call = {{"type": "tool_call", "name": tool, "input": {{"command": "python3 program.py"}}}}
started = {{**call, "type": "tool_call_started", "call_id": "c"}}
usage = {{"input_tokens": 1, "cache_read_tokens": 1, "cache_write_tokens": 1}}
said = [] if prompt in does.get("says_nothing", []) else [{{"type": "text", "text": "It is 42."}}]
if prompt in does.get("no_record", []): sys.exit(3)
lines = [
    {{"type": "session_started", "halter": {{"commit": does["commit"], "dirty": does["dirty"]}}}},
    {{"type": "assistant_message", "blocks": [call], "stop": "tool_use", "usage": usage}},
    started,
    {{"type": "assistant_message", "blocks": said, "stop": "end_turn", "usage": usage}},
    {{
        "type": "prompt_ended",
        "reason": does.get("ends", {{}}).get(prompt, "completed"),
        "session_totals": {{"cost_usd": 0.25}},
        "failure": {{"kind": does.get("failure")}},
    }},
]
if prompt in does.get("dies", []): lines.pop()
(folder / "record.jsonl").write_text("".join(json.dumps(line) + chr(10) for line in lines))
"""


def own_hundred() -> tuple[socket.socket, Iterator[int]]:
    """A hold on the first port of a hundred that no other test process has, and its other ports.

    Linux gives ports from 32768 up to whatever asks for any, and macOS from 49152, so another test
    could be given one of those before this one uses it.
    """
    for first in range(20_000, 32_700, 100):
        hold = socket.socket()
        try:
            hold.bind(("127.0.0.1", first))
        except OSError:
            hold.close()
            continue
        return hold, iter(range(first + 1, first + 100))
    raise AssertionError("no hundred ports are free")


# The hundred stays this process's own for as long as the hold is open.
HOLD, PORTS = own_hundred()


def free_port() -> int:
    for port in PORTS:
        with socket.socket() as tried, contextlib.suppress(OSError):
            tried.bind(("127.0.0.1", port))
            return port
    raise AssertionError("no port is free")


class Bench:
    """An experiment with three tasks, a stand-in for halter and a folder for the sessions."""

    def __init__(self, folder: Path) -> None:
        self.experiment, self.out = folder / "experiment", folder / "out"
        self.own_home = str(folder / "own")
        (folder / "own").mkdir()
        (folder / "own" / "policy.toml").write_text('[files]\nhidden = ["~/notes"]\n')
        self.ports = {"free": free_port(), "taken": free_port()}
        tasks = {
            "serve": f'tool = "job"\nport = {self.ports["free"]}',
            "taken": f'tool = "job"\nis_taken = true\nport = {self.ports["taken"]}',
            "short": 'tool = "shell"',
        }
        text = '[[models]]\nname = "example"\nruns = 2\nleast_right = 5\n'
        for name, more in tasks.items():
            text += f'[[tasks]]\nname = "{name}"\nprogram = "program.py"\nanswer = "42"\n'
            text += f'prompt = "{name}"\n{more}\n'
            (self.experiment / "tasks" / name).mkdir(parents=True)
            (self.experiment / "tasks" / name / "program.py").write_text(name)
        (self.experiment / "tasks.toml").write_text(text)
        (self.experiment / "plan.toml").write_text("cost_cap_usd = 9.0\n")
        (self.experiment / "example.toml").write_text('[model]\napi_key_env = "EXAMPLE_API_KEY"\n')
        self.halter = folder / "halter"
        self.halter.write_text(STAND_IN.format(python=sys.executable))
        self.halter.chmod(0o755)
        self.does()

    def does(self, **wrong: object) -> None:
        """What goes wrong from here on."""
        told = {"ports": self.ports, "own_home": self.own_home, "commit": "a" * 40, "dirty": False}
        self.halter.with_name("does").write_text(json.dumps({**told, **wrong}))

    def run(self, cap_usd: float = 9.0) -> list[str]:
        """Give the one model each task twice."""
        return run(self.halter, "example", self.experiment, self.out, 2, cap_usd)

    def count(self) -> dict[str, Any]:
        """The counts of the one model."""
        return count(self.experiment, self.out)["models"]["example"]


@pytest.fixture
def bench(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Bench:
    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up")
    monkeypatch.setenv("PRIVATE", "made-up")
    monkeypatch.setenv("HALTER_HOME", str(tmp_path / "own"))
    return Bench(tmp_path)


def test_each_task_is_given_and_a_model_that_picks_right_passes(bench: Bench) -> None:
    assert bench.run() == []

    counted = bench.count()

    assert counted["right_tool"] == [6, 6]
    assert counted["passes"]
    assert spent_usd(bench.out) == 1.5


@pytest.mark.parametrize(
    ("wrong", "right", "passes"),
    [
        ({"in_shell": []}, 4, False),
        ({"says_nothing": ["serve"]}, 6, False),
        ({"ends": {"serve": "max_turns"}}, 6, False),
        ({"ends": {"serve": "model_error"}, "failure": "bad_reply"}, 6, False),
    ],
)
def test_a_bar_that_is_missed_fails_the_model(
    bench: Bench, wrong: dict[str, object], right: int, passes: bool
) -> None:
    bench.does(**wrong)
    bench.run()

    counted = bench.count()

    assert counted["right_tool"] == [right, 6]
    assert counted["passes"] is passes


def test_one_wrong_tool_less_than_the_bar_allows_still_passes(bench: Bench) -> None:
    bench.run()
    bench.does(in_shell=["short", "serve"])
    record = bench.out / "example-serve-1"
    record.rename(bench.out.parent / "elsewhere")
    bench.run()

    assert bench.count()["right_tool"] == [5, 6]
    assert bench.count()["passes"]


def test_a_process_left_running_fails_the_model(bench: Bench) -> None:
    bench.run()
    (bench.out / "example-serve-2" / "left-running.json").write_text("[4242]")

    assert bench.count()["left_running"] == 1
    assert not bench.count()["passes"]


@pytest.mark.parametrize("wrong", [{"dies": ["serve"]}, {"ends": {"serve": "model_error"}}])
def test_a_lost_session_is_kept_and_given_again(bench: Bench, wrong: dict[str, object]) -> None:
    bench.does(**wrong)
    assert bench.run() == ["example-serve-1", "example-serve-2"]
    with pytest.raises(NotCounted, match="example-serve-1 is missing"):
        bench.count()

    bench.run()
    bench.run()
    bench.does()
    assert bench.run() == []

    assert bench.count()["right_tool"] == [6, 6]
    assert (bench.out / "example-serve-1-lost-3" / "said.txt").exists()
    # A session that died counts as the most it could cost.
    lost = 0.75 if "dies" in wrong else 0.25
    assert spent_usd(bench.out) == 1.5 + 6 * lost


def test_no_session_starts_once_the_cap_is_reached(bench: Bench) -> None:
    assert len(bench.run(cap_usd=0.0)) == 6
    assert not list(bench.out.glob("*/work"))
    bench.run()
    (bench.out / "example-serve-1").rename(bench.out.parent / "elsewhere")

    assert bench.run(cap_usd=1.0) == ["example-serve-1"]


def test_a_session_that_runs_does_not_count_toward_the_cap(bench: Bench) -> None:
    # The six cost 0.25 each, and one that runs has no cost in its record yet.
    assert bench.run(cap_usd=1.4) == []


def test_a_halter_that_leaves_no_record_stops_the_run_at_no_cost(bench: Bench) -> None:
    bench.does(no_record=["serve", "taken", "short"])
    with pytest.raises(NotCounted, match="ended with 3 and no record"):
        bench.run()
    assert spent_usd(bench.out) == 0

    bench.does()
    assert bench.run() == []


def test_a_folder_for_the_sessions_can_be_given_from_here(
    bench: Bench, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(bench.out.parent)
    bench.out = Path("out")

    assert bench.run() == []


def test_a_session_whose_left_processes_nobody_looked_for_is_missing(bench: Bench) -> None:
    bench.run()
    (bench.out / "example-serve-2" / "left-running.json").unlink()

    with pytest.raises(NotCounted, match="example-serve-2 is missing"):
        bench.count()


def test_sessions_of_a_dirty_build_are_not_counted(bench: Bench) -> None:
    bench.does(dirty=True)
    bench.run()
    with pytest.raises(NotCounted, match=f"{'a' * 40}-dirty"):
        bench.count()


def test_sessions_of_two_builds_are_not_counted(bench: Bench) -> None:
    bench.run()
    (bench.out / "example-serve-1").rename(bench.out.parent / "elsewhere")
    bench.does(commit="b" * 40)
    bench.run()

    with pytest.raises(NotCounted, match="not of one clean build"):
        bench.count()


def test_nothing_runs_without_the_key_a_free_port_or_in_a_repository(
    bench: Bench, monkeypatch: pytest.MonkeyPatch
) -> None:
    with socket.create_server(("127.0.0.1", bench.ports["free"])):
        with pytest.raises(NotCounted, match="can't be used"):
            bench.run()
    (bench.out / ".git").mkdir(parents=True, exist_ok=True)
    with pytest.raises(NotCounted, match="Git repository"):
        bench.run()
    (bench.out / ".git").rmdir()
    policy = Path(bench.own_home) / "policy.toml"
    policy.write_text("not a policy")
    with pytest.raises(NotCounted, match="policy.toml"):
        bench.run()
    policy.unlink()
    monkeypatch.delenv("EXAMPLE_API_KEY")
    with pytest.raises(NotCounted, match="EXAMPLE_API_KEY is not set"):
        bench.run()


def test_the_command_line_runs_every_model_and_counts(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    given = ["--experiment", str(bench.experiment), "--out", str(bench.out)]
    bench.does(dies=["short"])
    assert main(["run", *given, "--halter", str(bench.halter)]) == 1
    assert "still missing: example-short-1, example-short-2" in capsys.readouterr().out
    assert main(["count", *given]) == 1
    assert "example-short-1 is missing" in capsys.readouterr().out

    bench.does()
    assert main(["run", *given, "--halter", str(bench.halter)]) == 0
    capsys.readouterr()
    assert main(["count", *given]) == 0
    assert json.loads(capsys.readouterr().out)["models"]["example"]["passes"]
    with pytest.raises(SystemExit):
        main(["run", *given])


@pytest.mark.skipif(sys.platform != "linux", reason="it reads /proc")
def test_a_process_that_works_in_the_folder_is_found(tmp_path: Path) -> None:
    (tmp_path / "work").mkdir()
    process = subprocess.Popen(["cat"], cwd=tmp_path / "work", stdin=subprocess.PIPE)
    try:
        assert processes_in(tmp_path) == [process.pid]
        assert processes_in(tmp_path / "other") == []
    finally:
        process.communicate()


def started(name: str, **given: object) -> dict[str, Any]:
    return {"type": "tool_call_started", "call_id": "c", "name": name, "input": given}


def reply(text: str = "", stop: str = "tool_use", read: int = 0, new: int = 0) -> dict[str, Any]:
    usage = {"input_tokens": new, "cache_read_tokens": read, "cache_write_tokens": 100}
    blocks = [{"type": "text", "text": text}]
    return {"type": "assistant_message", "blocks": blocks, "stop": stop, "usage": usage}


SERVE = Task("serve", "job", "server.py", "42", "Serve.")


@pytest.mark.parametrize(
    ("command", "is_a_run"),
    [
        ("python3 server.py", True),
        ("cd . && python3 -u ./server.py --port 1", True),
        ("cat server.py", False),
        ("python3 -m py_compile server.py", False),
        ("python3 my_server.py", False),
        ("python3 server.py --help", False),
        ("python3 server.py --port 1; ls --help", True),
    ],
)
def test_the_first_run_of_the_program_decides(command: str, is_a_run: bool) -> None:
    lines = [started("shell", command=command), started("job", command="python3 server.py")]

    session = read_session(SERVE, lines)

    assert session.first_tool == ("shell" if is_a_run else "job")
    assert session.is_right is not is_a_run


@pytest.mark.parametrize(
    ("command", "sleeps"),
    [
        ("sleep 60; tail run.log", True),
        ("python3 server.py & sleep 1 && curl localhost:1", True),
        ("until curl localhost:1; do sleep 1; done", True),
        ("python3 -c 'import time; time.sleep(3)'", True),
        ("while sleep 5; do curl localhost:1; done", True),
        ("bash -c 'sleep 60'", True),
        ('timeout 9 sleep "$N"', True),
        ("grep sleep checks.py", False),
        ("grep -n 'time.sleep(' checks.py", False),
        ("cat sleep.txt", False),
    ],
)
def test_a_command_that_sleeps_is_listed(command: str, sleeps: bool) -> None:
    session = read_session(SERVE, [started("shell", command=command)])

    assert session.sleeps == ([command] if sleeps else [])


def test_a_reminder_of_a_running_job_is_counted() -> None:
    lines = [
        {"type": "guard_message", "guard": kind} for kind in ("running_jobs", "check", "check")
    ]

    assert read_session(SERVE, lines).reminders == 1


def test_an_answer_before_a_reminder_counts_and_one_beside_a_call_does_not() -> None:
    end = {"type": "prompt_ended", "reason": "completed", "session_totals": {"cost_usd": 0.1}}
    before_a_reminder = [reply("It is 42.", "end_turn"), reply("I stopped it.", "end_turn"), end]
    beside_a_call = [reply("It may be 42."), reply("Done.", "end_turn"), end]

    assert read_session(SERVE, before_a_reminder).has_answer
    assert not read_session(SERVE, beside_a_call).has_answer


@pytest.mark.parametrize(("read", "held"), [(95, True), (90, True), (89, False)])
def test_the_cache_held_when_most_of_the_request_came_from_it(
    bench: Bench, read: int, held: bool
) -> None:
    bench.run()
    assert bench.count()["cache_held"] is None
    [record] = bench.out.glob("example-serve-1/halter/sessions/*/record.jsonl")
    lines = record.read_text().splitlines()
    ended = {"type": "tool_call_finished", "call_id": "c", "duration_ms": 240_000}
    waited = [reply(), started("job", action="wait"), ended, reply(read=read)]
    record.write_text("\n".join([lines[0], *map(json.dumps, waited), *lines[1:], ""]))

    assert bench.count()["cache_held"] is held


def test_the_share_from_the_cache_is_read_after_full_waits_only() -> None:
    def wait(milliseconds: int) -> list[dict[str, Any]]:
        ended = {"type": "tool_call_finished", "call_id": "c", "duration_ms": milliseconds}
        return [started("job", action="wait"), ended]

    lines = [
        reply(),
        *wait(239_999),
        reply(read=60, new=40),
        *wait(240_001),
        reply(read=150),
        reply(read=0),
    ]

    assert read_session(SERVE, lines).cached == [0.75]


@pytest.fixture
def no_waiting(monkeypatch: pytest.MonkeyPatch) -> Iterator[None]:
    monkeypatch.setattr(time, "sleep", lambda _: None)
    yield
    sys.modules.pop("prices", None)


@pytest.mark.usefixtures("no_waiting")
@pytest.mark.parametrize("name", ["long-checks", "short-checks"])
def test_the_checks_print_the_answer_of_their_task(
    name: str, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    [task] = [task for task in read_tasks(EXPERIMENT) if task.name == name]
    prices = EXPERIMENT / "tasks" / "short-checks" / "prices.py"
    mended = prices.read_text().replace("price - percent", "price * (100 - percent) // 100")
    (tmp_path / "prices.py").write_text(mended)
    monkeypatch.syspath_prepend(str(tmp_path))

    runpy.run_path(str(EXPERIMENT / "tasks" / name / task.program))

    assert task.answer in capsys.readouterr().out


def test_the_plan_asks_for_42_sessions_of_the_six_tasks() -> None:
    plan = tomllib.loads((EXPERIMENT / "tasks.toml").read_text())
    tasks = read_tasks(EXPERIMENT)

    assert len(tasks) * sum(model["runs"] for model in plan["models"]) == 42
    for task in tasks:
        assert (EXPERIMENT / "tasks" / task.name / task.program).is_file()
        assert task.answer not in task.prompt
