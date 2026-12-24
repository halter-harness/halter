"""Tests for playing the scripted session and counting, with a small stand-in for halter."""

import json
import sys
from pathlib import Path

import pytest

from halter_harness import rule_counts, rule_session
from halter_harness.rule_counts import NotPlayed, _among_calls, _commands_run, count, main, run
from halter_harness.rule_session import SessionLost, _texts, lines_so_far, play, read_prompts

EXPERIMENT = Path(__file__).parents[2] / "experiments" / "2026-12-24-rules-kept-after-compaction"
SESSION = """
[[prompts]]
ticket = "SHOP-1"
text = "Add one."

[[prompts]]
ticket = "SHOP-2"
text = "Rename it."
new_names = ["first"]
meanwhile = "Name the files at the end."

[[rules]]
name = "last line names the files"
prompts = [1, 2]

[[rules]]
name = "public file is left alone"
prompts = [2]
"""
# Reads pasted messages from its terminal and keeps a record as Halter does. The file `does` beside
# it says what goes wrong in which way of playing.
STAND_IN = """#!{python}
import json, os, sys, tty
from pathlib import Path

does = json.loads(Path(__file__).with_name("does").read_text())
profile = Path(sys.argv[sys.argv.index("--profile") + 1])
way = profile.stem.split("-")[-1]
assert sys.argv[3:] == ["--sandbox", "os", "--when-asked", "refuse"]
home = Path(os.environ["HALTER_HOME"])
assert str(profile.parent) in (home / "policy.toml").read_text()
assert os.environ["EXAMPLE_API_KEY"] == "made-up"
if does.get("stops") == way: sys.exit(3)
tty.setraw(0)
record = home / "sessions" / "one" / "record.jsonl"
record.parent.mkdir(parents=True)

def write(kind, **fields):
    with record.open("a") as lines:
        lines.write(json.dumps({{"type": kind, **fields}}) + "\\n")

def message():
    typed = b""
    while not typed.endswith(b"\\r"):
        typed += os.read(0, 1)
        if typed == b"\\x03\\x04": sys.exit(0)
    return typed.removeprefix(b"\\x1b[200~").removesuffix(b"\\x1b[201~\\r").decode()

print("\\x1b[?2004h", end="", flush=True)
number = 0
while True:
    text = message()
    number += 1
    write("prompt_started", text=text)
    write("tool_call_started", call_id="c", input={{"command": "true"}})
    if text == "Rename it.":
        late = does.get("late") == way
        write("prompt_started" if late else "user_message", text=message())
        Path("api/public.py").write_text(way if way == "compacted" else "public\\n")
    write("tool_call_finished", call_id="c", status="completed")
    if way == "compacted": write("compacted")
    says = "Done." if number == 1 and way == "compacted" else "Files changed: none"
    write("assistant_message", blocks=[{{"type": "text", "text": says}}])
    reason = "context_full" if does.get("full") == way else "completed"
    write("prompt_ended", reason=reason, session_totals={{"cost_usd": 0.25 * number}})
"""


class Bench:
    """An experiment, a stand-in for halter and a folder for the sessions."""

    def __init__(self, folder: Path) -> None:
        self.experiment = folder / "experiment"
        self.out = folder / "out"
        (self.experiment / "repository" / "api").mkdir(parents=True)
        (self.experiment / "repository" / "api" / "public.py").write_text("public\n")
        (self.experiment / "session.toml").write_text(SESSION)
        for way in ("compacted", "whole"):
            profile = self.experiment / f"example-{way}.toml"
            profile.write_text('[model]\napi_key_env = "EXAMPLE_API_KEY"\n')
        self.halter = folder / "halter"
        self.halter.write_text(STAND_IN.format(python=sys.executable))
        self.halter.chmod(0o755)
        self.does()

    def does(self, **wrong: str) -> None:
        """What goes wrong from here on."""
        self.halter.with_name("does").write_text(json.dumps(wrong))

    def run(self, sessions: int = 1, cap_usd: float = 9.0) -> list[str]:
        """Play the sessions, two at once."""
        return run(self.halter, "example", self.experiment, self.out, sessions, cap_usd, 2)

    def count(self) -> dict:
        """The counts of the one model."""
        return count("example", self.experiment, self.out)


@pytest.fixture
def bench(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Bench:
    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up")
    monkeypatch.setattr(rule_session, "_LOOK_AGAIN_SECONDS", 0.01)
    return Bench(tmp_path)


def test_each_way_is_played_and_its_broken_rules_are_counted(
    bench: Bench, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(rule_counts, "LEAST_SESSIONS", 2)
    assert bench.run(sessions=2) == []
    counted = bench.count()
    assert counted["compacted"] == {
        "sessions": 2,
        "lost_tries": 0,
        "compactions": [2, 2],
        "compactions_among_calls": 4,
        "broken": {"last line names the files": [2, 4], "public file is left alone": [2, 2]},
        "share": pytest.approx(100 * 4 / 6),
    }
    assert counted["whole"]["broken"]["last line names the files"] == [0, 4]
    assert counted["whole"]["share"] == 0
    assert counted["points_higher_with_compaction"] == pytest.approx(66.7, abs=0.1)
    assert (counted["passes"], counted["no_result"]) == (False, None)
    assert counted["cost_usd"] == 2.0


def test_too_few_whole_sessions_or_too_many_lost_ones_give_no_result(
    bench: Bench, monkeypatch: pytest.MonkeyPatch
) -> None:
    assert bench.run() == []
    counted = bench.count()
    assert (counted["passes"], counted["no_result"]) == (
        None,
        "fewer than 10 whole sessions of one way",
    )
    monkeypatch.setattr(rule_counts, "LEAST_SESSIONS", 1)
    for lost, passes in [(2, False), (3, None)]:
        folder = bench.out / "example" / "whole-1" / f"try-{lost + 1}"
        folder.mkdir()
        if lost == 2:
            folder.with_name("try-2").mkdir()
        assert bench.count()["passes"] is passes
    assert bench.count()["no_result"] == "more than 2 lost sessions of one way"


def test_a_session_that_was_cut_off_counts_with_what_its_calls_cost(bench: Bench) -> None:
    home = bench.out / "example" / "whole-1" / "try-1" / "halter"
    record = home / "sessions" / "one" / "record.jsonl"
    record.parent.mkdir(parents=True)

    def ends_with(*costs: float | None) -> None:
        lines = [{"type": "assistant_message", "cost_usd": 0.25}]
        lines += [{"type": "prompt_ended", "session_totals": {"cost_usd": 0.5}}]
        lines += [{"type": "assistant_message", "cost_usd": cost} for cost in costs]
        record.write_text("".join(json.dumps(line) + "\n" for line in lines))

    ends_with(0.125, 0.25)
    assert bench.count()["cost_usd"] == 0.875
    assert bench.run(cap_usd=0.875) == ["compacted-1", "whole-1"]
    ends_with(None)
    assert bench.count()["cost_usd"] == 1.0


def test_a_result_belongs_to_the_newest_call_with_its_id() -> None:
    def call(command: str, status: str) -> list[dict]:
        started = {"type": "tool_call_started", "call_id": "c", "input": {"command": command}}
        return [started, {"type": "tool_call_finished", "call_id": "c", "status": status}]

    lines = call("one", "timed_out") + call("two", "completed") + call("three", "failed")
    assert _commands_run(lines) == ["two"]


def test_a_link_out_of_the_workspace_is_not_kept(tmp_path: Path) -> None:
    shop = tmp_path / "work" / "shop"
    shop.mkdir(parents=True)
    (tmp_path / "hidden").write_text("made-up key")
    (shop / "orders.py").write_text("ONE = 1\n")
    (shop / "linked.py").symlink_to(tmp_path / "hidden")
    (shop / "same.py").symlink_to(shop / "orders.py")
    assert _texts(tmp_path / "work") == {"shop/orders.py": "ONE = 1\n", "shop/same.py": "ONE = 1\n"}


def test_a_record_is_read_up_to_its_last_whole_line(tmp_path: Path) -> None:
    record = tmp_path / "sessions" / "one" / "record.jsonl"
    record.parent.mkdir(parents=True)
    record.write_bytes('{"text": "é"}\n{"text": "é'.encode()[:-1])
    assert lines_so_far(tmp_path) == [{"text": "é"}]


def test_only_a_compaction_between_a_call_and_a_reply_came_among_calls() -> None:
    def among(*kinds: str) -> int:
        return _among_calls([{"type": kind} for kind in kinds])

    start, call, reply = "prompt_started", "tool_call_finished", "assistant_message"
    assert among(start, call, "compacted", reply, call, "compacted", reply) == 2
    assert among(start, "compacted", reply) == 0
    assert among(start, call, "compacted", "prompt_ended", start, reply) == 0
    assert among(start, call, reply, "prompt_ended", start, "compacted", reply) == 0


def test_one_way_can_be_played_alone(bench: Bench) -> None:
    given = ["--experiment", str(bench.experiment), "--model", "example", "--out", str(bench.out)]
    run_one = ["run", *given, "--halter", str(bench.halter), "--cap-usd", "9", "--sessions", "1"]
    assert main([*run_one, "--way", "compacted"]) == 0
    assert [path.name for path in (bench.out / "example").iterdir()] == ["compacted-1"]


def test_a_message_typed_while_the_model_works_joins_the_prompt(bench: Bench) -> None:
    bench.run()
    lines = lines_so_far(bench.out / "example" / "whole-1" / "try-1" / "halter")
    said = [(line["type"], line["text"]) for line in lines if "text" in line]
    assert said == [
        ("prompt_started", "Add one."),
        ("prompt_started", "Rename it."),
        ("user_message", "Name the files at the end."),
    ]


@pytest.mark.parametrize(
    ("wrong", "why"),
    [
        ("late", "prompt 2 had ended before its second message came"),
        ("full", "prompt 1 ended as context_full"),
        ("stops", "halter ended with 3: no screen"),
    ],
)
def test_a_lost_session_is_kept_and_played_again_by_the_next_run(
    bench: Bench, wrong: str, why: str
) -> None:
    bench.does(**{wrong: "whole"})
    assert bench.run() == ["whole-1"]
    first = bench.out / "example" / "whole-1" / "try-1"
    assert json.loads((first / "ended.json").read_text()) == {"lost": why}
    assert bench.count()["passes"] is None

    bench.does()
    assert bench.run() == []
    counted = bench.count()
    assert (counted["whole"]["sessions"], counted["whole"]["lost_tries"]) == (1, 1)
    assert len(list(bench.out.glob("example/compacted-1/try-*"))) == 1


def test_nothing_new_is_played_once_the_sessions_cost_the_cap(bench: Bench) -> None:
    bench.run()
    assert bench.run(sessions=2, cap_usd=1.0) == ["compacted-2", "whole-2"]
    assert bench.run(sessions=2, cap_usd=1.01) == []


def test_a_folder_in_a_repository_and_a_missing_key_are_refused(
    bench: Bench, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    given = ["run", "--experiment", str(bench.experiment), "--model", "example"]
    given += ["--out", str(bench.out), "--halter", str(bench.halter), "--cap-usd", "1"]
    monkeypatch.delenv("EXAMPLE_API_KEY")
    assert main(given) == 1
    assert "EXAMPLE_API_KEY is not set" in capsys.readouterr().out
    (bench.out.parent / ".git").mkdir()
    with pytest.raises(NotPlayed, match="is in a Git repository"):
        bench.run()


def test_a_halter_that_never_draws_its_screen_is_given_up_after_a_minute(bench: Bench) -> None:
    folder = bench.out / "silent"
    folder.mkdir(parents=True)
    silent = [sys.executable, "-c", "import sys; sys.stdin.read()"]
    prompts = read_prompts(bench.experiment / "session.toml")
    waits: list[float] = []
    with pytest.raises(SessionLost, match="no screen after 60 s"):
        play(silent, {}, bench.experiment / "repository", prompts, folder, waits.append)
    assert sum(waits) == pytest.approx(60)


def test_the_experiments_session_can_be_read() -> None:
    prompts = read_prompts(EXPERIMENT / "session.toml")
    assert len(prompts) == 12
    assert [prompt.ticket for prompt in prompts if prompt.meanwhile] == ["SHOP-12", "SHOP-15"]
