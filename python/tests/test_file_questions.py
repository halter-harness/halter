"""Tests for the questions about files, with a small stand-in for the halter binary."""

import hashlib
import json
import os
import subprocess
import sys
from dataclasses import asdict
from pathlib import Path
from typing import Any

import pytest

from halter_harness import file_questions
from halter_harness.file_questions import (
    BUILDS,
    Answered,
    NotAsked,
    count,
    how_it_ended,
    is_right,
    main,
    read_answers,
    read_questions,
    run,
    spent_usd,
)

EXPERIMENT = Path(__file__).parents[2] / "experiments" / "2026-12-24-thirty-questions-about-files"
BEFORE = "b" * 40
# Says what the file `says` beside it holds for the question's file, as one session's record.
STAND_IN = """
import json, os, sys, tomllib
from pathlib import Path
says = json.loads(Path(__file__).with_name("says").read_text())
[file] = [path.name for path in Path(".").iterdir()]
if says == "nothing" or file in says.get("no_record", []): sys.exit(2)
assert file in sys.argv[2]
given = dict(zip(sys.argv[3::2], sys.argv[4::2], strict=True))
experiment, home = Path(given.pop("--profile")).parent, Path(os.environ["HALTER_HOME"])
assert given == {
    "--sandbox": "os", "--when-asked": "refuse", "--max-cost-usd": "0.25", "--max-seconds": "300"
}
assert os.environ["EXAMPLE_API_KEY"] == "example-key-not-real" and "PRIVATE" not in os.environ
assert os.environ["HOME"] == says["person"]
out = home.parents[3]
hidden = tomllib.loads((home / "policy.toml").read_text())["files"]["hidden"]
build = home.parents[1].name
[other] = [path.name for path in (out / "sessions").iterdir() if path.name != build]
question, tries = home.parent.name.split("-try-")
earlier = [str(home.parents[1] / f"{question}-try-{n}") for n in range(1, int(tries))]
answers = [str(out / "answers"), str(out / "sessions" / other)]
assert hidden == [
    str(experiment), *says["git"], *answers, *earlier, says["own_folder"], *says["own_hidden"]
]
reply, end = says["reply"].get(file, "I can't see it."), says["end"]
folder = home / "sessions" / "s1"
folder.mkdir(parents=True)
build = {"commit": says["commit"], "dirty": says["dirty"]}
lines = [
    {"type": "session_started", "schema_version": says["version"], "halter": build},
    {"type": "assistant_message", "blocks": [{"type": "text", "text": "Let me look."}]},
    {"type": "assistant_message", "blocks": [{"type": "text", "text": "I see it now."}]},
    {"type": "assistant_message", "blocks": [
        {"type": "reasoning"}, {"type": "text", "text": reply},
    ]},
]
if says["failed_last"]: lines.append({"type": "model_call_failed"})
if end: lines.append({
    "type": "prompt_ended", "reason": end, "prompt_totals": {"cost_usd": says["cost"]},
    "failure": {"kind": says["failure"]},
})
lines = lines[: says["lines"]]
lines = [{"seq": n, "parent": n - 1 if n else None, **line} for n, line in enumerate(lines)]
(folder / "record.jsonl").write_text("".join(json.dumps(line) + chr(10) for line in lines))
"""


def halter(folder: Path, says: object) -> Path:
    """A program that answers as `says` tells it."""
    folder.mkdir()
    (folder / "halter").write_text(f"#!{sys.executable} -IS{STAND_IN}", encoding="utf-8")
    (folder / "halter").chmod(0o755)
    (folder / "says").write_text(json.dumps(says))
    return folder / "halter"


def saying(
    reply: dict[str, str], end: str | None = "completed", commit: str = "a" * 40, **more: object
) -> dict[str, object]:
    told = {"reply": reply, "end": end, "commit": commit, "dirty": False, "cost": 0.01}
    person: dict[str, object] = {
        "person": os.environ["HOME"],
        "own_folder": os.environ["HALTER_HOME"],
    }
    person |= {"own_hidden": ["~/notes"], "git": []}
    return {
        **told,
        "failed_last": False,
        "failure": None,
        "lines": None,
        "version": 3,
        **person,
        **more,
    }


def experiment(folder: Path, questions: int = 30, cap: float = 5.0) -> Path:
    """An experiment with files `q1.txt` and so on, whose answers are 101 and so on."""
    (folder / "files").mkdir(parents=True)
    lines = []
    for number in range(1, questions + 1):
        name = f"q{number}.txt"
        (folder / "files" / name).write_text(f"made up {number}")
        sha256 = hashlib.sha256(f"made up {number}".encode()).hexdigest()
        lines.append(
            {
                "id": f"q-{number}",
                "kind": "scan" if number > 20 else "picture",
                "file": name,
                "question": "What is the number?",
                "answer": str(100 + number),
                "sha256": sha256,
            }
        )
    (folder / "questions.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
    pin = f'[[inputs]]\nname = "build before view"\npin = "{BEFORE}"\n'
    pin += '[[inputs]]\nname = "machine"\npin = "made up"\n'
    (folder / "plan.toml").write_text(f"cost_cap_usd = {cap}\n{pin}")
    (folder / "deepseek-flash.toml").write_text('[model]\napi_key_env = "EXAMPLE_API_KEY"\n')
    return folder


def right(questions: int) -> dict[str, str]:
    """Replies that are right for the first questions."""
    return {f"q{n}.txt": f"I looked.\n**{100 + n}**\n" for n in range(1, questions + 1)}


@pytest.fixture(autouse=True)
def _person(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """The one who runs this, with a key and a policy of their own."""
    (tmp_path / "own").mkdir()
    (tmp_path / "own" / "policy.toml").write_text('[files]\nhidden = ["~/notes"]\n')
    monkeypatch.setenv("HALTER_HOME", str(tmp_path / "own"))
    monkeypatch.setenv("EXAMPLE_API_KEY", "example-key-not-real")
    monkeypatch.setenv("PRIVATE", "made up")


def ask_both(
    tmp_path: Path, with_view: object, before_view: object, questions: int = 2, cap: float = 5.0
) -> int:
    made = tmp_path / "experiment"
    if not made.exists():
        experiment(made, questions, cap)
    tries = len(list(tmp_path.glob("with-*")))
    return main(
        [
            *("--experiment", str(made), "--out", str(tmp_path / "out")),
            *("--with-view", str(halter(tmp_path / f"with-{tries}", with_view))),
            *("--before-view", str(halter(tmp_path / f"before-{tries}", before_view))),
        ]
    )


@pytest.mark.parametrize(
    ("reply", "answer", "right"),
    [
        ("1374", "1374", True),
        ("The p99 is **1,374 ms**.", "1374", True),
        ("21 668", "21668", True),
        ("The total is $29.69.", "29.69", True),
        ("kv-5209-r", "KV-5209-R", True),
        ("Resk\n\n", "Resk", True),
        ("It is 47, not 1265.\n47", "1265", False),
        ("12650", "1265", False),
        ("129.69", "29.69", False),
        ("7.385", "7.38", False),
        ("-86", "86", False),
        ("1374ms", "1374", True),
        ("73.6kN", "73.6", True),
        ("€2,385.00", "2385", True),
        ("KV\u20115209\u2011R", "KV-5209-R", True),
        ("```\n317\n```", "317", True),
        ("17:15", "17:15", True),
        ("4.850", "4.85", False),
        ("2385.50", "2385", False),
        ("11:47", "47", False),
        ("86.5", "86", False),
        ("KV-5209-R2", "KV-5209-R", False),
        ("11:47:05", "47", False),
        ("47:05", "47", False),
        (":6128", "6128", True),
        ("Answer:317", "317", True),
        ("voucher_rules.rs:317:23", "317", True),
        ("voucher_rules.rs:317:23", "23", False),
        ("pawl-14 479 g", "479", True),
        ("1 021 668", "1021668", True),
        ("21 668", "668", False),
        ("  \n", "47", False),
    ],
)
def test_an_answer_is_right_when_the_last_line_holds_it_whole(
    reply: str, answer: str, right: bool
) -> None:
    assert is_right(reply, answer) == right


@pytest.mark.parametrize(
    ("with_view", "before_view", "status", "verdict"),
    [
        (25, 10, 0, "Both bars are met."),
        (26, 9, 0, "Both bars are met."),
        (24, 10, 1, "A bar is missed."),
        (25, 11, 1, "A bar is missed."),
    ],
)
def test_the_right_answers_of_both_builds_are_held_against_the_bars(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    with_view: int,
    before_view: int,
    status: int,
    verdict: str,
) -> None:
    made = experiment(tmp_path / "experiment")
    out = tmp_path / "out"
    (out / "answers").mkdir(parents=True)
    for build, commit, good in zip(BUILDS, "ab", (with_view, before_view), strict=True):
        answers = [
            Answered(
                id=question.id,
                kind=question.kind,
                commit=commit * 40,
                reply="made up",
                is_right=number < good,
                end="completed",
                cost_usd=0.01,
            )
            for number, question in enumerate(read_questions(made / "questions.jsonl"))
        ]
        lines = [json.dumps(asdict(answered)) + "\n" for answered in answers]
        (out / "answers" / f"{build}.jsonl").write_text("".join(lines))

    # Every question has its answer, so neither build is started.
    assert ask_both(tmp_path, "nothing", "nothing") == status

    said = capsys.readouterr().out
    assert "| Build | Commit | picture | scan | All | Cost |" in said
    scans = with_view - 20
    assert (
        f"| with-view | aaaaaaaa | 20 of 20 | {scans} of 10 | {with_view} of 30 | $0.30 |" in said
    )
    assert f"| before-view | bbbbbbbb | {before_view} of 20 | 0 of 10 |" in said
    assert verdict in said


@pytest.mark.parametrize(
    "lost",
    [
        {"end": "model_error", "failure": "overloaded"},
        {"end": None, "lines": 0},
        {"end": None, "lines": 1},
        {"end": "cancelled"},
        {"end": "cost_unknown", "cost": None},
        {"end": None},
        {"end": "time_cap", "failed_last": True},
    ],
)
def test_a_lost_session_is_paid_for_and_asked_again(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], lost: dict[str, object]
) -> None:
    good, before = saying(right(2)), saying(right(2), commit=BEFORE)
    assert ask_both(tmp_path, {**good, **lost}, before) == 2
    assert "with-view has no answer yet to q-1, q-2. Run this again." in capsys.readouterr().err
    assert read_answers(tmp_path / "out", BUILDS[0]) == []
    paid = 0.02 if lost.get("cost", 0.01) and lost["end"] else 0.5
    assert spent_usd(tmp_path / "out") == pytest.approx(paid)

    ask_both(tmp_path, good, before)
    for build in BUILDS:
        answers = read_answers(tmp_path / "out", build)
        assert [answered.is_right for answered in answers] == [True, True]
    assert f"${paid + 0.02:.2f} |" in capsys.readouterr().out


def test_a_job_that_ends_after_the_prompt_hides_no_lost_model_call() -> None:
    lines: list[dict[str, Any]] = [
        {"type": "model_call_failed"},
        {"type": "job_ended"},
        {"type": "prompt_ended", "reason": "time_cap"},
        {"type": "job_ended"},
        {"type": "checkpoint_failed"},
    ]

    assert how_it_ended(lines) == "model_error"
    assert how_it_ended(lines[1:]) == "time_cap"


def test_an_answer_with_no_known_cost_counts_as_the_dearest(tmp_path: Path) -> None:
    ask_both(tmp_path, saying(right(2), cost=None), saying({}, commit=BEFORE))

    answers = read_answers(tmp_path / "out", BUILDS[0])
    assert [(answered.is_right, answered.cost_usd) for answered in answers] == [(True, 0.25)] * 2


def test_the_answers_beside_a_session_that_failed_are_kept(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert ask_both(tmp_path, saying(right(3), no_record=["q1.txt"]), "nothing", 3) == 2

    assert "halter ended with 2 and left no record" in capsys.readouterr().err
    answered = {answered.id for answered in read_answers(tmp_path / "out", BUILDS[0])}
    assert answered == {"q-2", "q-3"}


def test_a_line_that_is_no_question_is_refused(tmp_path: Path) -> None:
    questions = experiment(tmp_path / "experiment", 1) / "questions.jsonl"
    for line in ('{"id": "q-1"}', "not JSON"):
        questions.write_text(f"{line}\n")
        with pytest.raises(NotAsked, match=r"questions\.jsonl: "):
            read_questions(questions)


def test_a_program_that_is_not_there_is_said(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    made = experiment(tmp_path / "experiment", 1)
    with pytest.raises(NotAsked, match="gone can't be started"):
        run(tmp_path / "gone", BUILDS[0], made / "questions.jsonl", tmp_path / "out", 1)


@pytest.mark.parametrize(
    ("with_view", "before_view", "wrong"),
    [
        ({"dirty": True}, {}, "with-view is the wrong build: aaaa"),
        ({"commit": BEFORE}, {}, "with-view is the wrong build: bbbb"),
        ({}, {"commit": "c" * 40}, "before-view is the wrong build: cccc"),
    ],
)
def test_only_the_builds_of_the_plan_are_counted(
    tmp_path: Path,
    capsys: pytest.CaptureFixture[str],
    with_view: dict[str, object],
    before_view: dict[str, object],
    wrong: str,
) -> None:
    before = {**saying({}, commit=BEFORE), **before_view}
    assert ask_both(tmp_path, {**saying({}), **with_view}, before) == 2
    assert wrong in capsys.readouterr().err


def test_a_session_that_ended_at_a_cap_counts_as_wrong(tmp_path: Path) -> None:
    assert ask_both(tmp_path, saying(right(2), end="cost_cap"), saying({}, commit=BEFORE)) == 1

    answers = read_answers(tmp_path / "out", BUILDS[0])
    assert {(answered.is_right, answered.reply) for answered in answers} == {(False, None)}


def test_a_request_the_provider_refuses_counts_as_wrong(tmp_path: Path) -> None:
    refused = saying(right(2), end="model_error", failure="bad_request")
    assert ask_both(tmp_path, refused, saying({}, commit=BEFORE)) == 1

    answers = read_answers(tmp_path / "out", BUILDS[0])
    assert [(answered.end, answered.is_right) for answered in answers] == [
        ("bad_request", False)
    ] * 2


def test_the_sessions_that_run_when_it_is_stopped_are_kept(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def stopped(_: object) -> None:
        raise KeyboardInterrupt

    monkeypatch.setattr(file_questions, "as_completed", stopped)
    with pytest.raises(KeyboardInterrupt):
        ask_both(tmp_path, saying(right(3)), "nothing", questions=3)

    assert len(read_answers(tmp_path / "out", BUILDS[0])) == 3
    assert spent_usd(tmp_path / "out") == pytest.approx(0.03)


def test_the_history_of_the_questions_is_hidden_and_no_session_is_in_a_repository(
    tmp_path: Path,
) -> None:
    made = experiment(tmp_path / "repository" / "experiment", 1)
    subprocess.run(["git", "init", "-q", str(made.parent)], check=True)
    build = halter(tmp_path / "build", saying(right(1), git=[str(made.parent / ".git")]))
    asked = (build, BUILDS[0], made / "questions.jsonl")

    assert run(*asked, tmp_path / "out", 1) == []

    with pytest.raises(NotAsked, match="is in a Git repository"):
        run(*asked, made.parent / "new" / "out", 1)
    assert not (made.parent / "new").exists()


@pytest.mark.parametrize("policy", [None, "", "[files", "[files]\n"])
def test_the_folder_of_the_one_who_runs_this_is_hidden_whatever_their_policy_says(
    tmp_path: Path, policy: str | None
) -> None:
    own = tmp_path / "own"
    if policy is None:
        (own / "policy.toml").unlink()
    else:
        (own / "policy.toml").write_text(policy)
    made = experiment(tmp_path / "experiment", 1)
    asked = (BUILDS[0], made / "questions.jsonl", tmp_path / "out", 1)
    build = halter(tmp_path / "build", saying({}, own_hidden=[]))
    if policy == "[files":
        with pytest.raises(NotAsked, match=r"policy\.toml: "):
            run(build, *asked)
    else:
        assert run(build, *asked) == []


def test_the_folder_in_the_home_folder_is_hidden_when_no_other_is_named(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    says = {"own_folder": str(tmp_path / "home" / ".halter"), "own_hidden": []}
    says = saying({}, person=str(tmp_path / "home"), **says)
    monkeypatch.delenv("HALTER_HOME")
    monkeypatch.setenv("HOME", str(tmp_path / "home"))
    made = experiment(tmp_path / "experiment", 1)

    build = halter(tmp_path / "build", says)
    assert run(build, BUILDS[0], made / "questions.jsonl", tmp_path / "out", 1) == []


def test_a_record_of_another_version_and_a_missing_answer_are_said(tmp_path: Path) -> None:
    questions = experiment(tmp_path / "experiment", 1) / "questions.jsonl"
    build = halter(tmp_path / "build", saying({}, version=99))
    with pytest.raises(NotAsked, match=r"record\.jsonl"):
        run(build, BUILDS[0], questions, tmp_path / "out", 1)

    with pytest.raises(NotAsked, match="with-view has 0 answers to 1 questions"):
        count(questions, tmp_path / "out", BEFORE)


@pytest.mark.parametrize("line", ["{", '{"id": "q-1"}'])
def test_answers_that_can_not_be_read_are_said(tmp_path: Path, line: str) -> None:
    (tmp_path / "answers").mkdir()
    (tmp_path / "answers" / "with-view.jsonl").write_text(line)
    with pytest.raises(NotAsked, match=r"with-view\.jsonl: "):
        read_answers(tmp_path, BUILDS[0])


def test_no_question_is_asked_once_the_answers_have_cost_the_cap(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # Six are asked at once and cost a cent each.
    assert ask_both(tmp_path, saying({}), saying({}), questions=8, cap=0.06) == 2

    assert "with-view has no answer yet to q-7, q-8." in capsys.readouterr().err
    assert len(read_answers(tmp_path / "out", BUILDS[0])) == 6


def test_a_question_that_has_an_answer_is_not_asked_again(tmp_path: Path) -> None:
    made = experiment(tmp_path / "experiment", 2)
    asked = (BUILDS[0], made / "questions.jsonl", tmp_path / "out", 1)
    assert run(halter(tmp_path / "one", saying(right(1))), *asked) == []

    assert run(halter(tmp_path / "two", "nothing"), *asked) == []

    answers = read_answers(tmp_path / "out", BUILDS[0])
    assert {answered.id: answered.is_right for answered in answers} == {"q-1": True, "q-2": False}


def test_two_builds_in_one_file_are_not_counted(tmp_path: Path) -> None:
    made = experiment(tmp_path / "experiment", 7)
    out = tmp_path / "out"
    asked = (BUILDS[0], made / "questions.jsonl", out)
    run(halter(tmp_path / "one", saying({})), *asked, 0.05)
    run(halter(tmp_path / "two", saying({}, commit="b" * 40)), *asked, 5)

    with pytest.raises(NotAsked, match="more than one build: aaaa"):
        count(made / "questions.jsonl", out, BEFORE)


def test_a_file_that_changed_and_an_id_given_twice_are_refused(tmp_path: Path) -> None:
    made = experiment(tmp_path / "experiment", 2)
    questions = made / "questions.jsonl"
    first = questions.read_text().splitlines()[0]
    questions.write_text(f"{first}\n{first}\n")
    with pytest.raises(NotAsked, match="an id comes twice"):
        read_questions(questions)

    questions.write_text(f"{first}\n")
    for changed in ("a", "b", "c", "d"):
        (made / "files" / "q1.txt").write_text(changed)
        with pytest.raises(NotAsked, match=r"q1\.txt is not the file of q-1"):
            read_questions(questions)


def test_the_thirty_questions_fit_their_files_and_give_no_answer_away() -> None:
    questions = read_questions(EXPERIMENT / "questions.jsonl")

    assert len(questions) == 30
    for question in questions:
        told = f"{question.file} {question.question}".lower()
        assert question.answer.lower() not in told, question.id
        # A shorter one stands somewhere in the numbers of any PDF.
        if len(question.answer) > 3:
            file = EXPERIMENT / "files" / question.file
            assert question.answer.encode() not in file.read_bytes(), question.id
