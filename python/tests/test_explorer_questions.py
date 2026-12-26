"""Tests for asking questions with the explorer and without it, with a stand-in for halter."""

import hashlib
import http.client
import io
import json
import shutil
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path
from typing import Any

import pytest

from halter_harness import explorer_questions, rule_session
from halter_harness.explorer_questions import (
    NotAsked,
    Project,
    main,
    read_questions,
    unpack,
)
from halter_harness.plain_call import CallFailed, NoCost, PlainModel

EXPERIMENT = (
    Path(__file__).parents[2] / "experiments" / "2026-12-26-twenty-questions-with-an-explorer"
)
DOWNLOAD = explorer_questions.download
# Takes one pasted message from its terminal and keeps a record as Halter does. The file `does`
# beside it says what goes wrong, by the way of asking.
STAND_IN = """#!{python} -IS
import json, os, sys, tomllib, tty
from pathlib import Path

does = json.loads(Path(__file__).with_name("does").read_text())
experiment = Path(sys.argv[2]).parent
assert sys.argv[3:] == [
    "--sandbox", "os", "--when-asked", "refuse", "--no-checkpoints",
    "--max-cost-usd", "0.5", "--max-seconds", "1200",
]
assert os.environ["EXAMPLE_API_KEY"] == "made-up" and "PRIVATE" not in os.environ
home = Path(os.environ["HALTER_HOME"])
policy = tomllib.loads((home / "policy.toml").read_text())
out = home.parents[2]
others = [str(path) for path in sorted(home.parents[1].iterdir()) if path != home.parent]
assert len(others) >= 7
assert policy.pop("files")["hidden"] == [
    str(experiment), does["own_home"], str(out / "with-no-files.jsonl"), str(out / "projects"),
    *others,
]
assert policy.pop("project") == [{{"path": os.getcwd(), "left_readable": ["code.key"]}}]
has_explorer = policy.pop("explore")["enabled"]
assert policy == {{"search": {{"enabled": False}}, "notes": {{"propose": False}}}}
assert Path("code.py").read_text() == "limit = 4"
way = "with" if has_explorer else "without"
tty.setraw(0)
print("\\x1b[?2004h", end="", flush=True)
typed = b""
while not typed.endswith(b"\\r"): typed += os.read(0, 1)
asked = typed.decode()
number = 1 if "the first" in asked else 2
record = home / "sessions" / "one" / "record.jsonl"
record.parent.mkdir(parents=True)

def write(kind, second=0, **fields):
    with record.open("a") as lines:
        at = f"2026-12-26T07:00:{{second:02}}.000Z"
        lines.write(json.dumps({{"type": kind, "ts": at, **fields}}) + "\\n")

write("session_started", halter={{"commit": does["commit"], "dirty": does["dirty"]}})
write("prompt_started", 1, text=asked)
if has_explorer and not os.getcwd().endswith("one-with-explorer-1/work"):
    write("helper_started", helper=1)
    write("helper_ended", helper=1, reason=does.get("explorer_ends", "completed"))
if does.get("asks_about_a_host"):
    write("tool_call_started", call_id="1")
    write("approval_requested", call_id="1", question={{"kind": "hosts", "hosts": ["x.example"]}})
    # Halter takes no key for a question that it has just shown.
    while os.read(0, 1) != b"n": pass
    while os.read(0, 1) != b"n": pass
    write("approval_decided", call_id="1", decision="refused")
length = does["reads"][way]
write("tool_call_finished", output="x" * length)
right = "4" if number == 1 else "b; a"
says = "ANSWER: " + ("no idea" if does.get("wrong") == [way, number] else right)
write("assistant_message", blocks=[{{"type": "text", "text": "ANSWER: not yet"}}])
thought = {{"type": "reasoning", "text": "ANSWER: a thought"}}
write("assistant_message", blocks=[{{"type": "text", "text": says}}, thought])
reason = does.get("ends", {{}}).get(way, "completed")
if reason != "killed":
    write("prompt_ended", 4, reason=reason, session_totals={{"cost_usd": 0.25}})
while reason != "killed" and (key := os.read(0, 1)) != b"\\x04":
    if key != b"\\x03": write("stray_key")
"""
QUESTIONS = """
tries = 2
[[projects]]
name = "made"
about = "a made-up project"
url = "https://example.com/made.zip"
sha256 = "{sha256}"
root = "made-1.0"
example_keys = ["code.key"]
[[questions]]
id = "one"
kind = "one place"
project = "made"
text = "What is the first limit?"
form = "a number"
values = [["4"]]
[[questions]]
id = "two"
kind = "every place"
project = "made"
text = "Which are the others?"
form = "names"
items = ["a", "b"]
"""


def zipped(files: dict[str, str]) -> bytes:
    held = io.BytesIO()
    with zipfile.ZipFile(held, "w") as archive:
        for name, text in files.items():
            archive.writestr(name, text)
    return held.getvalue()


def tarred(files: dict[str, bytes]) -> bytes:
    held = io.BytesIO()
    with tarfile.open(fileobj=held, mode="w:gz") as archive:
        for name, data in files.items():
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            archive.addfile(entry, io.BytesIO(data))
    return held.getvalue()


def project_of(archive: bytes, **more: Any) -> Project:
    given = {"root": "made-1.0", **more}
    digest = hashlib.sha256(archive).hexdigest()
    return Project("made", "made up", "https://example.com/made", digest, **given)


class Bench:
    """An experiment with two questions, a stand-in for halter and a folder for the sessions."""

    def __init__(self, folder: Path) -> None:
        self.experiment, self.out = folder / "experiment", folder / "out"
        self.own_home = str(folder / "own")
        self.archive = zipped({"made-1.0/code.py": "limit = 4"})
        self.experiment.mkdir()
        digest = hashlib.sha256(self.archive).hexdigest()
        (self.experiment / "questions.toml").write_text(QUESTIONS.format(sha256=digest))
        (self.experiment / "plan.toml").write_text("cost_cap_usd = 9.0\n")
        (self.experiment / "deepseek-flash.toml").write_text(
            '[model]\nprovider = "openai-compatible"\nid = "example"\nbase_url = "http://x"\n'
            'api_key_env = "EXAMPLE_API_KEY"\n[price_usd_per_million_tokens]\ninput = 1\noutput = 1'
        )
        self.halter = folder / "halter"
        self.halter.write_text(STAND_IN.format(python=sys.executable))
        self.halter.chmod(0o755)
        self.downloads = 0
        self.plain: list[str] = []
        self.plain_fails: Exception | None = None
        self.does()

    def does(self, **wrong: object) -> None:
        """What goes wrong from here on."""
        told = {
            "own_home": self.own_home,
            "commit": "a" * 40,
            "dirty": False,
            "reads": {"with": 49, "without": 100},
        }
        self.halter.with_name("does").write_text(json.dumps({**told, **wrong}))

    def download(self, project: Project) -> bytes:
        self.downloads += 1
        return self.archive

    def plain_call(self, model: PlainModel, text: str) -> tuple[str, float]:
        """A reply that knows the first question's answer and not the second's."""
        self.plain.append(text)
        if self.plain_fails is not None:
            raise self.plain_fails
        return "ANSWER: 4", 0.01

    def step(self, name: str) -> int:
        given = ["--experiment", str(self.experiment), "--out", str(self.out)]
        return main([name, *given, "--halter", str(self.halter)])


@pytest.fixture
def bench(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Bench:
    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up")
    monkeypatch.setenv("PRIVATE", "made-up")
    monkeypatch.setenv("HALTER_HOME", str(tmp_path / "own"))
    monkeypatch.setattr(rule_session, "_LOOK_AGAIN_SECONDS", 0.01)
    made = Bench(tmp_path)
    monkeypatch.setattr(explorer_questions, "download", made.download)
    monkeypatch.setattr(explorer_questions, "plain_call", made.plain_call)
    return made


def counted(bench: Bench, capsys: pytest.CaptureFixture[str]) -> dict[str, Any]:
    capsys.readouterr()
    assert bench.step("count") == 0
    return json.loads(capsys.readouterr().out)


def test_every_question_is_asked_both_ways_and_with_no_files(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("run") == 0
    result = counted(bench, capsys)

    assert result["passes"]
    assert result["build"] == "a" * 40
    assert result["right_with_no_files"] == ["one"]
    assert result["cost_usd"] == pytest.approx(8 * 0.25 + 2 * 0.01)
    with_it, without = result["with-explorer"], result["without"]
    assert (with_it["right"], with_it["sessions"]) == (4, 4)
    assert with_it["right_by_question"] == {"one": 2, "two": 2}
    assert (with_it["read_chars"], without["read_chars"]) == (4 * 49, 4 * 100)
    assert (with_it["explorers"], without["explorers"]) == (3, 0)
    assert with_it["sessions_that_asked_an_explorer"] == 3
    assert with_it["explorers_cut_off"] == 0
    assert (with_it["cost_usd"], with_it["seconds"]) == (1.0, 12.0)
    asked = [line for line in bench.plain[0].splitlines() if line]
    assert asked[1] == "This is about a made-up project. What is the first limit?"
    assert "ANSWER: and holds a number." in asked[2]
    assert not list(bench.out.glob("sessions/*/work"))
    records = [path.read_text() for path in bench.out.glob("sessions/*/halter/sessions/*/*.jsonl")]
    assert len(records) == 8
    assert not [record for record in records if "stray_key" in record]


@pytest.mark.parametrize(
    ("wrong", "passes"),
    [
        ({"reads": {"with": 50, "without": 100}}, False),
        ({"reads": {"with": 60, "without": 100}}, False),
        ({"wrong": ["with", 1]}, False),
        ({"wrong": ["without", 1]}, True),
        ({"ends": {"with": "cost_cap"}}, False),
    ],
)
def test_the_explorer_passes_only_with_as_many_right_and_less_than_half_the_reading(
    bench: Bench, capsys: pytest.CaptureFixture[str], wrong: dict[str, object], passes: bool
) -> None:
    bench.does(**wrong)
    assert bench.step("run") == 0

    assert counted(bench, capsys)["passes"] is passes


def test_the_right_answers_are_counted_for_each_question(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(wrong=["without", 1])
    assert bench.step("run") == 0

    assert counted(bench, capsys)["without"]["right_by_question"] == {"one": 0, "two": 2}


def test_a_question_about_a_host_is_refused_and_the_session_goes_on(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(asks_about_a_host=True)
    assert bench.step("run") == 0

    assert counted(bench, capsys)["with-explorer"]["right"] == 4


def test_an_explorer_that_did_not_end_by_itself_is_counted(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(explorer_ends="turn_cap")
    assert bench.step("run") == 0

    assert counted(bench, capsys)["with-explorer"]["explorers_cut_off"] == 3


@pytest.mark.parametrize("end", ["time_cap", "cancelled", "killed"])
def test_a_lost_session_is_kept_and_asked_again(
    bench: Bench, capsys: pytest.CaptureFixture[str], end: str
) -> None:
    bench.does(ends={"with": end})
    assert bench.step("run") == 1
    said = capsys.readouterr().out
    assert "still missing: one-with-explorer-1, two-with-explorer-1, one-with-explorer-2" in said
    assert bench.step("count") == 1
    assert "one-with-explorer-1 is missing" in capsys.readouterr().out
    assert bench.step("run") == 1

    bench.does()
    assert bench.step("run") == 0

    assert counted(bench, capsys)["with-explorer"]["right"] == 4
    for lost in (1, 2):
        folder = bench.out / "sessions" / f"one-with-explorer-1-lost-{lost}"
        assert (folder / "screen.log").exists()
    assert (bench.downloads, len(bench.plain)) == (1, 2)
    # A session whose record can't say what it cost counts as the most it could.
    each = 0.5 if end == "killed" else 0.25
    result = counted(bench, capsys)
    assert result["cost_usd"] == pytest.approx(8 * 0.25 + 8 * each + 0.02)


@pytest.mark.parametrize("end", ["time_cap", "model_error"])
def test_a_session_with_a_lost_explorer_is_asked_again(
    bench: Bench, capsys: pytest.CaptureFixture[str], end: str
) -> None:
    bench.does(explorer_ends=end)

    assert bench.step("run") == 1

    missing = "two-with-explorer-1, one-with-explorer-2, two-with-explorer-2"
    assert f"still missing: {missing}" in capsys.readouterr().out


@pytest.mark.parametrize("cap_usd", [0.01, 0.005])
def test_nothing_more_is_asked_once_the_cap_is_reached(
    bench: Bench, capsys: pytest.CaptureFixture[str], cap_usd: float
) -> None:
    (bench.experiment / "plan.toml").write_text(f"cost_cap_usd = {cap_usd}\n")

    assert bench.step("run") == 1

    assert len(bench.plain) == 1
    said = capsys.readouterr().out
    assert "still missing: two-with-no-files, one-with-explorer-1" in said
    assert not list(bench.out.glob("sessions/*/halter"))


@pytest.mark.parametrize(
    ("fails", "cost_usd"), [(CallFailed("made up", 0.01), 0.01), (NoCost("made up"), 0.5)]
)
def test_a_question_with_no_files_that_got_no_reply_is_asked_again(
    bench: Bench, capsys: pytest.CaptureFixture[str], fails: Exception, cost_usd: float
) -> None:
    bench.plain_fails = fails
    assert bench.step("run") == 1
    assert "still missing: one-with-no-files, two-with-no-files" in capsys.readouterr().out
    bench.plain_fails = None
    assert bench.step("run") == 0

    result = counted(bench, capsys)
    assert result["right_with_no_files"] == ["one"]
    assert result["cost_usd"] == pytest.approx(8 * 0.25 + 2 * 0.01 + 2 * cost_usd)


def test_a_reply_whose_line_was_cut_off_is_asked_for_again(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("run") == 0
    kept = bench.out / "with-no-files.jsonl"
    whole = kept.read_text()
    kept.write_text(whole[:-5])
    assert counted(bench, capsys)["cost_usd"] == pytest.approx(8 * 0.25 + 0.01)

    assert bench.step("run") == 0

    assert kept.read_text() == whole
    assert len(bench.plain) == 3


def test_sessions_of_a_build_with_changes_are_not_counted(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(dirty=True)
    assert bench.step("run") == 0
    assert bench.step("count") == 1
    assert "not of one clean build" in capsys.readouterr().out


def test_sessions_of_two_builds_are_not_counted(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("run") == 0
    shutil.rmtree(bench.out / "sessions" / "one-without-1")
    bench.does(commit="b" * 40)
    assert bench.step("run") == 0
    assert bench.step("count") == 1
    assert "not of one clean build" in capsys.readouterr().out


def test_a_run_names_the_halter_that_it_needs(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    given = ["--experiment", str(bench.experiment), "--out", str(bench.out)]
    with pytest.raises(SystemExit):
        main(["run", *given])
    assert "run needs --halter" in capsys.readouterr().err
    # Counting needs none, and finds nothing yet.
    assert main(["count", *given]) == 1


def test_nothing_runs_in_a_repository_or_without_the_key(
    bench: Bench, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.delenv("EXAMPLE_API_KEY")
    assert bench.step("run") == 1
    assert "EXAMPLE_API_KEY is not set" in capsys.readouterr().out
    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up")
    (bench.out.parent / ".git").mkdir()
    assert bench.step("run") == 1
    assert "is in a Git repository" in capsys.readouterr().out
    assert bench.downloads == 0


def test_a_download_that_is_cut_off_is_told_in_one_line(
    bench: Bench, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    def cut_off(*args: object, **named: object) -> None:
        raise http.client.IncompleteRead(b"made up")

    monkeypatch.setattr(explorer_questions, "download", DOWNLOAD)
    monkeypatch.setattr(urllib.request, "urlopen", cut_off)

    assert bench.step("run") == 1

    assert "https://example.com/made.zip: IncompleteRead" in capsys.readouterr().out


def test_an_archive_inside_an_archive_is_unpacked(tmp_path: Path) -> None:
    inner = tarred({"lib/code.rb": b"puts 1"})
    archive = tarred({"data.tar.gz": inner, "metadata.gz": b"made up"})

    unpack(project_of(archive, inner="data.tar.gz", root="."), archive, tmp_path / "made")

    assert (tmp_path / "made" / "lib" / "code.rb").read_text() == "puts 1"
    assert [path.name for path in tmp_path.iterdir()] == ["made"]


def test_an_archive_that_is_not_the_named_one_is_refused(tmp_path: Path) -> None:
    named = project_of(tarred({"made-1.0/code.rb": b"puts 1"}))
    other = tarred({"made-1.0/code.rb": b"puts 2"})

    with pytest.raises(NotAsked, match="not the archive that the plan names"):
        unpack(named, other, tmp_path / "made")

    assert not list(tmp_path.iterdir())


def test_each_question_takes_its_own_answer_and_no_other() -> None:
    projects, questions = read_questions(EXPERIMENT)
    answers = {
        one.id: "ANSWER: "
        + "; ".join(
            one.items or [ways[0].replace("[", "").replace("]", "") for ways in one.values or []]
        )
        for one in questions
    }
    assert len(answers) == 20
    assert {one.project for one in questions} == set(projects)
    for one in questions:
        assert [id for id, answer in answers.items() if one.is_right(answer)] == [one.id]
