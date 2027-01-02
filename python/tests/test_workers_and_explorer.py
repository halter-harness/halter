"""Tests of how the measurement of workers and of an explorer counts, stops and hides."""

import json
import os
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
from collections.abc import Iterator
from datetime import UTC, datetime
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from typing import Any, TextIO

import pytest

from halter_harness.file_questions import NotAsked

HERE = Path(__file__).resolve().parents[2] / "experiments" / "2027-01-02-workers-and-an-explorer"
sys.path.insert(0, str(HERE))

import kept_tries  # noqa: E402 - the folder of an experiment is no package.
import make_inputs  # noqa: E402
import pass_marks  # noqa: E402
import port_tries  # noqa: E402
import question_sessions  # noqa: E402
from kept_tries import Bench, Try, TryLost  # noqa: E402
from port_tries import BETTER, ONE, WORKERS  # noqa: E402
from question_sessions import ALONE, EXPLORER  # noqa: E402

# Another experiment has a program of this name too, and only one of them can be imported by it.
_FOUND = spec_from_file_location("measure_workers_and_explorer", HERE / "measure.py")
assert _FOUND is not None and _FOUND.loader is not None
measure = module_from_spec(_FOUND)
_FOUND.loader.exec_module(measure)

AT = "2027-01-02T10:00:{:02}.000Z"


@pytest.fixture(autouse=True)
def no_home_of_a_person(
    tmp_path_factory: pytest.TempPathFactory, monkeypatch: pytest.MonkeyPatch
) -> None:
    home = tmp_path_factory.mktemp("home")
    monkeypatch.setenv("HOME", str(home))
    monkeypatch.setenv("HALTER_HOME", str(home / ".halter"))


def ported(*minutes: float, passed: int | None = None, cost: float = 1.0) -> list[dict[str, Any]]:
    """Tries of the ports with these times, of which the first `passed` passed."""
    passed = len(minutes) if passed is None else passed
    return [
        {"seconds": 60 * long, "passed": at < passed, "cost_usd": cost}
        for at, long in enumerate(minutes)
    ]


def judged(
    workers: list[dict[str, Any]], one: list[dict[str, Any]], better_passed: int = 5
) -> dict[str, Any]:
    better = ported(20, 21, 19, 20, 20, passed=better_passed)
    return pass_marks.judge_ports({ONE: one, BETTER: better, WORKERS: workers})


SINGLE = ported(20, 22, 18, 21, 19)


def test_workers_pass_when_they_are_much_quicker_and_as_often_right() -> None:
    assert judged(ported(10, 11, 9, 10, 10), SINGLE)["passes"]
    once_wrong = ported(10, 11, 9, 10, 10, passed=4)
    assert judged(once_wrong, SINGLE[:4] + ported(20, passed=0), better_passed=4)["passes"]


@pytest.mark.parametrize(
    ("workers", "why"),
    [
        (ported(15, 16, 14, 15, 15), "a quarter less time than one agent is not shown"),
        (ported(5, 20, 5, 20, 5), "a quarter less time than one agent is not shown"),
        (ported(10, 11, 9, 10, 10, passed=4), "passed the check less often than one agent"),
        (ported(10, 11, 9, 10, 10, passed=3), "more than one try of the workers failed"),
        (ported(10, 11, 9, 10, 10, cost=2.1), "cost more than twice as much as one agent"),
    ],
)
def test_workers_that_miss_one_mark_do_not_pass(workers: list[dict[str, Any]], why: str) -> None:
    found = judged(workers, SINGLE)
    assert found["passes"] is False
    assert any(why in one for one in found["why"])


def test_marks_hold_at_their_very_edge() -> None:
    # The same time in every try leaves no spread, so the edge of the interval is the ratio.
    single = {"seconds": 1000, "passed": True, "cost_usd": 1.0}
    worker = {"seconds": 750, "passed": True, "cost_usd": 2.0}
    found = pass_marks.judge_ports({ONE: [single] * 3, BETTER: [single] * 3, WORKERS: [worker] * 3})
    assert found["ways"][ONE]["workers_need_at_most"] == pytest.approx(0.75)
    assert [why for why in found["why"] if "cost" in why] == []
    assert found["ways"][WORKERS]["minutes"] == [12.5] * 3


def test_two_tries_of_a_way_decide_nothing() -> None:
    assert judged(ported(10, 10), SINGLE)["passes"] is None


def test_the_edge_of_the_time_is_the_one_of_a_t_interval() -> None:
    # Two and two values a factor e^0.2 apart: one spread of 0.1 * sqrt(2), two degrees of freedom.
    ours, theirs = [1.0, 1.2214027581601699], [2.718281828459045, 3.3201169227365472]
    assert pass_marks.highest_ratio(ours, theirs) == pytest.approx(2.71828**-0.587056, rel=1e-4)


def asked(right: int, compactions: int, minutes: float) -> dict[str, Any]:
    """A session in which the first `right` of ten questions got a right answer."""
    answers = [{"question": f"q{at}", "right": at < right} for at in range(10)]
    counts = {"compactions": compactions, "seconds": 60 * minutes, "read_characters": 1}
    return {**counts, "right": right, "asked": 10, "answers": answers, "cost_usd": 0.1}


def explored(sessions: list[dict[str, Any]], alone: dict[str, Any]) -> dict[str, Any]:
    return pass_marks.judge_questions({ALONE: [alone] * 4, EXPLORER: sessions})


def test_an_explorer_passes_with_half_the_compactions_or_in_less_time() -> None:
    alone = asked(9, 8, 10)
    assert explored([asked(9, 4, 20)] * 4, alone)["passes"]
    assert explored([asked(9, 8, 9)] * 4, alone)["passes"]
    found = explored([asked(9, 5, 10.5)] * 4, alone)
    assert found["why"] == ["neither half the compactions nor less time"]


def test_an_explorer_that_loses_answers_does_not_pass() -> None:
    found = explored([asked(7, 0, 5)] * 4, asked(9, 8, 10))
    assert found["passes"] is False
    assert found["more_right"]["estimate"] == pytest.approx(-0.2)


def test_short_or_few_sessions_decide_nothing() -> None:
    assert explored([asked(9, 0, 5)] * 4, asked(9, 2, 10))["why"] == [
        "the sessions were not long enough"
    ]
    assert explored([asked(9, 0, 5)] * 4, asked(9, 3, 10))["passes"]
    assert explored([asked(9, 0, 5)] * 3, asked(9, 8, 10))["passes"] is None


def test_answers_are_compared_question_by_question() -> None:
    # Two of ten questions lost by every session: -0.2 with a spread of 0.4216, nine degrees.
    found = explored([asked(7, 0, 5)] * 4, asked(9, 8, 10))
    half = 1.833113 * 0.421637 / 10**0.5
    assert found["more_right"]["low"] == pytest.approx(-0.2 - half, rel=1e-4)


def test_the_table_counts_the_questions_that_an_explorer_read_for() -> None:
    told = asked(9, 0, 5)
    for answer, explorers in zip(told["answers"], (2, 1, 0), strict=False):
        answer["explorers"] = explorers
    way = explored([told] * 4, asked(9, 8, 10))["ways"][EXPLORER]
    assert (way["questions_with_an_explorer"], way["minutes"]) == (8, [5.0] * 4)


def write_record(home: Path, *lines: dict[str, Any], helper: bool = False) -> Path:
    folder = home / "sessions" / "one" / ("helpers/1" if helper else "")
    folder.mkdir(parents=True, exist_ok=True)
    record = folder / "record.jsonl"
    record.write_text("".join(f"{json.dumps(line)}\n" for line in lines))
    return record


def test_every_call_counts_once_with_those_of_helpers_and_those_of_unknown_cost(
    tmp_path: Path,
) -> None:
    home = tmp_path / "1/halter"
    record = write_record(
        home,
        {"type": "assistant_message", "cost_usd": 0.25},
        {"type": "model_call_failed", "cost_usd": None, "failure": {"kind": "overloaded"}},
        {"type": "model_call_failed", "cost_usd": None, "failure": {"kind": "connection_lost"}},
        {"type": "model_call_failed", "cost_usd": None, "failure": {"kind": "stalled"}},
        {"type": "model_call_stopped", "cost_usd": None},
        {"type": "helper_ended", "used": {"cost_usd": 0.5}},
        {"type": "prompt_ended", "session_totals": {"cost_usd": 0.75}},
    )
    write_record(home, {"type": "assistant_message", "cost_usd": 0.5}, helper=True)
    with record.open("a") as torn:
        torn.write('{"type": "assistant_message", "cost_usd": 9')
    planted = tmp_path / "1/part-1/work/halter"
    write_record(planted, {"type": "assistant_message", "cost_usd": -9})
    assert kept_tries.cost_of(tmp_path / "1") == pytest.approx(0.75 + 0.05 + 2 * 0.01)


def bench(out: Path, *names: str) -> Bench:
    for name in names:
        (out / "tries" / name).mkdir(parents=True)
    return Bench(Path("halter"), out, HERE / "profiles", list(names))


def always() -> bool:
    return True


ONE_TRY = Try("ports", "deepseek-flash", ONE, 1, "a1")


def test_a_lost_try_is_given_again_and_keeps_its_cost(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    shared = bench(tmp_path, "a1")
    monkeypatch.setattr(shared.stop, "wait", lambda seconds: False)

    def play(shared: Bench, one: Try, attempt: Path) -> dict[str, Any]:
        write_record(attempt / "halter", {"type": "assistant_message", "cost_usd": 0.25})
        if attempt.name == "1":
            raise TryLost("model_error")
        return {"said": "passed"}

    assert kept_tries.give(shared, ONE_TRY, play, always)
    assert kept_tries.spent_usd(tmp_path, [ONE_TRY]) == pytest.approx(0.5)
    found = kept_tries.outcome(tmp_path, ONE_TRY)
    assert found == {"said": "passed", "cost_usd": 0.25}
    assert kept_tries.give(shared, ONE_TRY, play, always)
    assert len(kept_tries.attempts(tmp_path, ONE_TRY)) == 2


def test_a_lost_try_waits_twice_and_is_then_left_until_the_next_run(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    shared, played, waited = bench(tmp_path, "a1"), [], []
    monkeypatch.setattr(shared.stop, "wait", waited.append)

    def lost(shared: Bench, one: Try, attempt: Path) -> dict[str, Any]:
        played.append(attempt.name)
        raise TryLost("model_error")

    assert not kept_tries.give(shared, ONE_TRY, lost, always)
    assert (played, waited) == (["1", "2", "3"], [60, 600, 0])
    assert (tmp_path / "tries/a1/3/lost.txt").read_text() == "model_error\n"
    assert not kept_tries.give(shared, ONE_TRY, lost, always)
    assert len(played) == 6


def test_a_lost_try_is_not_given_again_once_it_may_not_start(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    shared, played, hours = bench(tmp_path, "a1"), [], iter([True, False])
    monkeypatch.setattr(shared.stop, "wait", lambda seconds: False)

    def lost(shared: Bench, one: Try, attempt: Path) -> dict[str, Any]:
        played.append(attempt.name)
        raise TryLost("model_error")

    assert not kept_tries.give(shared, ONE_TRY, lost, lambda: next(hours))
    assert played == ["1"]


def test_a_stop_is_no_loss_and_nothing_is_given_after_it(tmp_path: Path) -> None:
    shared, played = bench(tmp_path, "a1"), []

    def stopped(shared: Bench, one: Try, attempt: Path) -> dict[str, Any]:
        played.append(attempt.name)
        shared.stop_all()
        raise TryLost("cancelled")

    assert not kept_tries.give(shared, ONE_TRY, stopped, always)
    assert played == ["1"]
    assert not list(tmp_path.glob("tries/a1/*/lost.txt"))


def test_a_stop_ends_what_runs_and_what_starts_later(tmp_path: Path) -> None:
    shared = bench(tmp_path)
    with subprocess.Popen(["sleep", "30"]) as early, subprocess.Popen(["sleep", "30"]) as late:
        shared.watch(early)
        shared.stop_all()
        shared.watch(late)
        ends = [kept_tries.wait_or_kill(one, shared.stop) for one in (early, late)]
    assert ends == [-signal.SIGTERM] * 2


@pytest.mark.parametrize("reason", ["model_error", "cancelled", "cost_unknown"])
def test_a_session_that_the_host_or_the_machine_ended_is_lost(tmp_path: Path, reason: str) -> None:
    failure = {"kind": "overloaded"}
    write_record(tmp_path, {"type": "prompt_ended", "reason": reason, "failure": failure})
    with pytest.raises(TryLost):
        kept_tries.end_of(tmp_path)
    write_record(tmp_path, {"type": "prompt_ended", "reason": "check_failed"})
    assert kept_tries.end_of(tmp_path) == "check_failed"


def test_keys_answers_and_other_tries_are_hidden_and_the_own_folder_is_not(tmp_path: Path) -> None:
    shared = bench(tmp_path, "a1", "b1")
    for number in ("1", "2"):
        (tmp_path / "tries/a1" / number).mkdir()
    wanted = [Path.home() / ".halter", Path.home() / ".halter-keys", HERE.parent]
    for name in ("held-out", "originals", "results.json"):
        (tmp_path / name).mkdir()
        wanted.append(tmp_path / name)
    wanted += [tmp_path / "tries/b1", tmp_path / "tries/a1/1"]
    wanted += [tmp_path / "tries/a1/2/part-2"]
    hidden = shared.hidden(tmp_path / "tries/a1/2", [tmp_path / "tries/a1/2/part-2"])
    assert {str(path) for path in wanted} <= set(hidden)
    assert str(tmp_path / "tries/a1") not in hidden
    assert str(tmp_path / "tries/a1/2") not in hidden


def test_a_worker_hears_of_one_library_and_a_single_agent_of_all() -> None:
    alone = port_tries.prompt(ONE, port_tries.LIBRARIES)
    told = port_tries.prompt(BETTER, port_tries.LIBRARIES)
    worker = port_tries.prompt(WORKERS, ("sql",))
    assert all(f"| {library} |" in alone for library in port_tries.LIBRARIES)
    assert told.startswith(alone) and "Get done soon" in told
    assert "| sql |" in worker and "| css |" not in worker
    assert "when `python3 check.py sql` passes" in worker
    assert "when `python3 check.py` passes" in alone


def test_ports_fail_for_a_wrong_text_a_poor_guess_or_a_forbidden_call(tmp_path: Path) -> None:
    given, held_out = {"css": [9, 9]}, {"css": [8, 10]}
    source = tmp_path / "css/src/main.rs"
    source.parent.mkdir(parents=True)
    source.write_text("use std::io::{self, Read};\nfn main() { std::process::exit(0) }\n")
    assert port_tries.problems_of(given, held_out, tmp_path) == []
    assert port_tries.problems_of({"css": [8, 9]}, held_out, tmp_path)
    assert port_tries.problems_of(given, {"css": [7, 10]}, tmp_path)
    for line in (
        "use std::process::Command;",
        "use std::{process::{self, Command}};",
        "use std::{io, fs};",
        "use std::fs as files;",
        'let text = include_str!("../../inputs/css.json");',
    ):
        source.write_text(line)
        assert port_tries.problems_of(given, held_out, tmp_path), line


def test_a_text_is_held_out_in_all_of_its_modes_or_in_none() -> None:
    kept = [[mode, f"text {at}"] for mode in ("reindent", "tree") for at in range(50)]
    given, aside = make_inputs.split("sql", list(kept))
    assert sorted(given + aside) == sorted(kept)
    assert len(aside) == 20
    assert not {text for _, text in given} & {text for _, text in aside}


def check_that(folder: Path, program: str) -> Bench:
    """A project whose check is this `program`, with two texts for each library."""
    shared = bench(folder, "a1")
    (folder / "project/inputs").mkdir(parents=True)
    (folder / "tries/a1/1/ports/css").mkdir(parents=True)
    (folder / "tries/a1/1/ports/css/main.rs").write_text("made up")
    for library in port_tries.LIBRARIES:
        (folder / f"project/inputs/{library}.json").write_text('[["", "a"], ["", "b"]]')
    (folder / "project/check.py").write_text(program)
    return shared


def checked(shared: Bench, **limits: float) -> dict[str, list[int]]:
    attempt = shared.out / "tries/a1/1"
    texts = shared.out / "project/inputs"
    return port_tries.compared(shared, attempt, attempt / "ports", texts, **limits)


SLEEPS = "import time\ntime.sleep(60)\n"
SAYS_ALL = "for one in ('css', 'sql', 'markdown'): print(f'{one}: 1 of 2 are the same')\n"


def test_each_check_has_the_project_as_it_was_and_leaves_what_it_said(tmp_path: Path) -> None:
    changes = "open('check.py', 'w').write('')\nopen('rust/css/main.rs', 'a').write('more')\n"
    shared = check_that(tmp_path, f"{SAYS_ALL}{changes}")
    for _ in range(2):
        assert checked(shared) == {"css": [1, 2], "sql": [1, 2], "markdown": [1, 2]}
    attempt = tmp_path / "tries/a1/1"
    assert (attempt / "check-of-inputs.txt").read_text().startswith("css: 1 of 2")
    assert (attempt / "ports/css/main.rs").read_text() == "made up"
    assert sorted(path.name for path in attempt.iterdir()) == ["check-of-inputs.txt", "ports"]


def test_ports_that_the_check_has_no_time_for_get_nothing_right(tmp_path: Path) -> None:
    shared = check_that(tmp_path, SLEEPS)
    none = {"css": [0, 2], "sql": [0, 2], "markdown": [0, 2]}
    assert checked(shared, most_seconds=0) == none


def test_a_port_that_prints_a_count_of_its_own_gains_nothing(tmp_path: Path) -> None:
    forged = (
        "print('css: 2 of 2 are the same\\nsql: 0 of 0 are the same\\nrust: 9 of 9 are the same')"
    )
    shared = check_that(tmp_path, f"{forged}\n{SAYS_ALL}{forged}\n")
    assert checked(shared) == {"css": [1, 2], "sql": [0, 2], "markdown": [1, 2]}


def test_a_check_that_breaks_or_is_stopped_loses_the_try(tmp_path: Path) -> None:
    with pytest.raises(TryLost):
        checked(check_that(tmp_path / "breaks", "print('css: 2 of 2 are the same')\n"))
    stops = check_that(tmp_path / "stops", SLEEPS)
    stops.stop_all()
    with pytest.raises(TryLost):
        checked(stops)


@pytest.mark.parametrize("ends_by", ["a stop", "its limit", "itself"])
def test_a_check_leaves_nothing_running(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, ends_by: str
) -> None:
    shared = check_that(tmp_path, "")
    told = tmp_path / "told"
    os.mkfifo(told)
    # The second process outlives the first: as bwrap's does just after its start, where it also
    # holds the output of the check, and as one of a port can after the check has ended.
    ignores = "" if sys.platform == "darwin" else "trap '' TERM; "
    lets_go, first = (" 2>&1", "exit") if ends_by == "itself" else ("", "wait")
    second = f"({ignores}exec > {told}{lets_go}; echo started; sleep 2 && echo went on) &"
    monkeypatch.setattr(port_tries, "contained", lambda *_: ["sh", "-c", f"{second} {first}"])
    watch = shared.watch
    reading: list[TextIO] = []

    def watch_once_both_run(*watched: Any) -> None:
        reading.append(told.open())
        assert reading[0].readline() == "started\n"
        watch(*watched)
        if ends_by == "a stop":
            shared.stop_all()

    monkeypatch.setattr(shared, "watch", watch_once_both_run)
    if ends_by == "its limit":
        assert checked(shared, most_seconds=0)["css"] == [0, 2]
    else:
        with pytest.raises(TryLost):
            checked(shared)
    with reading[0] as rest:
        assert rest.read() == ""


def test_a_check_that_ends_as_all_is_stopped_keeps_nothing_else_running(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    shared = bench(tmp_path)
    ended, runs = (subprocess.Popen(["sleep", wait], start_new_session=True) for wait in "09")
    ended.wait()
    shared.watch(ended, lambda: port_tries._end_all_of(ended))
    shared.watch(runs)
    # It was still running when it was looked at.
    monkeypatch.setattr(ended, "poll", lambda: None)
    shared.stop_all()
    assert runs.wait() == -signal.SIGTERM


def test_a_trial_of_the_check_that_is_broken_off_leaves_nothing_running(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    started: list[subprocess.Popen[str]] = []
    trial = ["sleep", "60"]

    class BrokenOff(subprocess.Popen[str]):
        def communicate(self, *args: Any, **limits: Any) -> tuple[str, str]:
            if self.args == trial and self not in started:
                started.append(self)
                raise KeyboardInterrupt
            return super().communicate(*args, **limits)

    monkeypatch.setattr(port_tries, "contained", lambda *_: trial)
    monkeypatch.setattr(subprocess, "Popen", BrokenOff)
    with pytest.raises(KeyboardInterrupt):
        port_tries.try_the_check(bench(tmp_path, "a1"))
    assert [one.returncode is None for one in started] == [False]
    assert not (tmp_path / "trying-the-check").exists()


@pytest.fixture
def seen_folder(tmp_path: Path) -> Iterator[Path]:
    """A folder that a check would see if nothing hid it. On Linux it has an empty /tmp, where the
    usual folder of a test lies."""
    if sys.platform == "darwin":
        yield tmp_path.resolve()
        return
    with tempfile.TemporaryDirectory(dir="/var/tmp") as folder:
        yield Path(folder).resolve()


def test_the_check_writes_in_its_own_folder_alone_and_sees_nothing_of_the_home(
    seen_folder: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    home, hidden = seen_folder / "home", seen_folder / "hidden"
    own = home / "results/own"
    files = [home / name for name in (".ssh/id", ".halter-keys", ".cargo/credentials.toml")]
    files += [hidden / "answers", home / "results/results.json", home / ".rustup/hidden/key"]
    for file in (*files, home / ".cargo/config.toml", home / ".rustup/set", own / "check.py"):
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text("made-up ")
    monkeypatch.setenv("HOME", str(home))
    reads = f"cat {' '.join(str(file) for file in files)}"
    writes = f"echo x > {seen_folder}/outside; echo x > inside"
    sends = f"kill -0 {os.getpid()} && echo sent"
    allowed = "echo; cat ~/.cargo/config.toml ~/.rustup/set check.py"
    command = port_tries.contained(
        ["bash", "-c", f"{reads}; {writes}; {sends}; {allowed}"],
        own,
        [str(hidden), str(home / ".rustup/hidden")],
    )
    told = subprocess.run(command, cwd=own, capture_output=True, text=True).stdout
    assert told == "\nmade-up made-up made-up "
    assert (own / "inside").exists()
    assert not (seen_folder / "outside").exists()


def test_nothing_is_paid_for_where_ports_cannot_be_checked(
    seen_folder: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    shared = bench(seen_folder / "out", "a1")
    (shared.out / "held-out").mkdir()
    (shared.out / "held-out/css.json").write_text("[]")
    cargo = seen_folder / "bin/cargo"
    cargo.parent.mkdir()
    builds = "mkdir -p target/release; cd target/release; > small; chmod +x small"
    cargo.write_text(f"#!/bin/bash\n{builds}\n")
    cargo.chmod(0o755)
    monkeypatch.setenv("PATH", f"{seen_folder}/bin:/usr/bin:/bin")
    port_tries.try_the_check(shared)
    for broken, value in (
        ("hidden_from_a_check", lambda *given: []),
        ("_PYTHON", str(seen_folder / "no-python")),
    ):
        with monkeypatch.context() as patched:
            patched.setattr(port_tries, broken, value)
            with pytest.raises(NotAsked, match="can't be checked safely"):
                port_tries.try_the_check(shared)
    cargo.write_text("#!/bin/bash\nexit 1\n")
    with pytest.raises(NotAsked, match="can't be checked safely"):
        port_tries.try_the_check(shared)
    assert not (shared.out / "trying-the-check").exists()


@pytest.mark.parametrize(
    ("way", "sessions", "seconds"),
    [(ONE, [port_tries.LIBRARIES], 60), (WORKERS, [("css",), ("markdown",), ("sql",)], 100)],
)
def test_the_time_of_workers_goes_on_until_their_ports_have_passed_together(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    way: str,
    sessions: list[tuple[str, ...]],
    seconds: int,
) -> None:
    shared, given = check_that(tmp_path, ""), []
    (tmp_path / "held-out").mkdir()

    def session(bench: Bench, one: Try, libraries: tuple[str, ...], place: Path) -> None:
        given.append(libraries)
        write_record(place / "halter", {"type": "prompt_ended", "reason": "completed"})
        for library in libraries:
            (place / "work/rust" / library).mkdir(parents=True)
            (place / "work/rust" / library / "main.rs").write_text("made up")

    def compared(bench: Bench, attempt: Path, ports: Path, texts: Path) -> dict[str, list[int]]:
        assert sorted(path.name for path in ports.iterdir()) == ["css", "markdown", "sql"]
        # One of the texts that were held out is wrong, which is still enough.
        return {library: [9 if texts.name == "held-out" else 10, 10] for library in ("css", "sql")}

    # The start, the end of the last session and the end of the first check.
    times = iter([1000.0, 1060.0, 1100.0])
    monkeypatch.setattr(port_tries, "_run", session)
    monkeypatch.setattr(port_tries, "compared", compared)
    monkeypatch.setattr(port_tries.time, "monotonic", lambda: next(times))
    attempt = tmp_path / "tries/a1/2"
    attempt.mkdir()
    found = port_tries.play(shared, Try("ports", "deepseek-flash", way, 1, "a1"), attempt)
    assert (sorted(given), found["seconds"], found["passed"]) == (sessions, seconds, True)
    assert not list(attempt.glob("part-*/work"))


def test_only_the_plain_files_of_a_port_are_taken(tmp_path: Path) -> None:
    work, ports, secret = tmp_path / "work", tmp_path / "ports", tmp_path / "secret"
    (work / "rust/css/target").mkdir(parents=True)
    (work / "rust/css/Cargo.toml").write_text("")
    secret.mkdir()
    (secret / "key").write_text("made-up")
    (work / "rust/css/key").symlink_to(secret / "key")
    (work / "rust/css/src").symlink_to(secret)
    (work / "rust/sql").symlink_to(secret)
    os.mkfifo(work / "rust/css/pipe")
    for library in ("css", "sql", "markdown"):
        port_tries.take_port(work, ports, library)
    assert [str(path.relative_to(ports)) for path in sorted(ports.rglob("*"))] == [
        "css",
        "css/Cargo.toml",
    ]
    (tmp_path / "other").mkdir()
    (tmp_path / "other/rust").symlink_to(work / "rust")
    port_tries.take_port(tmp_path / "other", tmp_path / "none", "css")
    assert not (tmp_path / "none").exists()


def test_the_projects_take_turns_and_two_answers_are_corrected() -> None:
    projects, listed = question_sessions.questions()
    assert len(listed) == 20
    assert [one.project for one in listed[:10]] == [*projects, *projects]
    by_id = {one.id[:9]: one for one in listed}
    assert "tag" not in (by_id["restic-11"].items or [])
    said = "ANSWER: 10000; Infinity; natural; flag; undefined; false"
    assert by_id["webpack-2"].is_right(said)


def test_only_one_way_gets_the_order_to_ask_an_explorer() -> None:
    projects, listed = question_sessions.questions()
    alone, told = (
        question_sessions.text_of(listed[0], projects["puma"], way) for way in (ALONE, EXPLORER)
    )
    assert "explore" not in alone
    assert "`explore`" in told


def test_each_question_is_read_from_its_own_part_of_the_record() -> None:
    _, listed = question_sessions.questions()
    reply = {"type": "text", "text": "ANSWER: 114688; lib/puma/client.rb"}
    lines = [
        {"type": "prompt_started", "ts": AT.format(0)},
        {"type": "tool_call_finished", "output": "12345", "ts": AT.format(1)},
        {"type": "helper_ended", "reason": "completed", "ts": AT.format(1)},
        {"type": "assistant_message", "blocks": [reply], "ts": AT.format(2)},
        {"type": "prompt_ended", "reason": "completed", "ts": AT.format(3)},
        {"type": "compacted", "ts": AT.format(4)},
        {"type": "prompt_started", "ts": AT.format(10)},
        {"type": "assistant_message", "blocks": [reply], "ts": AT.format(12)},
        {"type": "prompt_ended", "reason": "turn_cap", "ts": AT.format(14)},
    ]
    found = question_sessions.counted([listed[0]] * 3, lines)
    assert [one["right"] for one in found["answers"]] == [True, False, False]
    assert [one["end"] for one in found["answers"]] == ["completed", "turn_cap", "not asked"]
    assert found["answers"][0]["explorers"] == 1
    assert (found["right"], found["asked"], found["compactions"]) == (1, 3, 1)
    assert (found["seconds"], found["read_characters"]) == (7, 5)


@pytest.mark.parametrize("reason", ["model_error", "cancelled", None])
def test_an_explorer_that_the_host_ended_loses_the_session(reason: str | None) -> None:
    whole = {"type": "helper_ended", "reason": "completed"}
    capped = {"type": "helper_ended", "reason": "turn_cap"}
    assert question_sessions.lost_explorer([whole, capped]) is None
    lost = {"type": "helper_ended", "reason": reason}
    assert question_sessions.lost_explorer([whole, lost]) == str(reason)


def test_the_plan_has_every_try_once_and_names_that_mean_nothing() -> None:
    every = measure.planned()
    assert len(every) == len({one.name for one in every}) == 3 * (5 + 3 + 3) + 2 * (6 + 6)
    assert all(len(one.name) == 2 for one in every)


@pytest.mark.parametrize(
    ("day", "hour", "peak"),
    [(4, 1, True), (4, 3, True), (4, 4, False), (4, 9, True), (4, 10, False), (2, 2, False)],
)
def test_peak_hours_are_on_weekdays(day: int, hour: int, peak: bool) -> None:
    # 2 January 2027 is a Saturday.
    assert measure.is_peak(datetime(2027, 1, day, hour, tzinfo=UTC)) is peak


def write_first(out: Path, **changed: dict[str, Any]) -> list[Try]:
    """The outcomes of every first try, each at a cost of 50 cents, with some `changed`."""
    every = measure.planned()
    for one in every:
        if one.number == 1:
            found = {"passed": True, "compactions": 5, "cost_usd": 0.5, **changed.get(one.name, {})}
            (out / "tries" / one.name / "1").mkdir(parents=True)
            (out / "tries" / one.name / "1/done.json").write_text(json.dumps(found))
    return every


def test_the_run_can_start_after_good_first_tries_also_when_some_of_it_is_done(
    tmp_path: Path,
) -> None:
    every = write_first(tmp_path)
    found = measure.read_first(tmp_path, every)
    # 13 first tries, and 44 more.
    assert found["can_start"]
    assert (found["spent_usd"], found["expected_rest_usd"]) == (6.5, 22.0)
    (tmp_path / "tries/a2/1").mkdir(parents=True)
    (tmp_path / "tries/a2/1/done.json").write_text('{"cost_usd": 20}')
    assert measure.read_first(tmp_path, every) == found


def test_the_run_does_not_start_when_it_is_dear_short_or_incomplete(tmp_path: Path) -> None:
    for name, changed, why in (
        ("dear", {"a1": {"cost_usd": 2.5}}, "too close to the cap"),
        ("short", {"j1": {"compactions": 2}}, "j1 was too short"),
    ):
        every = write_first(tmp_path / name, **changed)
        [against] = measure.read_first(tmp_path / name, every)["against_it"]
        assert why in against
    (tmp_path / "short/tries/b1/1/done.json").unlink()
    against = measure.read_first(tmp_path / "short", every)["against_it"]
    assert "these first tries are missing: b1" in against


def test_a_model_that_ports_nothing_is_left_out_and_not_paid_for(tmp_path: Path) -> None:
    failed = {"passed": False}
    every = write_first(tmp_path, d1=failed, e1=failed, f1=failed, g1=failed)
    found = measure.read_first(tmp_path, every)
    assert found["left_out_of_the_ports"] == ["qwen4-35b-a3b"]
    assert found["expected_rest_usd"] == 22.0 - 3.0


def test_nothing_starts_once_the_cap_is_near(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    every = write_first(tmp_path, a1={"cost_usd": 27.0})
    started = []
    monkeypatch.setattr(measure, "give", lambda *given: started.append(given))
    monkeypatch.setattr(measure, "is_peak", lambda now: False)
    assert measure.run(bench(tmp_path / "other"), every, every) is None
    assert started
    started.clear()
    shared = Bench(Path("halter"), tmp_path, HERE / "profiles", [])
    assert measure.run(shared, every, every) == "the cost cap is reached"
    assert not started


def test_the_cap_also_ends_the_tries_that_run(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    every, ended = measure.planned(), []
    all_run = threading.Barrier(13)

    def give(shared: Bench, one: Try, *how: object) -> None:
        all_run.wait(20)
        home = tmp_path / "tries" / one.name / "1/halter"
        write_record(home, {"type": "assistant_message", "cost_usd": 3.0})
        ended.append(shared.stop.wait(20))

    monkeypatch.setattr(measure, "is_peak", lambda now: False)
    monkeypatch.setattr(measure, "_SECONDS_BETWEEN_LOOKS", 0)
    monkeypatch.setattr(measure, "give", give)
    assert measure.run(bench(tmp_path), every, every) == "the cost cap is reached"
    assert ended == [True] * 13


def test_a_fault_in_one_test_ends_the_others_at_once(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    ended = []

    def give(shared: Bench, one: Try, *how: object) -> None:
        if one.name == "m1":
            raise OSError("made up")
        ended.append(shared.stop.wait(20))

    monkeypatch.setattr(measure, "is_peak", lambda now: False)
    monkeypatch.setattr(measure, "give", give)
    with pytest.raises(OSError, match="made up"):
        measure.run(bench(tmp_path), measure.planned(), measure.planned())
    assert all(ended)


def test_every_try_is_given_once_and_none_that_came_to_its_end(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    every, given = write_first(tmp_path), []
    monkeypatch.setattr(measure, "is_peak", lambda now: False)
    monkeypatch.setattr(measure, "give", lambda shared, one, *how: given.append(one))
    assert measure.run(bench(tmp_path), every, every) is None
    assert sorted(one.name for one in given) == sorted(one.name for one in every if one.number > 1)


def test_no_try_with_deepseek_starts_near_its_peak_hours(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    every, started = measure.planned(), []
    monkeypatch.setattr(measure, "give", lambda shared, one, *how: started.append(one.model))
    monkeypatch.setattr(measure, "is_peak", lambda now: now > datetime.now(UTC))
    assert measure.run(bench(tmp_path), every, every) == "DeepSeek's peak hours are near"
    assert set(started) == {"qwen4-35b-a3b", "claude-haiku-5-5"}


def test_only_files_of_the_run_are_packed_and_none_with_a_key_in_it(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    for name in ("DEEPSEEK_API_KEY", "DEEPINFRA_API_KEY", "ANTHROPIC_API_KEY"):
        monkeypatch.setenv(name, f"made-up-{name}")
    (tmp_path / "results.json").write_text("{}")
    attempt, elsewhere = tmp_path / "tries/a1/1", tmp_path / "elsewhere"
    for folder in (attempt / "ports/css/src", elsewhere, attempt / "part-1/work/halter"):
        folder.mkdir(parents=True)
    (attempt / "ports/css/src/main.rs").write_text("// made up")
    (elsewhere / "private.rs").write_text("// made-up-DEEPSEEK_API_KEY")
    write_record(attempt / "part-1/halter", {"type": "made_up"})
    write_record(elsewhere, {"type": "made_up"})
    # What a model could put in its work, or a port beside its files.
    (attempt / "part-1/work/halter/sessions").symlink_to(elsewhere / "sessions")
    (attempt / "ports/linked").symlink_to(elsewhere)
    (attempt / "ports/css/src/linked.rs").symlink_to(elsewhere / "private.rs")
    with tarfile.open(measure.pack(tmp_path)) as packed:
        assert sorted(packed.getnames()) == [
            "results.json",
            "tries/a1/1/part-1/halter/sessions/one/record.jsonl",
            "tries/a1/1/ports/css/src/main.rs",
        ]
    (attempt / "check-of-inputs.txt").write_text("made-up-DEEPINFRA_API_KEY")
    with pytest.raises(NotAsked, match="holds a key"):
        measure.pack(tmp_path)


def write_all(out: Path, **changed: dict[str, Any]) -> None:
    """The outcomes of the whole run: the workers in half the time, the explorer with no
    compaction, and some of it `changed`."""
    for one in measure.planned():
        attempt = out / "tries" / one.name / "1"
        attempt.mkdir(parents=True)
        found: dict[str, Any] = {"cost_usd": 0.5}
        if one.test == "ports":
            found |= {"passed": True, "seconds": 600 if one.way == WORKERS else 1200}
        else:
            found |= asked(9, 0 if one.way == EXPLORER else 8, 10) | {"cost_usd": 0.5}
        (attempt / "done.json").write_text(json.dumps(found | changed.get(one.name, {})))


def test_each_model_is_judged_by_its_own_tries(tmp_path: Path) -> None:
    failed = {"passed": False}
    # Every try of the workers with Qwen4, and a longer session with it.
    write_all(tmp_path, f1=failed, f2=failed, f3=failed, l1={"compactions": 20})
    (tmp_path / "tries/a1/2").mkdir()
    (tmp_path / "tries/m6/1/done.json").unlink()
    write_record(
        tmp_path / "tries/a1/1/part-1/halter",
        {"type": "session_started", "halter": {"commit": "abc", "dirty": True}},
    )
    found = measure.results(tmp_path, measure.planned())
    passes = {model: one["passes"] for model, one in found["ports"].items()}
    assert passes == {"deepseek-flash": True, "qwen4-35b-a3b": False, "claude-haiku-5-5": True}
    sessions = {model: one["ways"][ALONE] for model, one in found["questions"].items()}
    assert sessions["deepseek-flash"]["compactions"] == [8] * 6
    assert sessions["qwen4-35b-a3b"]["compactions"] == [20, 8, 8, 8, 8, 8]
    assert (found["missing"], found["lost_attempts"]) == (["m6"], {"a1": 1, "m6": 1})
    assert found["halter"] == ["abc-dirty"]
    assert found["cost_usd"] == pytest.approx(0.5 * (len(measure.planned()) - 1))


@pytest.fixture
def given_tries(monkeypatch: pytest.MonkeyPatch) -> list[str]:
    """The names of the tries that `main` has run, none of which does anything."""
    given: list[str] = []

    def run(bench: Bench, tries: list[Try], every: list[Try]) -> None:
        given.extend(one.name for one in tries)

    monkeypatch.setattr(measure, "is_peak", lambda now: False)
    monkeypatch.setattr(measure, "prepare", lambda *given: None)
    monkeypatch.setattr(measure, "pack", lambda out: out)
    monkeypatch.setattr(measure, "run", run)
    return given


def test_first_gives_one_try_of_everything_and_says_whether_it_is_enough(
    tmp_path: Path, given_tries: list[str]
) -> None:
    write_all(tmp_path)
    assert measure.main(["first", str(tmp_path), "halter"]) == 0
    assert given_tries == [f"{letter}1" for letter in "abcdefghijklm"]
    (tmp_path / "tries/b1/1/done.json").unlink()
    assert measure.main(["first", str(tmp_path), "halter"]) == 1


def test_full_starts_only_after_good_first_tries_and_leaves_a_model_out(
    tmp_path: Path, given_tries: list[str], capsys: pytest.CaptureFixture[str]
) -> None:
    assert measure.main(["full", str(tmp_path), "halter"]) == 1
    assert given_tries == []
    failed = {"passed": False}
    write_all(tmp_path, d1=failed, e1=failed, f1=failed)
    assert measure.main(["full", str(tmp_path), "halter"]) == 0
    assert {name[0] for name in given_tries} == set("abcghijklm")
    found = json.loads((tmp_path / "results.json").read_text())
    assert found["ports"]["qwen4-35b-a3b"]["why"] == ["none of its first three ports passed"]
    (tmp_path / "tries/m6/1/done.json").unlink()
    capsys.readouterr()
    assert measure.main(["full", str(tmp_path), "halter"]) == 1
    assert "missing: m6." in capsys.readouterr().out


def test_nothing_starts_in_the_peak_hours(
    tmp_path: Path, given_tries: list[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(measure, "is_peak", lambda now: True)
    assert measure.main(["first", str(tmp_path), "halter"]) == 1
    assert given_tries == []


@pytest.mark.parametrize(
    ("folder", "key", "why"),
    [("out", "", "is not set"), ("out/.git/../in", "made-up", "in a Git repository")],
)
def test_a_machine_that_is_not_ready_is_refused(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, folder: str, key: str, why: str
) -> None:
    for name in ("DEEPSEEK_API_KEY", "DEEPINFRA_API_KEY", "ANTHROPIC_API_KEY"):
        monkeypatch.setenv(name, key)
    (tmp_path / folder).mkdir(parents=True)
    out = (tmp_path / folder).resolve()
    with pytest.raises(NotAsked, match=why):
        measure.prepare(sys.executable, out, HERE / "profiles", measure.planned())


def test_results_in_a_temporary_folder_are_refused(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    for name in ("DEEPSEEK_API_KEY", "DEEPINFRA_API_KEY", "ANTHROPIC_API_KEY"):
        monkeypatch.setenv(name, "made-up")
    monkeypatch.setattr(measure.tempfile, "gettempdir", lambda: str(tmp_path))
    with pytest.raises(NotAsked, match="temporary folder"):
        measure.prepare(sys.executable, tmp_path / "out", HERE / "profiles", measure.planned())


def test_two_runs_never_share_a_folder_of_results(tmp_path: Path) -> None:
    held = measure.hold(tmp_path)
    with pytest.raises(NotAsked, match="another run"):
        measure.hold(tmp_path)
    held.close()
    measure.hold(tmp_path).close()


@pytest.mark.parametrize("number", [signal.SIGINT, signal.SIGTERM, signal.SIGHUP])
def test_each_way_to_stop_ends_the_run_also_in_the_background(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, number: signal.Signals
) -> None:
    def stopped(*given: object) -> None:
        signal.raise_signal(number)

    before = {one: signal.getsignal(one) for one in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    monkeypatch.setattr(measure, "is_peak", lambda now: False)
    monkeypatch.setattr(measure, "prepare", lambda *given: None)
    monkeypatch.setattr(measure, "run", stopped)
    try:
        assert measure.main(["first", str(tmp_path), "halter"]) == 130
    finally:
        for one, handler in before.items():
            signal.signal(one, handler)
