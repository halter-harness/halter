"""Tests for asking questions with names beside search hits, with a stand-in for halter."""

import hashlib
import io
import json
import subprocess
import sys
import tarfile
from collections.abc import Iterator
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from threading import Thread
from typing import Any

import pytest
from made_up_model import MadeUpModel

from halter_harness import hit_names
from halter_harness.file_questions import NotAsked
from halter_harness.hit_names import (
    RESULTS,
    count,
    is_peak,
    main,
    read_runs,
    read_session,
    saving_range,
    spent_usd,
    upstream_of,
)

EXPERIMENT = Path(__file__).parents[2] / "experiments" / "2027-01-02-names-beside-search-hits"
SATURDAY = datetime(2027, 1, 2, 7, tzinfo=UTC)
COMMIT = "a" * 40
# Asks the model once, with the result of one search, and keeps a record as Halter does. The file
# `does` beside it says what goes wrong in the sessions whose name holds a given text.
STAND_IN = """#!{python} -IS
import json, os, sys, tomllib, urllib.request
from pathlib import Path
from threading import Thread

does = {{}}
if sys.argv[1:] == ["--version"]:
    does |= json.loads(Path(__file__).with_name("does").read_text()).get("version", {{}})
    print(f"halter 0.0.1 (commit {{does.get('commit', '{commit}')}})")
    sys.exit()
home = Path(os.environ["HALTER_HOME"])
place = home.parent
name = (place / "name").read_text()
for part, what in json.loads(Path(__file__).with_name("does").read_text()).items():
    if part in name: does |= what
with Path(__file__).with_name("started").open("a") as started: started.write(name + "\\n")
assert sys.argv[1] == "run" and sys.argv[3:5] == ["--profile", str(place / "profile.toml")]
assert sys.argv[5:] == [
    "--sandbox", "os", "--when-asked", "refuse", "--no-checkpoints",
    "--max-cost-usd", "0.5" if name.startswith("weak") else "1.0", "--max-seconds", "1200",
]
assert "PRIVATE" not in os.environ and os.environ["HALTER_MODEL_PORTS"] == ""
assert os.environ["MADE_UP_KEY"] == "the-relay-holds-the-key"
policy = tomllib.loads((home / "policy.toml").read_text())
Path(__file__).with_name("hidden").write_text(json.dumps(policy.pop("files")["hidden"]))
assert policy.pop("project") == [{{"path": os.getcwd(), "left_readable": ["code.key"]}}]
assert policy == {{
    "search": {{"enabled": False}}, "notes": {{"propose": False}}, "explore": {{"enabled": False}},
}}
hit = "code.py:2:    return 4"
assert os.listdir() == ["code.py"] and not (Path("..") / "name").exists()
assert Path("code.py").read_text() == "def limit():\\n    return 4\\n"
profile = tomllib.loads((place / "profile.toml").read_text())["model"]
call = {{"id": "one", "function": {{"name": "shell", "arguments": '{{"command": "grep"}}'}}}}
body = {{"max_tokens": 1, "messages": [
    {{"role": "user", "content": sys.argv[2]}},
    {{"role": "assistant", "tool_calls": [call]}},
    {{"role": "tool", "tool_call_id": "one", "content": does.get("hit", hit)}},
]}}
asked = urllib.request.Request(
    profile["base_url"] + "/chat/completions", json.dumps(body).encode(), method="POST",
)
with urllib.request.build_opener(urllib.request.ProxyHandler({{}})).open(asked) as answer:
    said = json.load(answer)["choices"][0]["message"]["content"]
record = home / "sessions" / "one" / "record.jsonl"
record.parent.mkdir(parents=True)

def write(kind, second, **fields):
    with record.open("a") as lines:
        at = f"2027-01-02T07:00:{{second:02}}.000Z"
        lines.write(json.dumps({{"type": kind, "ts": at, **fields}}) + "\\n")

write("session_started", 0, halter={{"commit": "{commit}", "dirty": False}})
write("tool_call_finished", 1, output=does.get("output", hit))
write("assistant_message", 2, blocks=[{{"type": "text", "text": does.get("says", said)}}])
if does.get("hangs"): sys.exit(9)
cost = does.get("cost", 0.1 if "-plain-" in name else 0.08)
if Path(__file__).with_name("started").read_text().split("\\n").count(name) > does.get("times", 9):
    del does["ends"]
write(
    "prompt_ended", 30, reason=does.get("ends", "completed"),
    session_totals={{"cost_usd": cost}}, failure={{"kind": "overloaded"}},
)
"""
RUNS = """questions = "questions.toml"
[[corrected]]
id = "one-a"
values = [["4"]]
[purses]
cash = {cash}
other = 20.0
[[models]]
name = "weak"
profile = "weak.toml"
purse = "cash"
decides = true
tries = 2
session_usd = 0.5
first = ["one-a"]
[[models]]
name = "strong"
profile = "strong.toml"
purse = "other"
decides = false
tries = 1
session_usd = 1.0
first = ["one-a"]
"""
QUESTIONS = """tries = 9
[[projects]]
name = "shop"
about = "a made-up shop"
url = "https://example.com/shop.tar.gz"
sha256 = "{sha256}"
root = "shop"
example_keys = ["code.key"]
[[questions]]
id = "one-a"
kind = "one place"
project = "shop"
text = "What is the limit?"
form = "a number"
values = [["5"]]
[[questions]]
id = "one-b"
kind = "one place"
project = "shop"
text = "What is the limit again?"
form = "a number"
values = [["4"]]
"""


@dataclass
class Setup:
    """A made-up experiment in a repository of its own, and where its sessions go."""

    folder: Path
    out: Path
    halter: Path

    def does(self, what: dict[str, dict[str, Any]]) -> None:
        """Have the stand-in do `what` in the sessions whose name holds each text."""
        self.halter.with_name("does").write_text(json.dumps(what))

    def started(self) -> list[str]:
        """The names of the sessions that were started, in order."""
        path = self.halter.with_name("started")
        return path.read_text().splitlines() if path.exists() else []

    def step(self, name: str) -> int:
        """Run a step from the command line."""
        given = ["--experiment", str(self.folder), "--halter", str(self.halter)]
        return main([name, *given, "--out", str(self.out)])

    def result(self) -> dict[str, Any]:
        """The counts of the last full run."""
        return json.loads((self.out / "results.json").read_text())


@pytest.fixture
def setup(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Iterator[Setup]:
    """The experiment, a model that answers right, and a Saturday."""
    packed = io.BytesIO()
    with tarfile.open(fileobj=packed, mode="w:gz") as archive:
        code = b"def limit():\n    return 4\n"
        member = tarfile.TarInfo("shop/code.py")
        member.size = len(code)
        archive.addfile(member, io.BytesIO(code))
    monkeypatch.setattr(hit_names, "download", lambda _: packed.getvalue())
    folder = tmp_path / "repository" / "experiment"
    folder.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", str(folder.parent)], check=True)
    (folder / "runs.toml").write_text(RUNS.format(cash=10.0))
    sha256 = hashlib.sha256(packed.getvalue()).hexdigest()
    (folder / "questions.toml").write_text(QUESTIONS.format(sha256=sha256))
    halter = tmp_path / "build" / "halter"
    halter.parent.mkdir()
    halter.write_text(STAND_IN.format(python=sys.executable, commit=COMMIT))
    halter.chmod(0o755)
    halter.with_name("does").write_text("{}")
    monkeypatch.setenv("MADE_UP_KEY", "real")
    monkeypatch.setenv("PRIVATE", "secret")
    monkeypatch.setenv("HOME", str(tmp_path / "me"))
    monkeypatch.setenv("HALTER_HOME", str(tmp_path / "me" / ".halter"))
    monkeypatch.setattr(hit_names, "_now", lambda: SATURDAY)
    with MadeUpModel(lambda _: "ANSWER: 4") as model:
        Thread(target=model.serve_forever, args=(0.01,), daemon=True).start()
        prices = "cache_read = 0.0\ncache_write = 0.0\n"
        for name in ("weak", "strong"):
            profile = model.profile(folder / f"{name}.toml")
            profile.write_text(profile.read_text() + prices)
        yield Setup(folder, tmp_path / "out", halter)
        assert model.keys <= {"Bearer real"}
        model.shutdown()


def test_the_first_run_says_what_the_full_one_will_cost(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    assert setup.step("first") == 0
    assert sorted(setup.started()) == [
        "strong-one-a-named-1",
        "strong-one-a-plain-1",
        "weak-one-a-named-1",
        "weak-one-a-plain-1",
    ]
    said = capsys.readouterr().out
    # 8 and 4 sessions at 9 cents each, of which 2 and 2 are done. 8 are left at 30 seconds each.
    assert "about: cash $0.72, other $0.36." in said
    assert "about 1 minutes" in said
    assert "weak-one-a-plain-1: right, $0.1000, 30 s" in said
    assert not (setup.out / RESULTS).exists()


def test_the_full_run_goes_on_from_the_first_and_counts(setup: Setup) -> None:
    setup.step("first")
    assert setup.step("full") == 0
    assert len(setup.started()) == len(set(setup.started())) == 12
    result = setup.result()
    assert result["passes"] and result["commit"] == COMMIT and result["lost_sessions"] == 0
    weak = result["models"]["weak"]
    assert weak["saving"] == pytest.approx(0.2)
    assert weak["right"] == {"plain": 4, "named": 4}
    assert weak["named_hits"] == {"plain": 0, "named": 4}
    strong = result["models"]["strong"]
    assert strong["right"] == {"plain": 2, "named": 2} and strong["harm"] is False
    assert setup.step("full") == 0
    assert len(setup.started()) == 12


def test_the_file_of_results_holds_the_counts_and_each_record(setup: Setup) -> None:
    setup.step("full")
    with tarfile.open(setup.out / RESULTS) as packed:
        names = packed.getnames()
    assert names[0] == "results.json" and len(names) == 1 + 12 * 3
    assert "sessions/weak-one-b-plain-2/record.jsonl" in names
    runs = (setup.folder / "runs.toml").read_bytes()
    assert setup.result()["inputs"]["runs.toml"] == hashlib.sha256(runs).hexdigest()


def test_a_command_is_kept_from_the_answers_the_keys_and_all_other_sessions(
    setup: Setup, tmp_path: Path
) -> None:
    setup.step("first")
    hidden = json.loads(setup.halter.with_name("hidden").read_text())
    top, out = tmp_path / "repository", setup.out
    always = [top, top / ".git", tmp_path / "me/.halter-keys"]
    always += [out / "notes", out / "sessions", out / "projects", tmp_path / "me/.halter"]
    assert hidden[:7] == [str(path) for path in always]
    places = {str(out / "places" / str(number)) for number in range(1, 7)}
    assert len(hidden[7:]) == 5 and set(hidden[7:]) < places


def test_every_checkout_of_the_repository_is_hidden(setup: Setup, tmp_path: Path) -> None:
    def git(*asked: str) -> None:
        who = ["-c", "user.name=Kim", "-c", "user.email=kim@example.com"]
        subprocess.run(["git", "-C", str(setup.folder.parent), *who, *asked], check=True)

    git("add", ".")
    git("commit", "-qm", "Plan")
    git("worktree", "add", "-q", str(tmp_path / "other"))
    top, setup.folder = setup.folder.parent, tmp_path / "other" / "experiment"
    setup.step("first")
    hidden = json.loads(setup.halter.with_name("hidden").read_text())
    assert hidden[:3] == [str(top), str(tmp_path / "other"), str(top / ".git")]


def test_a_session_keeps_neither_the_project_nor_the_requests(setup: Setup) -> None:
    setup.step("first")
    kept = setup.out / "sessions" / "weak-one-a-named-1"
    assert sorted(path.name for path in kept.iterdir()) == [
        "halter",
        "name",
        "named",
        "profile.toml",
        "said.txt",
        "session.json",
    ]


def test_a_lost_session_is_asked_again_and_its_cost_counts(setup: Setup) -> None:
    setup.does({"weak-one-b-plain-2": {"ends": "model_error", "times": 1}})
    assert setup.step("full") == 0
    assert setup.started().count("weak-one-b-plain-2") == 2
    assert (setup.out / "sessions" / "weak-one-b-plain-2-lost-1").is_dir()
    assert setup.result()["lost_sessions"] == 1
    assert setup.result()["spent_usd"]["cash"] == pytest.approx(0.1 * 5 + 0.08 * 4)


@pytest.mark.parametrize("output", ['12:id = "one-b"', 'values = [["4"]]\n'])
def test_a_session_that_read_the_answers_is_lost(
    setup: Setup, capsys: pytest.CaptureFixture[str], output: str
) -> None:
    setup.does({"weak-one-a-plain-1": {"output": output}})
    assert setup.step("first") == 1
    said = capsys.readouterr().out
    assert "weak-one-a-plain-1-lost-3: lost, it read the answers" in said
    assert setup.started().count("weak-one-a-plain-1") == 3
    assert "weak is missing sessions of the first run" in said


def test_a_session_that_hangs_is_killed_and_lost(
    setup: Setup, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    run, limits = subprocess.run, list[float]()

    def run_out_of_time(command: list[str], **given: Any) -> subprocess.CompletedProcess[str]:
        """Runs the command to its end, and says of one that hangs that its time ran out."""
        limit = given.pop("timeout", None)
        ran = run(command, **given)
        if ran.returncode == 9:
            limits.append(limit)
            raise subprocess.TimeoutExpired(command, limit)
        return ran

    monkeypatch.setattr(subprocess, "run", run_out_of_time)
    monkeypatch.setattr(hit_names, "_ROUNDS", 1)
    setup.does({"weak-one-a-plain-1": {"hangs": True}})
    assert setup.step("first") == 1
    assert "weak-one-a-plain-1-lost-1: lost, None, $0.5000" in capsys.readouterr().out
    assert len(limits) == 1 and limits[0] > 1200


def test_many_lost_sessions_stop_the_run(setup: Setup, capsys: pytest.CaptureFixture[str]) -> None:
    setup.does({"one-a": {"ends": "model_error"}})
    assert setup.step("first") == 1
    assert "Stopped: 8 sessions were lost" in capsys.readouterr().out
    assert 8 <= len(setup.started()) < 12


@pytest.mark.parametrize(("cash", "sessions"), [(0.49, 0), (0.57, 1)])
def test_no_session_starts_that_could_pass_the_cap(
    setup: Setup, capsys: pytest.CaptureFixture[str], cash: float, sessions: int
) -> None:
    (setup.folder / "runs.toml").write_text(RUNS.format(cash=cash))
    assert setup.step("first") == 1
    weak = [name for name in setup.started() if name.startswith("weak")]
    strong = [name for name in setup.started() if name.startswith("strong")]
    assert (len(weak), len(strong)) == (sessions, 2)
    said = capsys.readouterr().out
    assert "Stopped: one more session could take cash past its cap." in said


def test_a_session_waits_for_what_the_running_ones_may_still_cost(setup: Setup) -> None:
    # At the most two run at once, and the eight cost 72 cents in all.
    (setup.folder / "runs.toml").write_text(RUNS.format(cash=1.2))
    assert setup.step("full") == 0
    assert len(setup.started()) == 12


@pytest.mark.parametrize(
    "now", [datetime(2027, 1, 4, 3, 59, tzinfo=UTC), datetime(2027, 1, 4, 5, 41, tzinfo=UTC)]
)
def test_nothing_is_asked_that_could_run_in_peak_hours(
    setup: Setup, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch, now: datetime
) -> None:
    monkeypatch.setattr(hit_names, "_now", lambda: now)
    assert setup.step("first") == 1
    assert setup.started() == []
    assert "peak hours" in capsys.readouterr().out


@pytest.mark.parametrize(
    ("day", "hour", "peak"),
    [(4, 0, False), (4, 1, True), (4, 3, True), (4, 4, False), (4, 5, False), (4, 6, True)]
    + [(4, 9, True), (4, 10, False), (4, 11, False), (8, 7, True), (9, 7, False), (10, 7, False)],
)
def test_the_peak_is_on_weekdays_from_1_to_4_and_from_6_to_10(
    day: int, hour: int, peak: bool
) -> None:
    assert is_peak(datetime(2027, 1, day, hour, tzinfo=UTC)) is peak


def test_a_session_that_was_cut_off_with_the_program_counts_as_the_dearest(
    setup: Setup, monkeypatch: pytest.MonkeyPatch
) -> None:
    # It says nothing of this run, so it doesn't stop it.
    monkeypatch.setattr(hit_names, "_MOST_LOST", 1)
    place = setup.out / "notes" / "3"
    record = place / "halter" / "sessions" / "one" / "record.jsonl"
    record.parent.mkdir(parents=True)
    (setup.out / "places" / "3").mkdir(parents=True)
    (place / "name").write_text("weak-one-b-named-2")
    started = {"type": "session_started", "ts": "2027-01-02T07:00:00.000Z"}
    record.write_text(json.dumps(started | {"halter": {"commit": COMMIT, "dirty": False}}) + "\n")
    assert setup.step("first") == 0
    lost = setup.out / "sessions" / "weak-one-b-named-2-lost-1" / "session.json"
    kept = json.loads(lost.read_text())
    assert (kept["question"], kept["way"], kept["number"]) == ("one-b", "named", 2)
    assert kept["lost"] and kept["cost_usd"] == 0.5
    assert spent_usd(setup.out, read_runs(setup.folder))["cash"] == pytest.approx(0.68)


@pytest.mark.parametrize(
    ("does", "problem"),
    [
        ({"weak": {"hit": "no hit"}}, "no search hit of weak got a name"),
        ({"weak": {"says": "ANSWER: 7"}}, "weak has no right answer"),
        ({"weak-one-a-plain": {"cost": 0}}, "weak has a session that cost nothing"),
        ({"strong": {"cost": 6.0}}, "other would need $24.00, more than its $20.00"),
    ],
)
def test_the_full_run_waits_until_the_first_one_is_sound(
    setup: Setup,
    capsys: pytest.CaptureFixture[str],
    does: dict[str, dict[str, Any]],
    problem: str,
) -> None:
    setup.does(does)
    assert setup.step("full") == 1
    assert len(setup.started()) == 4
    assert f"The full run can't start: {problem}." in capsys.readouterr().out


def test_a_build_with_changes_or_another_one_than_before_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.does({"version": {"commit": f"{COMMIT}, dirty"}})
    assert setup.step("first") == 1 and setup.started() == []
    assert "is not a clean build of a commit" in capsys.readouterr().out
    setup.does({})
    assert setup.step("first") == 0
    setup.does({"version": {"commit": "b" * 40}})
    assert setup.step("full") == 1 and len(setup.started()) == 4
    assert "are of another build" in capsys.readouterr().out


def test_a_halter_that_cannot_be_started_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    setup.halter.unlink()
    assert setup.step("first") == 1
    assert "can't be started" in capsys.readouterr().out


def record(reason: str) -> list[dict[str, Any]]:
    """A session of two replies and two commands that ended for `reason`."""

    def line(kind: str, second: int, **fields: Any) -> dict[str, Any]:
        return {"type": kind, "ts": f"2027-01-02T07:00:{second:02}.500Z", **fields}

    def says(*blocks: tuple[str, str]) -> list[dict[str, str]]:
        return [{"type": kind, "text": text} for kind, text in blocks]

    return [
        line("session_started", 0, halter={"commit": COMMIT, "dirty": False}),
        line("assistant_message", 3, blocks=says(("text", "ANSWER: 5"))),
        line("tool_call_finished", 4, output="12345"),
        line("tool_call_finished", 5, output="678"),
        line("assistant_message", 9, blocks=says(("reasoning", "ANSWER: 6"), ("text", "So 4."))),
        line("prompt_ended", 12, reason=reason, session_totals={"cost_usd": 0.25}),
    ]


def test_a_session_is_told_from_its_record(setup: Setup) -> None:
    session = read_runs(setup.folder).sessions()[0]
    assert read_session(session, record("completed"), 7) == {
        "model": "weak",
        "question": "one-a",
        "way": session.way,
        "number": 1,
        "lost": False,
        "end": "completed",
        "reply": "So 4.",
        "cost_usd": 0.25,
        "seconds": 12.0,
        "model_calls": 2,
        "read_chars": 8,
        "named_hits": 7,
        "commit": COMMIT,
    }


def test_a_session_that_reached_its_cap_counts_and_has_no_reply(setup: Setup) -> None:
    read = read_session(read_runs(setup.folder).sessions()[0], record("cost_limit"), 0)
    assert (read["lost"], read["reply"], read["cost_usd"]) == (False, None, 0.25)


def test_a_session_with_no_record_is_lost_and_free(setup: Setup) -> None:
    read = read_session(read_runs(setup.folder).sessions()[0], [], 0)
    assert (read["lost"], read["cost_usd"], read["seconds"]) == (True, 0.0, 0.0)


def test_an_answer_corrected_later_counts_for_the_sessions_before(setup: Setup) -> None:
    runs = setup.folder / "runs.toml"
    setup.does({"weak-one-a-named": {"says": "ANSWER: four"}})
    assert setup.step("first") == 0
    runs.write_text(runs.read_text().replace('[["4"]]', '[["4", "four"]]'))
    assert setup.step("full") == 0
    assert setup.result()["models"]["weak"]["right"] == {"plain": 4, "named": 4}


def test_a_model_that_decides_nothing_may_be_wrong_in_the_first_run(setup: Setup) -> None:
    setup.does({"strong": {"says": "ANSWER: 7", "hit": "no hit"}})
    assert setup.step("first") == 0


def test_a_missing_session_is_named(setup: Setup) -> None:
    setup.step("first")
    with pytest.raises(NotAsked, match="8 sessions are missing, such as weak-one-b-plain-1"):
        count(setup.out, read_runs(setup.folder))


def test_it_refuses_a_folder_in_a_repository_and_a_missing_key(
    setup: Setup, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    setup.out = setup.folder / "out"
    assert setup.step("first") == 1
    monkeypatch.delenv("MADE_UP_KEY")
    setup.out = setup.folder.parents[1] / "out"
    assert setup.step("first") == 1
    said = capsys.readouterr().out
    assert "is in a Git repository" in said and "MADE_UP_KEY is not set" in said


def test_an_experiment_in_no_repository_is_refused(
    setup: Setup, capsys: pytest.CaptureFixture[str]
) -> None:
    (setup.folder.parent / ".git").rename(setup.folder.parent / "gone")
    assert setup.step("first") == 1 and setup.started() == []
    assert "is in no Git repository" in capsys.readouterr().out


def test_a_correction_of_no_question_is_refused(setup: Setup) -> None:
    runs = setup.folder / "runs.toml"
    runs.write_text(runs.read_text().replace('id = "one-a"', 'id = "one-z"'))
    with pytest.raises(NotAsked, match="one-z"):
        read_runs(setup.folder)


def write_sessions(
    setup: Setup, plain: list[float], named: list[float], right: dict[str, int]
) -> None:
    """Keep the sessions of a whole run that cost so much at each try, with so many right."""
    for session in read_runs(setup.folder).sessions():
        costs = plain if session.way == "plain" else named
        key = f"{session.model.name}-{session.way}"
        right[key] = right.get(key, 9) - 1
        kept = {
            "model": session.model.name,
            "question": session.question.id,
            "way": session.way,
            "lost": False,
            "reply": "ANSWER: 4" if right[key] >= 0 else None,
            "cost_usd": costs[session.number - 1],
            "commit": COMMIT,
            "seconds": 1.0,
            "model_calls": 1,
            "read_chars": 1,
            "named_hits": 1,
        }
        folder = setup.out / "sessions" / session.name
        folder.mkdir(parents=True)
        (folder / "session.json").write_text(json.dumps(kept))


@pytest.mark.parametrize(
    ("plain", "named", "right", "passes"),
    [
        ([1.0, 1.0], [0.89, 0.89], {}, True),
        ([1.0, 1.0], [0.91, 0.91], {}, False),
        # Saves a fifth in all, and the tries at one question differ far more.
        ([0.6, 1.4], [0.5, 1.1], {}, False),
        ([1.0, 1.0], [0.8, 0.8], {"weak-named": 3}, False),
        ([1.0, 1.0], [0.8, 0.8], {"weak-plain": 3, "weak-named": 3}, True),
        ([1.0, 1.0], [0.8, 0.8], {"strong-named": 0}, True),
    ],
)
def test_the_marks(
    setup: Setup, plain: list[float], named: list[float], right: dict[str, int], passes: bool
) -> None:
    write_sessions(setup, plain, named, right)
    assert count(setup.out, read_runs(setup.folder))["passes"] is passes


@pytest.mark.parametrize(("named_right", "harm"), [(1, True), (2, True), (3, False)])
def test_four_right_answers_fewer_are_harm(
    setup: Setup, named_right: int, harm: bool, monkeypatch: pytest.MonkeyPatch
) -> None:
    runs = (setup.folder / "runs.toml").read_text().replace("tries = 1", "tries = 3")
    (setup.folder / "runs.toml").write_text(runs)
    write_sessions(setup, [1.0] * 3, [1.0] * 3, {"strong-named": named_right})
    assert count(setup.out, read_runs(setup.folder))["models"]["strong"]["harm"] is harm


@pytest.mark.parametrize(("tries", "passes"), [(9, False), (10, True)])
def test_one_wrong_answer_more_is_forgiven_in_twenty_and_not_in_eighteen(
    setup: Setup, tries: int, passes: bool
) -> None:
    runs = (setup.folder / "runs.toml").read_text().replace("tries = 2", f"tries = {tries}")
    (setup.folder / "runs.toml").write_text(runs)
    right = {"weak-plain": 2 * tries, "weak-named": 2 * tries - 1}
    write_sessions(setup, [1.0] * tries, [0.8] * tries, right)
    assert count(setup.out, read_runs(setup.folder))["passes"] is passes


def test_right_answers_are_compared_in_points_of_a_hundred(setup: Setup) -> None:
    runs = (setup.folder / "runs.toml").read_text().replace("tries = 2", "tries = 3")
    (setup.folder / "runs.toml").write_text(runs)
    write_sessions(setup, [1.0] * 3, [1.0] * 3, {"weak-named": 5})
    weak = count(setup.out, read_runs(setup.folder))["models"]["weak"]
    assert weak["right_points_more"] == pytest.approx(-100 / 6)


def test_the_range_of_a_saving() -> None:
    costs = {("a", "plain"): [1.0, 3.0], ("b", "plain"): [2.0, 2.0]}
    costs |= {("a", "named"): [1.0, 2.0], ("b", "named"): [1.0, 2.0]}
    kept = [
        {"question": question, "way": way, "cost_usd": cost}
        for (question, way), all_of in costs.items()
        for cost in all_of
    ]
    # The sums are 8 and 6. Their variances are 2 * 2 + 2 * 0 and 2 * 0.5 + 2 * 0.5.
    error = 0.75 * (4 / 64 + 2 / 36) ** 0.5
    assert saving_range(kept) == pytest.approx((0.25 - 1.96 * error, 0.25 + 1.96 * error))


def test_the_plan_asks_520_sessions_with_two_answers_put_right() -> None:
    runs = read_runs(EXPERIMENT)
    sessions = runs.sessions()
    assert len(sessions) == len({one.name for one in sessions}) == 520
    assert len(runs.first()) == 18
    questions = {question.id: question for question in runs.questions}
    exclusive = "check; forget; key passwd; migrate; prune; recover; repair index"
    assert questions["restic-11-exclusive-locks"].is_right(f"ANSWER: {exclusive}")
    assert not questions["restic-11-exclusive-locks"].is_right(f"ANSWER: {exclusive}; tag")
    for hints in ("false", "undefined"):
        reply = f"ANSWER: 10000; Infinity; natural; flag; {hints}; false"
        assert questions["webpack-20-mode-none"].is_right(reply)


def test_the_ways_take_turns_at_being_first() -> None:
    first = [one.way for one in read_runs(EXPERIMENT).sessions()][::2]
    assert first.count("plain") == 20 * 3 + 20 * 2 + 20 * 2 and first.count("named") == 120


def test_each_host_gets_its_key_the_way_it_reads_it() -> None:
    prices = dict.fromkeys(("input", "output", "cache_read", "cache_write"), 1.0)

    def headers(provider: str) -> dict[str, str]:
        model = {"provider": provider, "base_url": "https://example.com"}
        profile = {"model": model, "price_usd_per_million_tokens": prices}
        return upstream_of(profile, "real").key_headers

    assert headers("openai-compatible") == {"Authorization": "Bearer real"}
    assert headers("anthropic") == {"x-api-key": "real"}
