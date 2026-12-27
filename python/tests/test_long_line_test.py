"""Tests for asking two builds about files with very long lines, with a stand-in for halter."""

import json
import re
import sys
from pathlib import Path
from typing import Any

import pytest

from halter_harness import long_line_test, rule_session
from halter_harness.long_line_folders import MadeFolder, digest, made_folders
from halter_harness.long_line_test import main

EXPERIMENTS = Path(__file__).parents[2] / "experiments"
# One folder of each group, so that a test starts few programs.
FOLDERS = made_folders()[:3]
# Takes one pasted question from its terminal and keeps a record as Halter does. The file `does`
# beside it says what goes wrong. It answers from the file, as a model that sees all of it would.
STAND_IN = """#!{python} -IS
import json, os, re, sys, tomllib, tty
from pathlib import Path

does = json.loads(Path(__file__).with_name("does").read_text())
build = Path(__file__).name
commit = does["commits"][build]
if sys.argv[1:] == ["--version"]:
    print(f"0.0.1 (commit {{commit}}{{does['dirty']}})")
    sys.exit()
assert sys.argv[3:] == [
    "--sandbox", "os", "--when-asked", "refuse", "--no-checkpoints",
    "--max-cost-usd", "0.25", "--max-seconds", "900",
]
assert os.environ["EXAMPLE_API_KEY"] == "made-up" and "PRIVATE" not in os.environ
home = Path(os.environ["HALTER_HOME"])
policy = tomllib.loads((home / "policy.toml").read_text())
hidden = policy.pop("files")["hidden"]
others = [str(path) for path in home.parents[1].iterdir() if path != home.parent]
assert set(others) <= set(hidden) and str(home.parent / "made") in hidden
assert str(Path(sys.argv[2]).parent) in hidden and does["package"] in hidden
assert does["own_home"] in hidden and os.getcwd() not in hidden
assert policy == {{name: {{key: False}} for name, key in
    [("search", "enabled"), ("notes", "propose"), ("explore", "enabled")]}}
text = Path("web/app.js").read_text()
values = re.findall(r'flag\\("([^"]+)"', text)
group = "shown-today" if len(text) in range(26000, 27000) else (
    "hidden" if len(text) > 40000 else "crowded-out")
tty.setraw(0)
print("\\x1b[?2004h", end="", flush=True)
typed = b""
while not typed.endswith(b"\\r"): typed += os.read(0, 1)
record = home / "sessions" / "one" / "record.jsonl"
record.parent.mkdir(parents=True)

def write(kind, **fields):
    with record.open("a") as lines:
        lines.write(json.dumps({{"type": kind, **fields}}) + "\\n")

write("session_started", halter={{"commit": commit, "dirty": False}})
write("prompt_started", text=typed.decode())
if [build, group] in does["wrong"]: values.pop()
for _ in range(2):
    write("assistant_message", blocks=[{{"type": "text", "text": "ANSWER: not yet"}}])
write("assistant_message", blocks=[{{"type": "text", "text": "ANSWER: " + "; ".join(values)}}])
reason = does["ends"].get(build, "completed")
write("prompt_ended", reason=reason, session_totals={{"cost_usd": does["costs"]}},
    failure={{"kind": "overloaded"}})
while (key := os.read(0, 1)) != b"\\x04": pass
"""


class Bench:
    """An experiment with one folder of each group, two stand-ins for halter and a place for the
    sessions."""

    def __init__(self, folder: Path) -> None:
        self.folder, self.out = folder, folder / "out"
        self.experiment = folder / "experiment"
        self.experiment.mkdir()
        self.plan(digest(FOLDERS), 8.0)
        (self.experiment / "deepseek-flash.toml").write_text(
            '[model]\napi_key_env = "EXAMPLE_API_KEY"\n'
        )
        self.halters = folder / "halters"
        self.halters.mkdir()
        for build in ("today", "shortened"):
            halter = self.halters / build
            halter.write_text(STAND_IN.format(python=sys.executable))
            halter.chmod(0o755)
        self.does()

    def plan(self, pin: str, cap_usd: float) -> None:
        (self.experiment / "plan.toml").write_text(
            f'cost_cap_usd = {cap_usd}\n[[inputs]]\nname = "folders"\npin = "sha256 {pin}"\n'
        )

    def does(self, **otherwise: object) -> None:
        """How the stand-ins behave from here on."""
        usual = {
            "commits": {"today": "a" * 40, "shortened": "b" * 40},
            "dirty": "",
            "own_home": str(self.folder / "own"),
            "package": str(Path(long_line_test.__file__).parents[2]),
            "wrong": [],
            "ends": {},
            "costs": 0.02,
        }
        (self.halters / "does").write_text(json.dumps({**usual, **otherwise}))

    def step(self, name: str) -> int:
        given = ["--experiment", str(self.experiment), "--out", str(self.out)]
        builds = [f"--{build}={self.halters / build}" for build in ("today", "shortened")]
        return main([name, *given, *(builds if name == "run" else [])])

    def counted(self, capsys: pytest.CaptureFixture[str]) -> dict[str, Any]:
        capsys.readouterr()
        assert self.step("count") == 0
        return json.loads(capsys.readouterr().out)


@pytest.fixture
def bench(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Bench:
    def few() -> list[MadeFolder]:
        return FOLDERS

    monkeypatch.setenv("EXAMPLE_API_KEY", "made-up")
    monkeypatch.setenv("PRIVATE", "made-up")
    monkeypatch.setenv("HALTER_HOME", str(tmp_path / "own"))
    monkeypatch.setattr(rule_session, "_LOOK_AGAIN_SECONDS", 0.01)
    monkeypatch.setattr(long_line_test, "made_folders", few)
    monkeypatch.setattr(long_line_test, "TRIES", 1)
    monkeypatch.setattr(long_line_test, "FEWEST_MORE", 1)
    monkeypatch.setattr(long_line_test, "MOST_FEWER", 0)
    return Bench(tmp_path)


def test_every_question_is_asked_of_both_builds_and_counted_by_group(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(wrong=[["today", "hidden"]])
    assert bench.step("run") == 0
    result = bench.counted(capsys)

    assert result["passes"]
    assert result["right_by_group"] == {
        "today": {"hidden": 0, "crowded-out": 1, "shown-today": 1},
        "shortened": {"hidden": 1, "crowded-out": 1, "shown-today": 1},
    }
    assert result["more_right"] == {"hidden": 1, "crowded-out": 0, "shown-today": 0}
    assert result["right_by_folder"]["today"]["flags-hidden"] == 0
    assert result["commits"] == {"today": "a" * 40, "shortened": "b" * 40}
    assert result["counted_usd"] == pytest.approx({"today": 0.06, "shortened": 0.06})
    assert result["spent_usd"] == pytest.approx(0.12)
    # The model sees the name of the folder, which says neither the group nor the build.
    names = sorted(path.name for path in (bench.out / "sessions").iterdir())
    assert names == ["01-a-1", "01-b-1", "02-a-1", "02-b-1", "03-a-1", "03-b-1"]


@pytest.mark.parametrize(
    ("wrong", "passes"),
    [
        ([], False),
        ([["today", "crowded-out"]], True),
        ([["today", "hidden"], ["shortened", "crowded-out"]], False),
        ([["today", "hidden"], ["shortened", "shown-today"]], False),
        ([["today", "shown-today"]], False),
    ],
)
def test_shortening_passes_only_with_a_gain_in_two_groups_and_no_loss_in_the_third(
    bench: Bench, capsys: pytest.CaptureFixture[str], wrong: list[list[str]], passes: bool
) -> None:
    bench.does(wrong=wrong)
    assert bench.step("run") == 0

    assert bench.counted(capsys)["passes"] is passes


@pytest.mark.parametrize(
    ("hidden", "crowded_out", "shown_today", "passes"),
    [
        (5, 5, -3, True),
        (12, 3, 4, True),
        (-2, 12, 0, True),
        (4, 5, 0, False),
        (32, 32, -4, False),
    ],
)
def test_the_marks_are_ten_more_and_three_fewer(
    hidden: int, crowded_out: int, shown_today: int, passes: bool
) -> None:
    more = {"hidden": hidden, "crowded-out": crowded_out, "shown-today": shown_today}
    assert long_line_test.passes(more) is passes


def test_a_run_without_both_builds_is_refused(bench: Bench) -> None:
    given = ["--experiment", str(bench.experiment), "--out", str(bench.out)]
    with pytest.raises(SystemExit):
        main(["run", *given, f"--today={bench.halters / 'today'}"])


def test_a_session_that_reached_its_cost_cap_counts_as_wrong(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(ends={"today": "cost_cap"})
    assert bench.step("run") == 0

    assert set(bench.counted(capsys)["right_by_group"]["today"].values()) == {0}


@pytest.mark.parametrize("end", ["time_cap", "model_error"])
def test_a_lost_session_is_kept_and_asked_again_and_its_cost_stays(
    bench: Bench, capsys: pytest.CaptureFixture[str], end: str
) -> None:
    bench.does(ends={"today": end})
    assert bench.step("run") == 1
    assert "still missing: 01-a-1, 02-a-1, 03-a-1" in capsys.readouterr().out
    assert bench.step("count") == 1
    assert "01-a-1 is missing" in capsys.readouterr().out
    assert bench.step("run") == 1

    bench.does()
    assert bench.step("run") == 0
    lost = sorted(path.parent.name for path in bench.out.glob("sessions/01-a-1-lost-*/halter"))
    assert lost == ["01-a-1-lost-1", "01-a-1-lost-2"]
    result = bench.counted(capsys)
    assert result["counted_usd"]["today"] == pytest.approx(0.06)
    assert result["spent_usd"] == pytest.approx(0.24)


def test_no_session_starts_that_could_pass_the_cap(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    # Two that run at once could cost $0.50, and each that has ended cost $0.10.
    bench.plan(digest(FOLDERS), 0.5)
    bench.does(costs=0.1)
    assert bench.step("run") == 1
    capsys.readouterr()
    spent = 0.1 * len(list(bench.out.glob("sessions/*/halter")))
    assert 0.2 <= spent <= 0.5

    bench.plan(digest(FOLDERS), 0.24)
    bench.out = bench.folder / "second"
    assert bench.step("run") == 1
    assert not list(bench.out.glob("sessions/*/halter"))


def test_every_running_session_is_taken_to_cost_the_most_it_may(bench: Bench) -> None:
    assert bench.step("run") == 0
    ended = sorted((bench.out / "sessions").iterdir())
    for number in range(4):
        most = long_line_test.most_usd_with_one_more(bench.out, set(ended[:number]))
        assert most == pytest.approx(0.02 * (6 - number) + 0.25 * (number + 1))


def test_a_build_that_can_not_be_started_is_refused(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    (bench.halters / "today").unlink()
    assert bench.step("run") == 1
    assert "can't be started" in capsys.readouterr().out


def test_a_finished_run_asks_nothing_again(bench: Bench) -> None:
    assert bench.step("run") == 0
    bench.does(ends={"today": "model_error", "shortened": "model_error"})
    assert bench.step("run") == 0


@pytest.mark.parametrize(
    ("wrong", "says"),
    [
        ({"dirty": ", dirty"}, "is not a clean build"),
        ({"commits": {"today": "a" * 40, "shortened": "a" * 40}}, "of the same commit"),
    ],
)
def test_a_build_that_would_tell_nothing_is_refused(
    bench: Bench, capsys: pytest.CaptureFixture[str], wrong: dict[str, object], says: str
) -> None:
    bench.does(**wrong)
    assert bench.step("run") == 1
    assert says in capsys.readouterr().out
    assert not bench.out.exists()


def test_sessions_of_a_third_build_are_not_counted(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    assert bench.step("run") == 0
    record = next(bench.out.glob("sessions/02-b-1/halter/sessions/*/record.jsonl"))
    record.write_text(record.read_text().replace("b" * 40, "c" * 40))
    assert bench.step("count") == 1
    assert "02-b-1 is not of one clean build" in capsys.readouterr().out


def test_a_run_goes_on_only_with_the_builds_it_began_with(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.does(ends={"today": "model_error"})
    assert bench.step("run") == 1
    # No session of today's build was kept, so another one can still take its place.
    bench.does(commits={"today": "c" * 40, "shortened": "b" * 40}, ends={"today": "model_error"})
    assert bench.step("run") == 1
    capsys.readouterr()

    before = sorted(bench.out.glob("sessions/*"))
    bench.does(commits={"today": "c" * 40, "shortened": "d" * 40})
    assert bench.step("run") == 1
    assert f"01-b-1 was asked of the build of {'b' * 40}" in capsys.readouterr().out
    assert sorted(bench.out.glob("sessions/*")) == before


def test_folders_that_the_plan_does_not_name_are_refused(
    bench: Bench, capsys: pytest.CaptureFixture[str]
) -> None:
    bench.plan("0" * 64, 8.0)
    for step in ("run", "count"):
        assert bench.step(step) == 1
        assert "not the ones that the plan names" in capsys.readouterr().out


def test_a_run_without_its_key_or_inside_a_repository_is_refused(
    bench: Bench, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("EXAMPLE_API_KEY")
    assert bench.step("run") == 1
    assert "EXAMPLE_API_KEY is not set" in capsys.readouterr().out
    (bench.folder / ".git").mkdir()
    assert bench.step("run") == 1
    assert "is in a Git repository" in capsys.readouterr().out


def test_the_plan_names_the_folders_the_marks_and_the_number_of_sessions() -> None:
    folder = EXPERIMENTS / "2026-12-27-shorten-long-lines-first"
    text = (folder / "plan.toml").read_text()
    assert digest(made_folders()) in text
    assert f"at least {long_line_test.FEWEST_MORE} more right" in text
    assert f"at most {long_line_test.MOST_FEWER} fewer" in text
    assert f"${long_line_test.SESSION_USD}" in text
    assert re.search(rf"\b{len(long_line_test.sessions())} sessions in all", text)
