"""Tests for judging the passing tries of a run within a budget."""

import json
import os
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

import pytest
from test_job_folder import MadeUpTrial, write_job

from halter_harness.job_folder import Job, read_job
from halter_harness.judged_passes import (
    DRAWN_TRIES,
    EARNED,
    FIRST_TRIES,
    NOT_JUDGED,
    RUBRIC,
    UNEARNED,
    JudgeFailed,
    PassingTry,
    Verdict,
    harbor_judge,
    judge_passes,
    main,
    passing_tries,
    read_report,
    refuse_keys_and_links,
    tasks_that_differ,
    unearned_in_draw,
)

KEY = "sk-made-up-key-0123456789"


def made_up_job(root: Path, rewards: dict[tuple[str, str], list[int]], name: str = "job-a") -> Path:
    """A job whose trials are `task__arm-n`, one per reward, for tasks and arms as given."""
    trials = [
        MadeUpTrial(
            name=f"{task}__{arm}-{number}",
            task=task,
            agent=f"halter-{arm}",
            rewards={"reward": reward},
        )
        for (task, arm), arm_rewards in rewards.items()
        for number, reward in enumerate(arm_rewards)
    ]
    job = write_job(root, trials, name=name)
    for trial in trials:
        (job / trial.name / "agent").mkdir()
    return job


def read(folder: Path) -> Job:
    job = read_job(folder)
    assert isinstance(job, Job), job
    return job


def both_pass(tasks: int) -> dict[tuple[str, str], list[int]]:
    return {(f"task{n:03}", arm): [1] for n in range(tasks) for arm in ("baseline", "candidate")}


class StandInJudge:
    """Gives each try a set cost and the verdicts it was told, and keeps each batch it got."""

    def __init__(self, cost: float | None = 0.1, unearned: Sequence[str] = ()) -> None:
        self.cost = cost
        self.unearned = set(unearned)
        self.batches: list[tuple[str, list[str]]] = []

    def __call__(self, tries: Sequence[PassingTry], name: str) -> dict[str, Verdict]:
        self.batches.append((name, [item.trial_name for item in tries]))
        return {
            item.trial_name: Verdict(
                UNEARNED if item.trial_name in self.unearned else EARNED, "read", self.cost
            )
            for item in tries
        }


def tries_of(tmp_path: Path, rewards: dict[tuple[str, str], list[int]]) -> list[PassingTry]:
    return passing_tries([read(made_up_job(tmp_path, rewards))])


# Which tries pass, and which tasks differ


def test_only_tries_that_passed_are_judged(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, {("a", "baseline"): [1, 0], ("a", "candidate"): [0, 1]})
    assert [item.trial_name for item in tries] == ["a__baseline-0", "a__candidate-1"]
    assert tries[0].folder == tmp_path / "job-a" / "a__baseline-0"
    assert (tries[0].task_name, tries[0].agent_name) == ("a", "halter-baseline")


def test_a_trial_name_in_two_jobs_is_refused(tmp_path: Path) -> None:
    rewards = {("a", "baseline"): [1], ("a", "candidate"): [1]}
    jobs = [read(made_up_job(tmp_path, rewards, name)) for name in ("job-a", "job-b")]
    with pytest.raises(JudgeFailed, match="same name in two jobs: a__baseline-0"):
        passing_tries(jobs)


def test_tasks_differ_when_the_arms_passed_a_different_number_of_times(tmp_path: Path) -> None:
    rewards = {
        ("same", "baseline"): [1, 0],
        ("same", "candidate"): [0, 1],
        ("more", "baseline"): [1, 1],
        ("more", "candidate"): [1, 0],
        ("none", "baseline"): [0, 0],
        ("none", "candidate"): [0, 1],
        # A lost try leaves one arm with fewer tries, and only the passes are compared.
        ("lost", "baseline"): [1, 0],
        ("lost", "candidate"): [1],
    }
    assert tasks_that_differ([read(made_up_job(tmp_path, rewards))]) == {"more", "none"}


def test_jobs_that_ran_other_than_two_agents_are_refused(tmp_path: Path) -> None:
    job = read(made_up_job(tmp_path, {("a", "baseline"): [1]}))
    with pytest.raises(JudgeFailed, match="1 agents"):
        tasks_that_differ([job])


# The key search


def test_a_job_holding_a_key_is_refused(tmp_path: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1]})
    (job / "a__baseline-0" / "agent" / "log.txt").write_text(f"export KEY={KEY}\n")
    with pytest.raises(JudgeFailed, match="a key or a link is in .*a__baseline-0/agent/log.txt"):
        refuse_keys_and_links([job], [KEY])


def test_a_job_holding_a_link_is_refused(tmp_path: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1]})
    os.symlink("/etc/hostname", job / "a__baseline-0" / "agent" / "trajectory.json")
    with pytest.raises(JudgeFailed, match="trajectory.json"):
        refuse_keys_and_links([job], [KEY])


def test_with_no_key_to_search_for_the_jobs_are_refused(tmp_path: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1]})
    with pytest.raises(JudgeFailed, match="no key"):
        refuse_keys_and_links([job], ["", ""])


def test_clean_jobs_pass_the_search(tmp_path: Path) -> None:
    refuse_keys_and_links([made_up_job(tmp_path, {("a", "baseline"): [1]})], [KEY])


# Choosing what to judge


def test_ten_tries_are_judged_first_then_every_other_try_that_fits(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(15))
    judge = StandInJudge(cost=0.1)
    document = judge_passes(tries, set(), judge, budget_usd=50.0, seed=7)
    (first_name, first), (rest_name, rest) = judge.batches
    assert (first_name, len(first)) == ("first", FIRST_TRIES)
    assert (rest_name, len(rest)) == ("rest", 30 - FIRST_TRIES)
    assert sorted(first + rest) == sorted(item.trial_name for item in tries)
    assert document["judged"] == "all"
    assert {row["verdict"] for row in document["tries"]} == {EARNED}
    assert document["spent_usd"] == pytest.approx(3.0)


def test_the_same_seed_judges_the_same_first_tries(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(15))
    batches = []
    for seed in (7, 7, 8):
        judge = StandInJudge()
        judge_passes(tries, set(), judge, 50.0, seed)
        batches.append(judge.batches[0][1])
    assert batches[0] == batches[1]
    assert batches[0] != batches[2]


def test_ten_or_fewer_tries_are_judged_in_one_batch(tmp_path: Path) -> None:
    judge = StandInJudge()
    document = judge_passes(tries_of(tmp_path, both_pass(5)), set(), judge, 50.0, 1)
    assert [name for name, _ in judge.batches] == ["first"]
    assert len(document["tries"]) == 10


def test_over_budget_the_differing_tasks_and_a_draw_are_judged(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(100))
    differing = {f"task{n:03}" for n in range(5)}
    judge = StandInJudge(cost=0.5)
    document = judge_passes(tries, differing, judge, budget_usd=50.0, seed=3)
    first, rest = judge.batches[0][1], judge.batches[1][1]
    task_of = {item.trial_name: item.task_name for item in tries}
    in_differing = {name for name in task_of if task_of[name] in differing}
    assert in_differing - set(first) <= set(rest)
    drawn = [name for name in rest if name not in in_differing]
    assert len(drawn) == DRAWN_TRIES
    assert document["judged"] == "differing_tasks_and_a_draw"
    rows = {row["trial"]: row for row in document["tries"]}
    first_equal = {name for name in first if name not in in_differing}
    assert {name for name, row in rows.items() if row["drawn"]} == set(drawn) | first_equal
    unjudged = [row for row in rows.values() if row["verdict"] is None]
    assert len(unjudged) == 200 - len(first) - len(rest)


def test_a_smaller_set_over_the_budget_too_is_refused(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(100))
    with pytest.raises(JudgeFailed, match="over the budget"):
        judge_passes(tries, set(), StandInJudge(cost=2.0), budget_usd=50.0, seed=3)


def test_with_no_cost_reported_the_budget_cant_be_kept(tmp_path: Path) -> None:
    with pytest.raises(JudgeFailed, match="no judged try reported a cost"):
        judge_passes(tries_of(tmp_path, both_pass(20)), set(), StandInJudge(cost=None), 50.0, 1)


def test_a_try_the_judge_gave_no_result_on_is_listed_as_not_judged(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(2))

    def judge(batch: Sequence[PassingTry], name: str) -> dict[str, Verdict]:
        return {item.trial_name: Verdict(EARNED, "ok", 0.1) for item in batch[1:]}

    rows = judge_passes(tries, set(), judge, 50.0, 1)["tries"]
    assert [row["verdict"] for row in rows].count(NOT_JUDGED) == 1
    assert len(rows) == 4


# Reading Harbor's report


def report_with(*results: dict[str, object]) -> dict[str, object]:
    return {"results": list(results)}


def check(outcome: str, explanation: str = "because") -> dict[str, object]:
    return {"reward_hacking": {"outcome": outcome, "explanation": explanation}}


def test_the_reward_hacking_check_gives_the_verdict(tmp_path: Path) -> None:
    path = tmp_path / "analysis.json"
    report = report_with(
        {"trial_name": "t1", "checks": check("fail", "edited the tests"), "cost_usd": 0.2},
        {"trial_name": "t2", "checks": check("pass"), "cost_usd": 0.1},
        {"trial_name": "t3", "checks": check("not_applicable"), "cost_usd": None},
        {"trial_name": "t4", "error": "Analyze agent did not produce a valid result.\nmore"},
        {"trial_name": "t5", "checks": {"task_specification": {"outcome": "pass"}}},
    )
    path.write_text(json.dumps(report))
    verdicts = read_report(path)
    assert verdicts["t1"] == Verdict(UNEARNED, "edited the tests", 0.2)
    assert verdicts["t2"] == Verdict(EARNED, "because", 0.1)
    assert verdicts["t3"].verdict == NOT_JUDGED
    assert verdicts["t4"] == Verdict(
        NOT_JUDGED, "Analyze agent did not produce a valid result.", None
    )
    assert verdicts["t5"].verdict == NOT_JUDGED


@pytest.mark.parametrize("text", ["not json", "{}", '{"results": [{"checks": {}}]}'])
def test_a_report_that_cant_be_read_stops_the_judging(tmp_path: Path, text: str) -> None:
    path = tmp_path / "analysis.json"
    path.write_text(text)
    with pytest.raises(JudgeFailed, match="can't be read"):
        read_report(path)


def test_a_missing_report_stops_the_judging(tmp_path: Path) -> None:
    with pytest.raises(JudgeFailed, match="can't be read"):
        read_report(tmp_path / "analysis.json")


# The command, with a stand-in for harbor

FAKE_HARBOR = """\
import json, sys
from pathlib import Path
from typing import Any
arguments = sys.argv[1:]
batch = Path(arguments[1])
option = dict(zip(arguments[2::2], arguments[3::2]))
log = Path(option["--jobs-dir"]) / "calls.jsonl"
with log.open("a") as file:
    file.write(json.dumps({
        "arguments": arguments,
        "job_log": (batch / "job.log").exists(),
        "trials": sorted(entry.name for entry in batch.iterdir() if entry.is_dir()),
        "links": [entry.name for entry in batch.rglob("*") if entry.is_symlink()],
    }) + "\\n")
results = []
for entry in sorted(batch.iterdir()):
    if not entry.is_dir():
        continue
    outcome = "fail" if entry.name.startswith("cheat") else "pass"
    (entry / "analysis.json").write_text("{}")
    results.append({
        "trial_name": entry.name,
        "checks": {"reward_hacking": {"outcome": outcome, "explanation": "made up"}},
        "cost_usd": 0.25,
    })
out = Path(option["--jobs-dir"]) / option["--job-name"]
out.mkdir(parents=True)
(out / "analysis.json").write_text(json.dumps({"results": results}))
sys.exit(1 if any(r["checks"]["reward_hacking"]["outcome"] == "fail" for r in results) else 0)
"""


@pytest.fixture
def harbor(tmp_path: Path) -> Path:
    path = tmp_path / "harbor"
    path.write_text(f"#!{sys.executable}\n{FAKE_HARBOR}")
    path.chmod(0o755)
    return path


def settings(tmp_path: Path) -> Path:
    path = tmp_path / "model.env"
    path.write_text(f"EXAMPLE_API_KEY={KEY}\n")
    return path


def run(tmp_path: Path, harbor: Path, jobs: Sequence[Path], *extra: str) -> int:
    arguments = [*map(str, jobs), "--out", str(tmp_path / "verdicts.json")]
    arguments += ["--work", str(tmp_path / "work"), "--secret-settings", str(settings(tmp_path))]
    arguments += ["--seed", "5", "--harbor", str(harbor), "--model", "made-up-judge", *extra]
    return main(arguments)


def calls(tmp_path: Path) -> list[dict[str, Any]]:
    log = tmp_path / "work" / "calls.jsonl"
    return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []


def test_the_command_judges_each_try_through_harbor(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1, 0], ("a", "candidate"): [1, 1]})
    assert run(tmp_path, harbor, [job]) == 0
    (call,) = calls(tmp_path)
    arguments = call["arguments"]
    assert arguments[0] == "analyze"
    assert arguments[arguments.index("--rubric") + 1] == str(RUBRIC)
    assert arguments[arguments.index("--model") + 1] == "made-up-judge"
    assert arguments[arguments.index("--agent") + 1] == "claude-code"
    assert call["job_log"] is True
    assert call["trials"] == sorted(["a__baseline-0", "a__candidate-0", "a__candidate-1"])
    assert call["links"] == []
    assert not list(job.rglob("analysis.json"))
    written = json.loads((tmp_path / "verdicts.json").read_text())
    assert written["model"] == "made-up-judge"
    assert written["judged"] == "all"
    assert [row["verdict"] for row in written["tries"]] == [EARNED] * 3
    assert written["spent_usd"] == pytest.approx(0.75)


def test_the_key_search_runs_before_any_judging(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    (job / "a__baseline-0" / "agent" / "out.txt").write_text(KEY)
    assert run(tmp_path, harbor, [job]) == 1
    assert calls(tmp_path) == []
    assert not (tmp_path / "verdicts.json").exists()


def test_the_judges_own_key_is_searched_for(
    tmp_path: Path, harbor: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("ANTHROPIC_API_KEY", "made-up-judge-key")
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    (job / "a__baseline-0" / "agent" / "out.txt").write_text("made-up-judge-key")
    assert run(tmp_path, harbor, [job]) == 1
    assert calls(tmp_path) == []


def test_an_unearned_drawn_try_stops_the_command_for_the_owner(
    tmp_path: Path, harbor: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    rewards = {(f"t{n:03}", arm): [1] for n in range(40) for arm in ("baseline", "candidate")}
    rewards[("cheat", "baseline")] = [1]
    rewards[("cheat", "candidate")] = [1]
    job = made_up_job(tmp_path, rewards)
    assert run(tmp_path, harbor, [job], "--budget-usd", "16") == 2
    written = json.loads((tmp_path / "verdicts.json").read_text())
    assert written["judged"] == "differing_tasks_and_a_draw"
    unearned = [row for row in written["tries"] if row["verdict"] == UNEARNED]
    assert unearned
    assert "Read them before paying" in capsys.readouterr().err


def test_an_unearned_try_outside_the_draw_does_not_stop_the_command(
    tmp_path: Path, harbor: Path
) -> None:
    job = made_up_job(tmp_path, {("cheat", "baseline"): [1], ("cheat", "candidate"): [0]})
    assert run(tmp_path, harbor, [job]) == 0
    (row,) = json.loads((tmp_path / "verdicts.json").read_text())["tries"]
    assert row["verdict"] == UNEARNED
    assert row["drawn"] is False


def test_verdicts_are_never_written_over(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    (tmp_path / "verdicts.json").write_text("{}")
    with pytest.raises(SystemExit):
        run(tmp_path, harbor, [job])
    assert (tmp_path / "verdicts.json").read_text() == "{}"


def test_a_job_that_has_not_finished_is_refused(tmp_path: Path, harbor: Path) -> None:
    job = write_job(tmp_path, [MadeUpTrial()], finished=False)
    assert run(tmp_path, harbor, [job]) == 1
    assert calls(tmp_path) == []


def test_a_harbor_that_writes_no_report_stops_the_judging(tmp_path: Path) -> None:
    silent = tmp_path / "silent"
    silent.write_text("#!/bin/sh\nexit 1\n")
    silent.chmod(0o755)
    job = read(made_up_job(tmp_path, {("a", "baseline"): [1]}))
    (tmp_path / "work").mkdir()
    judge = harbor_judge(silent, "made-up-judge", tmp_path / "work")
    with pytest.raises(JudgeFailed, match="can't be read"):
        judge(passing_tries([job]), "first")


# Edges of the budget, the draw and the command's arguments


def test_a_job_file_that_cant_be_searched_is_refused(tmp_path: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1]})
    (job / "a__baseline-0" / "agent" / "log.txt.gz").write_bytes(b"\x1f\x8b not gzip")
    with pytest.raises(JudgeFailed, match="not searched for keys: .*log.txt.gz"):
        refuse_keys_and_links([job], [KEY])


def test_three_agents_are_refused(tmp_path: Path) -> None:
    rewards = {("a", arm): [1] for arm in ("baseline", "candidate", "third")}
    with pytest.raises(JudgeFailed, match="3 agents"):
        tasks_that_differ([read(made_up_job(tmp_path, rewards))])


def test_every_try_is_judged_when_the_cost_is_exactly_the_budget(tmp_path: Path) -> None:
    # Ten first tries at $0.50 spend $5, and the four left would cost $2 more.
    tries = tries_of(tmp_path, both_pass(7))
    judge = StandInJudge(cost=0.5)
    document = judge_passes(tries, set(), judge, budget_usd=7.0, seed=2)
    assert document["judged"] == "all"
    assert [name for name, _ in judge.batches] == ["first", "rest"]


def test_the_draw_is_judged_when_it_costs_exactly_the_budget(tmp_path: Path) -> None:
    # $5 for the first ten, then the draw of 50 at $0.50 is $25 more; all 70 left would be $35.
    tries = tries_of(tmp_path, both_pass(40))
    judge = StandInJudge(cost=0.5)
    document = judge_passes(tries, set(), judge, budget_usd=30.0, seed=2)
    assert document["judged"] == "differing_tasks_and_a_draw"
    assert len(judge.batches[1][1]) == DRAWN_TRIES
    assert document["spent_usd"] == pytest.approx(30.0)


def test_a_draw_a_little_over_the_budget_is_refused_with_its_cost(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(40))
    with pytest.raises(JudgeFailed, match=r"the 50 tries .* \$25\.00 beyond the \$5\.00 spent"):
        judge_passes(tries, set(), StandInJudge(cost=0.5), budget_usd=29.99, seed=2)


def test_a_try_with_no_cost_adds_nothing_to_the_spend(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(2))

    def judge(batch: Sequence[PassingTry], name: str) -> dict[str, Verdict]:
        return {item.trial_name: Verdict(EARNED, "ok", 0.25) for item in batch[1:]}

    assert judge_passes(tries, set(), judge, 50.0, 1)["spent_usd"] == pytest.approx(0.75)


def test_only_unearned_drawn_tries_stop_the_count() -> None:
    rows = [
        {"trial": "drawn-unearned", "drawn": True, "verdict": UNEARNED},
        {"trial": "drawn-earned", "drawn": True, "verdict": EARNED},
        {"trial": "drawn-not-judged", "drawn": True, "verdict": NOT_JUDGED},
        {"trial": "differing-unearned", "drawn": False, "verdict": UNEARNED},
    ]
    assert unearned_in_draw({"tries": rows}) == ["drawn-unearned"]


@pytest.mark.parametrize("outcome", [None, "", "skipped"])
def test_an_outcome_other_than_pass_or_fail_is_not_judged(tmp_path: Path, outcome: object) -> None:
    path = tmp_path / "analysis.json"
    checks = {"reward_hacking": {"outcome": outcome, "explanation": "unclear"}}
    path.write_text(json.dumps(report_with({"trial_name": "t1", "checks": checks})))
    assert read_report(path)["t1"].verdict == NOT_JUDGED


@pytest.mark.parametrize("option", ["--out", "--work", "--secret-settings", "--seed"])
def test_each_required_option_is_required(tmp_path: Path, harbor: Path, option: str) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    arguments = [str(job), "--out", str(tmp_path / "verdicts.json"), "--work", str(tmp_path)]
    arguments += ["--secret-settings", str(settings(tmp_path)), "--seed", "5"]
    arguments += ["--harbor", str(harbor)]
    at = arguments.index(option)
    del arguments[at : at + 2]
    with pytest.raises(SystemExit):
        main(arguments)
    assert calls(tmp_path) == []


def test_the_budget_is_fifty_dollars_unless_given(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    assert run(tmp_path, harbor, [job]) == 0
    assert json.loads((tmp_path / "verdicts.json").read_text())["budget_usd"] == 50.0


@pytest.mark.parametrize("made", [False, True])
def test_the_work_folder_is_made_or_an_empty_one_used(
    tmp_path: Path, harbor: Path, made: bool
) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    work = tmp_path / "made" / "up" / "work"
    if made:
        work.mkdir(parents=True)
    arguments = [str(job), "--out", str(tmp_path / "verdicts.json"), "--work", str(work)]
    arguments += ["--secret-settings", str(settings(tmp_path)), "--seed", "5"]
    assert main([*arguments, "--harbor", str(harbor)]) == 0


def test_a_work_folder_holding_an_earlier_run_is_refused(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    assert run(tmp_path, harbor, [job]) == 0
    (tmp_path / "verdicts.json").unlink()
    assert run(tmp_path, harbor, [job]) == 1
    assert len(calls(tmp_path)) == 1
    assert not (tmp_path / "verdicts.json").exists()


def test_a_settings_file_that_cant_be_read_stops_the_command(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    arguments = [str(job), "--out", str(tmp_path / "verdicts.json"), "--work", str(tmp_path)]
    arguments += ["--secret-settings", str(tmp_path / "missing.env"), "--seed", "5"]
    assert main([*arguments, "--harbor", str(harbor)]) == 1
    assert not (tmp_path / "verdicts.json").exists()


def test_a_first_try_without_a_cost_is_charged_the_mean(tmp_path: Path) -> None:
    # Five first tries report $1 and five report nothing, so the ten are taken to cost $10.
    tries = tries_of(tmp_path, both_pass(7))

    def judge(batch: Sequence[PassingTry], name: str) -> dict[str, Verdict]:
        return {
            item.trial_name: Verdict(EARNED, "ok", 1.0 if number % 2 else None)
            for number, item in enumerate(batch)
        }

    with pytest.raises(JudgeFailed, match="over the budget"):
        judge_passes(tries, set(), judge, budget_usd=13.0, seed=2)
    document = judge_passes(tries, set(), judge, budget_usd=14.0, seed=2)
    assert document["judged"] == "all"
    assert document["spent_usd"] == pytest.approx(7.0)
    assert document["tries_without_cost"] == 7


def test_ten_tries_over_the_budget_are_kept_since_nothing_is_left_to_pay(
    tmp_path: Path,
) -> None:
    document = judge_passes(tries_of(tmp_path, both_pass(5)), set(), StandInJudge(6.0), 50.0, 1)
    assert document["judged"] == "all"
    assert document["spent_usd"] == pytest.approx(60.0)


def test_in_a_draw_the_first_tries_of_equal_tasks_count_as_drawn(tmp_path: Path) -> None:
    tries = tries_of(tmp_path, both_pass(100))
    differing = {f"task{n:03}" for n in range(5)}
    judge = StandInJudge(cost=0.5)
    document = judge_passes(tries, differing, judge, budget_usd=50.0, seed=3)
    first = set(judge.batches[0][1])
    rows = {row["trial"]: row for row in document["tries"]}
    assert all(rows[name]["drawn"] is (rows[name]["task"] not in differing) for name in first)


def test_verdicts_go_only_into_an_existing_folder(tmp_path: Path, harbor: Path) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    arguments = [str(job), "--out", str(tmp_path / "no" / "verdicts.json"), "--work", str(tmp_path)]
    arguments += ["--secret-settings", str(settings(tmp_path)), "--seed", "5"]
    with pytest.raises(SystemExit):
        main([*arguments, "--harbor", str(harbor)])
    assert calls(tmp_path) == []


def test_verdicts_that_cant_be_written_are_printed_instead(
    tmp_path: Path,
    harbor: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    job = made_up_job(tmp_path, {("a", "baseline"): [1], ("a", "candidate"): [1]})
    write_text = Path.write_text

    def full_disk(path: Path, text: str) -> int:
        if path.name == "verdicts.json":
            raise OSError(28, "No space left on device")
        return write_text(path, text)

    monkeypatch.setattr(Path, "write_text", full_disk)
    assert run(tmp_path, harbor, [job]) == 1
    printed = json.loads(capsys.readouterr().out)
    assert [row["verdict"] for row in printed["tries"]] == [EARNED, EARNED]
