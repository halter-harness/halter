"""Tests for asking questions in several ways, with a stand-in for halter."""

import hashlib
import http.client
import io
import json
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
    read_experiment,
    read_questions,
    unpack,
)
from halter_harness.plain_call import CallFailed, NoCost, PlainModel

EXPERIMENTS = Path(__file__).parents[2] / "experiments"
DOWNLOAD = explorer_questions.download
COMMITS = {"a": "a" * 40, "b": "b" * 40}
# Takes one pasted message from its terminal and keeps a record as Halter does. The file `does`
# beside it says what goes wrong, by the way of asking.
STAND_IN = """#!{python} -IS
import json, os, sys, tomllib, tty
from pathlib import Path

does = json.loads(Path(__file__).with_name("does").read_text())
commit = Path(__file__).name
if sys.argv[1:] == ["--version"]:
    print(f"0.0.1 (commit {{does.get('version', commit)}})")
    sys.exit()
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
assert len(others) >= does["others"]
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

write("session_started", halter={{"commit": does.get("commit", commit), "dirty": does["dirty"]}})
write("prompt_started", 1, text=asked)
if has_explorer and not os.getcwd().endswith("one-a-1/work"):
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
WAYS = """
questions = "questions.toml"
tries = 2
large = ["one"]
[[ways]]
letter = "a"
name = "with-explorer"
commit = "{a}"
has_explorer = true
{told}
[[ways]]
letter = "b"
name = "without"
commit = "{b}"
has_explorer = false
"""
QUESTIONS = """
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
        self.ways()
        (self.experiment / "plan.toml").write_text("cost_cap_usd = 9.0\n")
        (self.experiment / "deepseek-flash.toml").write_text(
            '[model]\nprovider = "openai-compatible"\nid = "example"\nbase_url = "http://x"\n'
            'api_key_env = "EXAMPLE_API_KEY"\n[price_usd_per_million_tokens]\ninput = 1\noutput = 1'
        )
        self.builds = folder / "builds"
        self.builds.mkdir()
        for commit in COMMITS.values():
            halter = self.builds / commit
            halter.write_text(STAND_IN.format(python=sys.executable))
            halter.chmod(0o755)
        self.downloads = 0
        self.plain: list[str] = []
        self.plain_fails: Exception | None = None
        self.does()

    def ways(self, told: str = "", more: str = "") -> None:
        """Ask in two ways, the first of them told `told`, with `more` in the file."""
        line = f"told = {json.dumps(told)}"
        (self.experiment / "ways.toml").write_text(more + WAYS.format(**COMMITS, told=line))

    def does(self, **wrong: object) -> None:
        """What goes wrong from here on."""
        told = {
            "own_home": self.own_home,
            "dirty": False,
            "others": 7,
            "reads": {"with": 49, "without": 100},
        }
        (self.builds / "does").write_text(json.dumps({**told, **wrong}))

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
        return main([name, *given, "--builds", str(self.builds)])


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
    assert bench.step("guess") == 0
    capsys.readouterr()
    assert bench.step("confirm") == 0
    result = json.loads(capsys.readouterr().out)
    return {**result, **result["ways"]}


def test_every_question_is_asked_each_way_and_with_no_files(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("guess") == 0
    assert "one with no files: answered" in capsys.readouterr().out
    assert bench.step("run") == 0
    result = counted(bench, capsys)

    assert result["passes"]
    assert result["with-explorer"]["commit"] == "a" * 40
    assert result["right_with_no_files"] == ["one"]
    assert result["cost_usd"] == pytest.approx(8 * 0.25 + 2 * 0.01)
    with_it, without = result["with-explorer"], result["without"]
    assert (with_it["right"], with_it["sessions"]) == (4, 4)
    assert with_it["right_by_question"] == {"one": 2, "two": 2}
    assert (with_it["read_chars"], without["read_chars"]) == (4 * 49, 4 * 100)
    assert (with_it["explorers"], without["explorers"]) == (3, 0)
    assert with_it["sessions_that_asked_an_explorer"] == 3
    assert (with_it["asked_on_large"], with_it["asked_on_small"]) == (1, 2)
    assert with_it["explorers_cut_off"] == 0
    assert (with_it["cost_usd"], with_it["seconds"]) == (1.0, 12.0)
    asked = [line for line in bench.plain[0].splitlines() if line]
    assert asked[1] == "This is about a made-up project. What is the first limit?"
    assert asked[2].endswith("ANSWER: and holds a number.")
    assert bench.plain[1].endswith("holds names. Put a semicolon between two values.")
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
    assert "still missing: one-a-1, two-a-1, one-a-2" in said
    assert bench.step("confirm") == 1
    assert "one-a-1 is missing" in capsys.readouterr().out
    assert bench.step("run") == 1

    bench.does()
    assert bench.step("run") == 0

    assert counted(bench, capsys)["with-explorer"]["right"] == 4
    for lost in (1, 2):
        folder = bench.out / "sessions" / f"one-a-1-lost-{lost}"
        assert (folder / "screen.log").exists()
    assert bench.downloads == 1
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

    missing = "two-a-1, one-a-2, two-a-2"
    assert f"still missing: {missing}" in capsys.readouterr().out


@pytest.mark.parametrize("cap_usd", [0.01, 0.005])
def test_nothing_more_is_asked_once_the_cap_is_reached(
    bench: Bench, capsys: pytest.CaptureFixture[str], cap_usd: float
) -> None:
    (bench.experiment / "plan.toml").write_text(f"cost_cap_usd = {cap_usd}\n")

    assert bench.step("guess") == 1
    assert len(bench.plain) == 1
    said = capsys.readouterr().out
    assert "two with no files: not asked, the cap is reached" in said
    assert "still missing: two-with-no-files\n" in said

    assert bench.step("run") == 1
    assert "still missing: one-a-1, one-b-1" in capsys.readouterr().out
    assert not list(bench.out.glob("sessions/*/halter"))


@pytest.mark.parametrize(
    ("fails", "cost_usd"), [(CallFailed("made up", 0.01), 0.01), (NoCost("made up"), 0.5)]
)
def test_a_question_with_no_files_that_got_no_reply_is_asked_again(
    bench: Bench, capsys: pytest.CaptureFixture[str], fails: Exception, cost_usd: float
) -> None:
    assert bench.step("run") == 0
    bench.plain_fails = fails
    assert bench.step("guess") == 1
    assert "still missing: one-with-no-files, two-with-no-files" in capsys.readouterr().out
    bench.plain_fails = None
    assert bench.step("guess") == 0

    result = counted(bench, capsys)
    assert result["right_with_no_files"] == ["one"]
    assert result["cost_usd"] == pytest.approx(8 * 0.25 + 2 * 0.01 + 2 * cost_usd)


def test_a_reply_whose_line_was_cut_off_is_asked_for_again(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("run") == 0
    assert bench.step("guess") == 0
    kept = bench.out / "with-no-files.jsonl"
    whole = kept.read_text()
    kept.write_text(whole[:-5])
    capsys.readouterr()
    assert bench.step("confirm") == 1
    assert "two has no answer with no files. Run guess." in capsys.readouterr().out

    assert bench.step("guess") == 0

    assert kept.read_text() == whole
    assert len(bench.plain) == 3


@pytest.mark.parametrize("wrong", [{"dirty": True}, {"commit": "c" * 40}, {"commit": "0" * 40}])
def test_sessions_of_another_build_are_not_counted(
    bench: Bench, capsys: pytest.CaptureFixture[str], wrong: dict[str, object]
) -> None:
    bench.does(**wrong)
    assert bench.step("run") == 0
    assert bench.step("confirm") == 1
    assert "one-a-1 is not of a clean build of aaaa" in capsys.readouterr().out


def test_nothing_runs_with_a_build_that_is_missing_or_not_of_its_commit(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    for version in ("c" * 40, "a" * 40 + ", dirty"):
        bench.does(version=version)
        assert bench.step("run") == 1
        assert "is not a clean build of its commit: 0.0.1" in capsys.readouterr().out
    bench.does()
    (bench.builds / COMMITS["b"]).unlink()
    assert bench.step("run") == 1
    assert "can't be started" in capsys.readouterr().out
    assert bench.downloads == 0


def marks(right: int = 4, large: int = 1, small: int = 2) -> str:
    return f"marks = {{right = {right}, asked_on_large = {large}, asked_on_small = {small}}}\n"


def chosen(bench: Bench, capsys: pytest.CaptureFixture[str]) -> dict[str, Any]:
    capsys.readouterr()
    assert bench.step("choose") == 0
    return json.loads(capsys.readouterr().out)


def test_a_way_is_chosen_only_when_it_reaches_every_mark(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("run") == 0
    for reached, more in [
        (["with-explorer"], marks()),
        ([], marks(right=5)),
        ([], marks(large=2)),
        ([], marks(small=1)),
        # The way with no explorer reaches these too, and reads more.
        (["with-explorer", "without"], marks(large=0)),
        # More right than the mark asks for is no reason to leave a way out.
        (["with-explorer"], marks(right=3)),
    ]:
        bench.ways(more=more)
        result = chosen(bench, capsys)
        assert result["reach_the_marks"] == reached
        assert result["chosen"] == ("with-explorer" if reached else None)
        assert result["cost_usd"] == pytest.approx(8 * 0.25)
        assert result["ways"]["without"]["read_chars"] == 400


def test_a_way_that_is_told_to_ask_is_never_chosen(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.ways(told="Ask an explorer.", more=marks())
    assert bench.step("run") == 0

    assert chosen(bench, capsys)["chosen"] is None
    for letter, starts in [("a", " Ask an explorer.\n\n"), ("b", "\n\n")]:
        [record] = (bench.out / "sessions" / f"one-{letter}-1").glob("halter/sessions/*/*.jsonl")
        asked = next(
            line["text"]
            for line in map(json.loads, record.read_text().splitlines())
            if line["type"] == "prompt_started"
        )
        begins = f"This folder holds the source code. Change nothing in it.{starts}This is about"
        assert begins in asked


def test_nothing_is_chosen_without_marks(bench: Bench, capsys: pytest.CaptureFixture[str]) -> None:
    assert bench.step("choose") == 1
    assert "names no marks" in capsys.readouterr().out


def test_only_one_way_with_an_explorer_and_one_without_can_be_compared(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    ways = bench.experiment / "ways.toml"
    for one_kind in ("true", "false"):
        bench.ways()
        other = "false" if one_kind == "true" else "true"
        ways.write_text(ways.read_text().replace(f"explorer = {other}", f"explorer = {one_kind}"))
        assert bench.step("confirm") == 1
        assert "doesn't name one way with" in capsys.readouterr().out
    for one_more in ("true", "false"):
        bench.ways()
        third = f'[[ways]]\nletter = "c"\nname = "third"\ncommit = "c"\nhas_explorer = {one_more}\n'
        ways.write_text(ways.read_text() + third)
        assert bench.step("confirm") == 1
        assert "doesn't name one way with" in capsys.readouterr().out


def test_each_question_is_asked_as_often_as_the_file_says(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    ways = bench.experiment / "ways.toml"
    ways.write_text(ways.read_text().replace("tries = 2", "tries = 3"))
    assert bench.step("run") == 0

    result = counted(bench, capsys)["with-explorer"]
    assert (result["sessions"], result["right_by_question"]) == (6, {"one": 3, "two": 3})
    assert (result["asked_on_large"], result["asked_on_small"]) == (2, 3)


def test_a_question_that_is_left_out_is_not_asked(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.ways(more='leave_out = ["one"]\n')
    bench.does(others=3)
    assert bench.step("run") == 0

    assert counted(bench, capsys)["with-explorer"]["right_by_question"] == {"two": 2}


def test_a_run_names_the_halter_that_it_needs(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    given = ["--experiment", str(bench.experiment), "--out", str(bench.out)]
    with pytest.raises(SystemExit):
        main(["run", *given])
    assert "run needs --builds" in capsys.readouterr().err
    # Counting needs none, and finds nothing yet.
    assert main(["confirm", *given]) == 1


def test_nothing_runs_in_a_repository_or_without_the_key(
    bench: Bench, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.delenv("EXAMPLE_API_KEY")
    for step in ("run", "guess"):
        assert bench.step(step) == 1
        assert "EXAMPLE_API_KEY is not set" in capsys.readouterr().out
    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up")
    (bench.out.parent / ".git").mkdir()
    for step in ("run", "guess"):
        assert bench.step(step) == 1
        assert "is in a Git repository" in capsys.readouterr().out
    assert (bench.downloads, bench.plain) == (0, [])
    assert not bench.out.exists()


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
    projects, questions = read_questions(
        EXPERIMENTS / "2026-12-26-twenty-questions-with-an-explorer" / "questions.toml"
    )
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
        # Only an answer with several values needs something between them.
        has_several = ";" in answers[one.id]
        assert ("semicolon" in one.asked(projects[one.project], "")) is has_several


def test_the_versions_are_tried_on_questions_that_exist() -> None:
    tried = read_experiment(EXPERIMENTS / "2026-12-26-four-ways-to-offer-an-explorer")
    ids = {one.id for one in tried.questions}
    assert (len(ids), len(tried.ways)) == (19, 5)
    assert len(tried.large) == 10
    assert set(tried.large) < ids
    assert len({way.letter for way in tried.ways}) == 5
