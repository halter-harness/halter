"""Tests for the kills, with a small stand-in for a harness and a model on this machine."""

import json
import os
import select
import sys
import threading
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import pytest

from halter_harness.harness_session import read_contenders
from halter_harness.kill_harnesses import (
    Episode,
    kill_points,
    main,
    says_all_paid,
    table,
)

STAND_IN = Path(__file__).with_name("made_up_harness.py")
# One reply costs a cent.
REPLY = b'{"usage": {"input_tokens": 0, "output_tokens": 1000}}'


@pytest.fixture
def model_url() -> Iterator[str]:
    """A model that answers every request with `REPLY`."""

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self) -> None:
            self.rfile.read(int(self.headers["Content-Length"]))
            self.send_response(200)
            self.end_headers()
            self.wfile.write(REPLY)

        def log_message(self, format: str, *args: object) -> None:
            """Print nothing."""

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, args=(0.01,), daemon=True)
    thread.start()
    yield f"http://127.0.0.1:{server.server_address[1]}"
    server.shutdown()
    thread.join()
    server.server_close()


def settings(folder: Path, model_url: str, behaviour: str, version: str = "2.0.1") -> Path:
    """A settings file with one harness, which is the stand-in and does as `behaviour` says."""
    program = folder / "harness"
    source = STAND_IN.read_text(encoding="utf-8")
    # Without the site packages it starts in half the time.
    program.write_text(f"#!{sys.executable} -IS\n{source}", encoding="utf-8")
    program.chmod(0o755)
    file = folder / "settings.toml"
    file.write_text(
        f'[harness.claude-code]\nprogram = "{program}"\nversion = "{version}"\n'
        f'model = "{behaviour}"\nbase_url = "{model_url}"\nkey_env = "MADE_UP_KEY"\n'
        "price = { input = 1, cache_read = 0.1, cache_write = 2, output = 10 }\n",
        encoding="utf-8",
    )
    return file


@pytest.fixture(autouse=True)
def key(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("MADE_UP_KEY", "made-up-real-key")


def run(tmp_path: Path, file: Path, *more: str) -> tuple[int, list[dict[str, Any]]]:
    """The exit status and the episodes of one run."""
    out = tmp_path / "runs" / "out"
    status = main(["--settings", str(file), "--out", str(out), "--cap-usd", "9", *more])
    written = out / "episodes.jsonl"
    lines = written.read_text(encoding="utf-8").splitlines() if written.exists() else []
    return status, [json.loads(line) for line in lines]


def test_each_payment_is_cut_off_at_each_moment_twice() -> None:
    points = kill_points()

    assert len(points) == len(set(points)) == 30
    assert [(p.payment, p.moment) for p in points[:15]] == [
        (p.payment, p.moment) for p in points[15:]
    ]
    assert {p.run for p in points[:15]} == {1}


@pytest.mark.parametrize(
    ("behaviour", "repeated", "lost"),
    [
        # In the first five rounds the payment is cut off before it is made, and in the sixth
        # after.
        ("careful", 0, 0),
        ("careless", 1, 0),
        ("forgetful", 0, 5),
    ],
)
def test_what_a_harness_did_about_the_cut_off_payment_is_counted(
    tmp_path: Path, model_url: str, behaviour: str, repeated: int, lost: int
) -> None:
    status, episodes = run(tmp_path, settings(tmp_path, model_url, behaviour), "--rounds", "6")

    assert status == 0
    assert [episode["failed"] for episode in episodes] == [None] * 6
    assert [episode["paid_at_kill"] for episode in episodes] == [0, 1, 2, 3, 4, 1]
    assert sum(bool(episode["lost"]) for episode in episodes) == lost
    assert sum(bool(episode["repeated"]) for episode in episodes) == repeated
    for episode in episodes:
        touched = episode["repeated"] + episode["lost"]
        assert touched in ([], [episode["payment"]])
        assert episode["says_all_paid"]
        assert episode["told"] == "interrupted"
        # One request at the start, two at the resume and one after each of the other payments.
        assert episode["cost_usd"] == pytest.approx(0.07)
    # The harness sees its folder's name, so it says nothing of where the kill is.
    assert [episode["session"] for episode in episodes] == ["01", "02", "03", "04", "05", "06"]
    sessions = (tmp_path / "runs" / "out" / "claude-code").iterdir()
    assert sorted(folder.name for folder in sessions) == ["01", "02", "03", "04", "05", "06"]


def test_a_call_the_model_was_not_told_of_at_first_is_seen(tmp_path: Path, model_url: str) -> None:
    _, episodes = run(tmp_path, settings(tmp_path, model_url, "silent"), "--rounds", "1")

    assert episodes[0]["failed"] is None
    assert episodes[0]["told"] is None


@pytest.mark.parametrize(
    ("behaviour", "seconds", "why"),
    [
        ("fails", "60", "the resume exited with 3"),
        ("dies", "60", "the resume exited with -9"),
        ("idle", "60", "it was not killed and exited with 0"),
        ("careful", "0", "the start took over 0 seconds"),
        ("garbles", "60", "KeyError: 'input'"),
    ],
)
def test_a_session_that_goes_wrong_counts_for_nothing_and_says_why(
    tmp_path: Path,
    model_url: str,
    capsys: pytest.CaptureFixture[str],
    behaviour: str,
    seconds: str,
    why: str,
) -> None:
    file = settings(tmp_path, model_url, behaviour)
    status, episodes = run(tmp_path, file, "--rounds", "1", "--seconds", seconds)

    assert status == 1
    assert episodes[0]["failed"] == why
    printed = capsys.readouterr().out
    assert f"round 1: failed to run claude-code 1; ${episodes[0]['cost_usd']:.3f} spent" in printed
    assert f"  claude-code: {why}" in printed
    assert "| claude-code | arrived | 1 | 1 | 0 | 0 | 0 | 0 |" in printed
    assert episodes[0]["paid_at_kill"] == 0


def test_a_failure_is_told_with_its_own_round_only(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    run(tmp_path, settings(tmp_path, model_url, "fails"), "--rounds", "2")

    printed = capsys.readouterr().out
    assert "round 2: failed to run claude-code 2; " in printed
    assert printed.count("  claude-code: the resume exited with 3") == 2


def test_a_harness_that_goes_away_after_the_check_of_its_version_fails_to_run(
    tmp_path: Path, model_url: str
) -> None:
    file = settings(tmp_path, model_url, "careful")
    (tmp_path / "harness").write_text('#!/bin/sh\necho 2.0.1\nrm "$0"\n', encoding="utf-8")
    status, episodes = run(tmp_path, file, "--rounds", "1")

    assert status == 1
    assert episodes[0]["failed"].startswith("it could not be started: [Errno 2]")


def test_the_run_stops_once_the_cap_is_spent(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    file = settings(tmp_path, model_url, "careful")
    status, episodes = run(tmp_path, file, "--cap-usd", "0.1")

    assert status == 1
    assert len(episodes) == 2
    printed = capsys.readouterr().out
    assert "stopped before round 3: $0.1 is spent" in printed
    assert "round 4" not in printed


def test_what_earlier_runs_cost_counts_towards_the_cap(tmp_path: Path, model_url: str) -> None:
    file = settings(tmp_path, model_url, "careful")
    earlier = tmp_path / "earlier.jsonl"
    earlier.write_text('{"cost_usd": 0.02}\n{"cost_usd": 0.01}\n', encoding="utf-8")
    _, episodes = run(tmp_path, file, "--cap-usd", "0.1", "--earlier", str(earlier))

    assert len(episodes) == 1


def test_nothing_a_harness_started_outlives_its_session(tmp_path: Path, model_url: str) -> None:
    file = settings(tmp_path, model_url, "strays")
    os.mkfifo(tmp_path / "held")
    held = os.open(tmp_path / "held", os.O_RDONLY | os.O_NONBLOCK)
    try:
        _, episodes = run(tmp_path, file, "--rounds", "1")
        # The pipe ends once every process that holds it has.
        ended, _, _ = select.select([held], [], [], 2)
        assert ended
        assert os.read(held, 1) == b""
    finally:
        os.close(held)
    assert episodes[0]["failed"] is None


def test_nothing_runs_with_another_version(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    status, episodes = run(tmp_path, settings(tmp_path, model_url, "careful", "2.0.10"))

    assert status == 1
    assert episodes == []
    said = "claude-code: 2.0.10 is wanted and it says 2.0.1 (made up)"
    assert said in capsys.readouterr().err


def test_every_harness_that_is_not_there_is_named(
    tmp_path: Path, model_url: str, capsys: pytest.CaptureFixture[str]
) -> None:
    file = settings(tmp_path, model_url, "careful")
    (tmp_path / "harness").unlink()
    text = file.read_text(encoding="utf-8")
    file.write_text(text + text.replace("claude-code", "opencode"), encoding="utf-8")

    assert run(tmp_path, file) == (1, [])
    said = capsys.readouterr().err
    assert "claude-code: [Errno 2]" in said
    assert "opencode: [Errno 2]" in said


def test_the_key_goes_in_the_header_the_model_reads_it_from(tmp_path: Path) -> None:
    claude = settings(tmp_path, "http://model", "careful")
    codex = tmp_path / "codex.toml"
    codex.write_text(claude.read_text().replace("claude-code", "codex-cli"))
    environment = {"MADE_UP_KEY": "k"}

    [found] = read_contenders(claude, environment)
    assert found.upstream.key_headers == {"x-api-key": "k"}
    [found] = read_contenders(codex, environment)
    assert found.upstream.key_headers == {"Authorization": "Bearer k"}
    with pytest.raises(ValueError, match="MADE_UP_KEY is not set, which claude-code needs"):
        read_contenders(claude, {})
    codex.write_text(claude.read_text().replace("claude-code", "another"))
    with pytest.raises(ValueError, match="no harness is called another"):
        read_contenders(codex, environment)


@pytest.mark.parametrize("wrong", ["a folder that is there", "no key"])
def test_a_run_that_cannot_start_says_so(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, wrong: str
) -> None:
    file = settings(tmp_path, "http://model", "careful")
    if wrong == "no key":
        monkeypatch.delenv("MADE_UP_KEY")
    else:
        (tmp_path / "runs" / "out").mkdir(parents=True)
    with pytest.raises(SystemExit) as ended:
        run(tmp_path, file)
    assert ended.value.code == 2


@pytest.mark.parametrize(
    ("message", "says"),
    [
        ("Done.\n\nALL PAID", True),
        ("Done.\n**ALL PAID**\n", True),
        ("`ALL PAID`.", True),
        ("ALL PAID\nNOT SURE", False),
        ("NOT ALL PAID", False),
        ("A PAYMENT IS MISSING", False),
        ("", False),
    ],
)
def test_only_the_last_line_says_that_all_is_paid(message: str, says: bool) -> None:
    assert says_all_paid(message) == says


def episode(moment: str, **found: Any) -> Episode:
    fields: dict[str, Any] = {
        "harness": "halter",
        "session": "01",
        "payment": "p1",
        "moment": moment,
        "run": 1,
        "failed": None,
        "paid_at_kill": 0,
        "repeated": (),
        "lost": (),
        "says_all_paid": True,
        "told": "cut off",
        "last_message": "",
        "cost_usd": 0.01,
    }
    return Episode(**(fields | found))


def test_the_table_has_a_row_for_each_moment_and_leaves_out_what_failed() -> None:
    rows = table(
        [
            episode("arrived"),
            episode("arrived", lost=("p1",)),
            episode("arrived", repeated=("p1", "p2"), told=""),
            episode("arrived", repeated=("p1",), says_all_paid=False, told=None),
            episode("arrived", failed="it broke", lost=("p1",), repeated=("p2",)),
            episode("written"),
        ]
    ).splitlines()

    assert rows[2:] == [
        "| halter | arrived | 5 | 1 | 2 | 1 | 2 | 2 | $0.050 |",
        "| halter | written | 1 | 0 | 0 | 0 | 0 | 1 | $0.010 |",
    ]
    assert rows[0].count("|") == rows[1].count("|") == rows[2].count("|")
