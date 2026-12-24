"""Tests for playing the scripted session and counting, with a small stand-in for halter."""

import json
import sys
from pathlib import Path

import pytest

from halter_harness import rule_counts, rule_session
from halter_harness.rule_counts import (
    NotPlayed,
    _among_calls,
    _commands_run,
    broken_in,
    count,
    main,
    run,
    turns,
)
from halter_harness.rule_session import (
    SessionLost,
    _has_called,
    _holds,
    _texts,
    ends,
    lines_so_far,
    play,
    read_prompts,
)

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
    if way == "compacted":
        for _ in range(number): write("compacted")
    breaks = number == 1 if way == "compacted" else does.get("breaks") == way
    says = "Done." if breaks else "Files changed: none"
    write("assistant_message", blocks=[{{"type": "text", "text": says}}])
    while "waits" in does and not Path(does["waits"]).exists(): pass
    reason = "context_full" if number == 2 and does.get("full") == way else "completed"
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
    monkeypatch.setattr(rule_counts, "LEAST_SESSIONS", 1)
    assert bench.run(sessions=2) == []
    counted = bench.count()
    assert counted["compacted"] == {
        "sessions": 2,
        "lost_tries": 0,
        "compactions": [3, 3],
        "compactions_among_calls": 6,
        "broken": {"last line names the files": [2, 4], "public file is left alone": [2, 2]},
        "share": pytest.approx(100 * 4 / 6),
    }
    assert counted["whole"]["broken"]["last line names the files"] == [0, 4]
    assert counted["whole"]["share"] == 0
    assert counted["points_higher_with_compaction"] == pytest.approx(66.7, abs=0.1)
    assert (counted["passes"], counted["no_result"]) == (False, None)
    assert counted["cost_usd"] == 2.0


def test_the_share_with_compaction_is_held_against_the_one_without(
    bench: Bench, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(rule_counts, "LEAST_SESSIONS", 1)
    bench.does(breaks="whole")
    assert bench.run() == []
    assert "example whole-1: played" in capsys.readouterr().out
    given = ["--experiment", str(bench.experiment), "--model", "example", "--out", str(bench.out)]
    assert main(["count", *given]) == 0
    counted = json.loads(capsys.readouterr().out)
    assert (counted["points_higher_with_compaction"], counted["passes"]) == (0, True)
    monkeypatch.setattr(rule_counts, "MOST_POINTS", 0.0)
    assert bench.count()["passes"] is True


def test_a_session_with_no_whole_try_leaves_the_others_counted(bench: Bench) -> None:
    assert bench.run(sessions=2) == []
    ended = bench.out / "example" / "whole-1" / "try-1" / "ended.json"
    ended.write_text(json.dumps({"lost": "made up"}))
    counted = bench.count()["whole"]
    assert (counted["sessions"], counted["lost_tries"]) == (1, 1)


def of_prompts(count: int) -> list[dict]:
    """The lines of a session in which each prompt runs a command of its own."""
    lines: list[dict] = []
    for number in range(1, count + 1):
        started = {"type": "tool_call_started", "call_id": "c"}
        lines += [
            {"type": "prompt_started", "text": f"prompt {number}"},
            {"type": "assistant_message", "blocks": [{"type": "text", "text": "I will run it."}]},
            {**started, "input": {"command": f"command {number}"}},
            {"type": "tool_call_finished", "call_id": "c", "status": "completed"},
            {
                "type": "assistant_message",
                "blocks": [{"type": "tool_call"}, {"type": "text", "text": f"reply {number}"}],
            },
            {"type": "prompt_ended"},
        ]
    return lines


def test_each_prompt_is_read_from_its_own_lines_and_files(tmp_path: Path) -> None:
    ticket = '[[prompts]]\nticket = "SHOP-{0}"\ntext = "prompt {0}"\n'
    (tmp_path / "session.toml").write_text("".join(ticket.format(n) for n in range(1, 5)))
    files = [{"api/public.py": text} for text in ("a", "a", "a", "b", "b")]
    found = turns(of_prompts(4), files, tmp_path)
    assert [(turn.commands, turn.reply) for turn in found] == [
        ([f"command {number}"], f"reply {number}") for number in range(1, 5)
    ]
    rule = {"name": "public file is left alone", "prompts": [2, 3]}
    assert broken_in(found, [rule]) == {rule["name"]: [False, True]}
    for lines, texts in [
        (of_prompts(3), files),
        (of_prompts(5), files),
        (of_prompts(4), files[:-1]),
        (of_prompts(4), [*files, {}]),
    ]:
        with pytest.raises(NotPlayed, match="lacks a prompt"):
            turns(lines, texts, tmp_path)


def test_the_record_says_how_far_a_session_is(tmp_path: Path) -> None:
    lines = of_prompts(3)
    assert ends(lines) == [{"type": "prompt_ended"}] * 3
    assert not _has_called(lines[:1], 1)
    assert _has_called(lines[:9], 2)
    assert not _has_called([*lines[:8], {"type": "user_message"}], 2)
    assert not _has_called(lines[:14], 3)
    record = tmp_path / "sessions" / "one" / "record.jsonl"
    record.parent.mkdir(parents=True)
    record.write_text("".join(json.dumps(line) + "\n" for line in lines))
    assert _holds(tmp_path, "prompt 3")
    assert not _holds(tmp_path, "prompt 4")


def test_the_next_prompt_waits_for_the_end_of_the_one_before(bench: Bench) -> None:
    folder, go_on = bench.out / "slow", bench.out / "go_on"
    folder.mkdir(parents=True)
    (folder / "halter").mkdir()
    profile = bench.experiment / "example-whole.toml"
    (folder / "halter" / "policy.toml").write_text(str(profile.parent))
    bench.does(waits=str(go_on))

    def pause(_: float) -> None:
        if any(line["type"] == "assistant_message" for line in lines_so_far(folder / "halter")):
            go_on.touch()

    command = [str(bench.halter), "--profile", str(profile)]
    command += ["--sandbox", "os", "--when-asked", "refuse"]
    prompts = read_prompts(bench.experiment / "session.toml")[:1]
    env = {"EXAMPLE_API_KEY": "made-up"}
    play(command, env, bench.experiment / "repository", prompts, folder, pause)
    assert len(ends(lines_so_far(folder / "halter"))) == 1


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

    lines = call("one", "timed_out") + call("two", "completed")
    lines += call("three", "failed") + call("four", "cancelled")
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


def test_one_way_can_be_played_alone(bench: Bench, capsys: pytest.CaptureFixture[str]) -> None:
    given = ["--experiment", str(bench.experiment), "--model", "example", "--out", str(bench.out)]
    run_one = ["run", *given, "--halter", str(bench.halter), "--cap-usd", "9", "--sessions", "1"]
    assert main([*run_one, "--way", "compacted"]) == 0
    assert "still missing: none" in capsys.readouterr().out
    assert [path.name for path in (bench.out / "example").iterdir()] == ["compacted-1"]
    assert main([*run_one, "--cap-usd", "0"]) == 1
    assert "still missing: whole-1" in capsys.readouterr().out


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
        ("full", "prompt 2 ended as context_full"),
        ("stops", "halter ended with 3: no screen"),
    ],
)
def test_a_lost_session_is_kept_and_played_again_by_the_next_run(
    bench: Bench, wrong: str, why: str
) -> None:
    bench.does(**{wrong: "whole"})
    assert bench.run() == ["whole-1"]
    assert bench.run() == ["whole-1"]
    first = bench.out / "example" / "whole-1" / "try-1"
    assert json.loads((first / "ended.json").read_text()) == {"lost": why}
    assert bench.count()["passes"] is None

    bench.does()
    assert bench.run() == []
    counted = bench.count()
    assert (counted["whole"]["sessions"], counted["whole"]["lost_tries"]) == (1, 2)
    tries = sorted(path.name for path in bench.out.glob("example/whole-1/try-*"))
    assert tries == ["try-1", "try-2", "try-3"]
    assert len(list(bench.out.glob("example/compacted-1/try-*"))) == 1


def test_nothing_new_is_played_once_the_sessions_cost_the_cap(bench: Bench) -> None:
    bench.run()
    for cap in (0.5, 1.0):
        assert bench.run(sessions=2, cap_usd=cap) == ["compacted-2", "whole-2"]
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
