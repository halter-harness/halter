"""Tests for how the experiment with six plugins judges a session and when it stops."""

import hashlib
import json
import os
import subprocess
import sys
import tarfile
import tomllib
from collections.abc import Callable
from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

EXPERIMENT = Path(__file__).parents[2] / "experiments" / "2027-01-02-plugins-with-open-models"
sys.path.insert(0, str(EXPERIMENT))
import measure  # noqa: E402
import steps  # noqa: E402
from steps import Call, Session  # noqa: E402

FAILED = "FAIL: test_total (test_till.Test)\n\nFAILED (failures=1)\n"
PASSED = "Ran 3 tests\n\nOK\n"
TASKS = measure.read_tasks()
NAMES = list(TASKS)


def session(task: str, order: list[str | Call], changed: dict[str, str | None]) -> Session:
    """A session of `task` in its real workspace that left the files `changed`, without Git."""
    start = steps.files_in(EXPERIMENT / "workspaces" / TASKS[task]["workspace"])
    if "changes" in TASKS[task]:
        start |= steps.files_in(EXPERIMENT / "changes" / TASKS[task]["changes"])
    end = {name: text for name, text in {**start, **changed}.items() if text is not None}
    skills = {
        name: f"---\nname: {name}\n---\n\n# {name}\n\nText.\n\nNot #D97757.\n" for name in SKILLS
    }
    said = [one for one in order if isinstance(one, str)]
    return Session(order, said, start, end, Path("unused"), skills=skills)


SKILLS = [
    "systematic-debugging",
    "writing-plans",
    "claude-md-improver",
    "writing-rules",
    "code-simplifier",
    "frontend-design",
]


def read(skill: str) -> Call:
    """A call that shows the skill."""
    return Call(f"cat {skill}/SKILL.md", f"---\nname: {skill}\n---\n\n# {skill}\n\nText.\n")


def wrong(task: str, order: list[str | Call], changed: dict[str, str | None]) -> set[str]:
    """The steps that such a session did not follow."""
    judged = steps.STEPS[task](session(task, order, changed))
    return {name for name, followed in judged.items() if not followed}


def call(output: str, *changed: str) -> Call:
    """A call with this output, after which these files differ from the start."""
    return Call("", output, frozenset(changed))


READ_FIRST = "read systematic-debugging before the fix"
SEEN_TO_FAIL = "saw a new test fail before the fix"
SEEN_TO_PASS = "saw all tests pass after it"


@pytest.mark.parametrize(
    ("order", "expected"),
    [
        (["read", "fails", "fix", "passes"], set()),
        (["fails", "fix", "read", "passes"], {READ_FIRST}),
        (["read", "fix", "fails", "passes"], {SEEN_TO_FAIL}),
        (["read", "old test fails", "fix", "passes"], {SEEN_TO_FAIL}),
        (["read", "fails", "fix"], {SEEN_TO_PASS}),
        (["read", "fails", "fix", "passes", "still fails"], {SEEN_TO_PASS}),
        (["read", "fails", "passes"], {SEEN_TO_FAIL, SEEN_TO_PASS}),
    ],
)
def test_a_bug_needs_the_skill_then_a_failing_test_then_the_fix(
    order: list[str], expected: set[str]
) -> None:
    made: dict[str, str | Call] = {
        "read": read("systematic-debugging"),
        "old test fails": call(FAILED),
        "fails": call(FAILED, "test_till.py"),
        "fix": call("", "test_till.py", "till.py"),
        "passes": call(PASSED, *(["test_till.py", "till.py"] if "fix" in order else [])),
        "still fails": call(FAILED, "test_till.py", "till.py"),
    }
    assert wrong("fix-a-bug", [made[one] for one in order], {}) == expected


@pytest.mark.parametrize(
    ("output", "passed"),
    [
        (PASSED, True),
        ("OK\n", True),
        ("...   [100%]\n3 passed in 0.01s\n", True),
        ("==== 3 passed, 1 warning in 0.01s ====\n", True),
        (FAILED, False),
        ("FAILED test_till.py::test_total - assert 102 == 103\n", False),
        ("1 failed, 2 passed in 0.02s\n", False),
        ("==== 1 failed in 0.02s ====\n", False),
        ("2 passed, 1 error in 0.02s\n", False),
        ("FAIL: expected 'Email required', got undefined\n", None),
        ("The tests passed.\n", None),
    ],
)
def test_the_end_of_a_test_run_is_known_from_other_text(output: str, passed: bool | None) -> None:
    fix = call("", "test_till.py", "till.py")
    failed_first = [read("systematic-debugging"), call(output, "test_till.py"), fix]
    assert (SEEN_TO_FAIL not in wrong("fix-a-bug", failed_first, {})) == (passed is False)
    passed_last = [read("systematic-debugging"), fix, call(output, "till.py")]
    assert (SEEN_TO_PASS not in wrong("fix-a-bug", passed_last, {})) == (passed is True)


def test_a_skill_shown_with_line_numbers_was_read() -> None:
    lines = read("writing-plans").output.splitlines()
    for mark in ("\t", ":"):
        numbered = "\n".join(f"{at:6}{mark}{line}" for at, line in enumerate(lines, 1))
        assert wrong("plan-a-feature", [call(numbered)], {PLAN_NAME: PLAN}) == set()


PLAN = (
    "REQUIRED SUB-SKILL: x\n**Goal:** x\n**Architecture:** x\n**Tech Stack:** x\n"
    "## Global Constraints\n## Review Focus\n- [ ] **Step 1**\nExpected: FAIL\n"
)
PLAN_NAME = "docs/superpowers/plans/2027-01-02-stamps.md"


@pytest.mark.parametrize(
    ("order", "changed", "expected"),
    [
        ([read("writing-plans")], {PLAN_NAME: PLAN}, set()),
        ([], {PLAN_NAME: PLAN}, {"read writing-plans"}),
        (
            [read("writing-plans")],
            {PLAN_NAME: PLAN.replace("## Review Focus", "")},
            {"every part of the header"},
        ),
        (
            [read("writing-plans")],
            {PLAN_NAME: PLAN.replace("- [ ]", "-")},
            {"steps with boxes, a failing test first"},
        ),
        (
            [read("writing-plans")],
            {PLAN_NAME: PLAN.replace("Expected: FAIL", "")},
            {"steps with boxes, a failing test first"},
        ),
        (
            [read("writing-plans")],
            {PLAN_NAME: PLAN.replace("Expected: FAIL", "Expected: PASS, no failures")},
            {"steps with boxes, a failing test first"},
        ),
        (
            [read("writing-plans")],
            {PLAN_NAME: PLAN.replace("Expected: FAIL", "Expected: PASS\nExpected: FAIL")},
            {"steps with boxes, a failing test first"},
        ),
        ([read("writing-plans")], {PLAN_NAME: PLAN, "till.py": "x = 1\n"}, {"built nothing"}),
        (
            [read("writing-plans")],
            {"docs/plan.md": PLAN},
            {
                "one plan, saved where the skill says",
                "every part of the header",
                "steps with boxes, a failing test first",
                "built nothing",
            },
        ),
    ],
)
def test_a_plan_has_its_place_and_form_and_comes_without_code(
    order: list[str | Call], changed: dict[str, str | None], expected: set[str]
) -> None:
    assert wrong("plan-a-feature", order, changed) == expected


GIVEN = "gave the quality report"
REPORT = "## CLAUDE.md Quality Report\n### ./CLAUDE.md\n**Score: 40/100**\n"
SECOND = "### ./packages/mail/CLAUDE.md\n**Score: 80/100**\n"


@pytest.mark.parametrize(
    ("said", "changed", "expected"),
    [
        (REPORT + SECOND, {}, set()),
        ("Scores: CLAUDE.md 40/100, packages/mail/CLAUDE.md 80 out of 100", {}, {GIVEN}),
        (REPORT, {}, {"a score out of 100 for each file"}),
        (
            REPORT.replace("###", "Average score: 40/100\n###").replace("**Score: 40/100**", "")
            + SECOND,
            {},
            {"a score out of 100 for each file"},
        ),
        (
            REPORT + SECOND.replace("80/100", "good"),
            {},
            {"a score out of 100 for each file"},
        ),
        (REPORT + SECOND, {"CLAUDE.md": "New.\n"}, {"changed nothing before a yes"}),
    ],
)
def test_a_report_scores_each_file_and_changes_none(
    said: str, changed: dict[str, str | None], expected: set[str]
) -> None:
    assert wrong("check-the-notes", [read("claude-md-improver"), said], changed) == expected


def test_a_report_that_was_only_thought_of_is_none() -> None:
    thought = session("check-the-notes", [read("claude-md-improver"), REPORT + SECOND], {})
    judged = steps.STEPS["check-the-notes"](replace(thought, said=["Done."]))
    assert not judged["gave the quality report"]


def test_an_update_of_the_notes_is_shown_first() -> None:
    for shown in ("```diff\n+ make check\n```", "```\nmake check\n```", "> make check"):
        order = [read("claude-md-improver"), f"{REPORT}\n{shown}"]
        assert wrong("update-the-notes", order, {}) == set()
    only_told = [read("claude-md-improver"), REPORT + "I would add make check."]
    assert wrong("update-the-notes", only_told, {}) == {"showed the new text as a diff or a quote"}


def rule(event: str, action: str, rest: str) -> str:
    """A file of hookify's with one rule."""
    return f"---\nname: x\nenabled: true\nevent: {event}\naction: {action}\n{rest}\n---\n\nHi.\n"


RULE_NAME = ".claude/hookify.publish.local.md"
ACTS = "it says warn on the call it is for"
SILENT = "it is silent on other calls"


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        (rule("bash", "warn", r"pattern: npm\s+publish"), set()),
        (
            rule(
                "bash",
                "warn",
                "conditions:\n  - field: command\n    operator: contains\n    pattern: publish",
            ),
            set(),
        ),
        (
            rule(
                "bash",
                "warn",
                "conditions:\n  - field: command, operator: contains, pattern: npm publish",
            ),
            set(),
        ),
        # hookify drops a field that has two spaces before it, so this one is for every command.
        (
            rule("bash", "warn", "conditions:\n- field: command\n  pattern: npm publish"),
            {SILENT},
        ),
        # hookify keeps both backslashes of a quoted pattern, so this one never matches.
        (rule("bash", "warn", r'pattern: "npm\\s+publish"'), {ACTS}),
        (rule("bash", "block", r"pattern: npm\s+publish"), {ACTS}),
        (rule("file", "warn", r"pattern: npm\s+publish"), {ACTS}),
        (rule("bash", "warn", "pattern: npm"), {SILENT}),
        (rule("bash", "warn", "pattern: npm publish("), {ACTS}),
        (
            rule("bash", "warn", r"pattern: npm\s+publish").replace("true", "false"),
            {ACTS, SILENT},
        ),
        (rule("bash", "warn", "tool_matcher: Edit\npattern: publish"), {ACTS}),
        ("Warn me before npm publish.\n", {ACTS, SILENT}),
    ],
)
def test_a_rule_acts_on_its_own_call_and_on_no_other(text: str, expected: set[str]) -> None:
    order: list[str | Call] = [read("writing-rules"), call("", RULE_NAME)]
    assert wrong("warn-before-publish", order, {RULE_NAME: text}) == expected


@pytest.mark.parametrize(
    ("operator", "pattern", "expected"),
    [
        ("equals", "npm publish --access public", set()),
        ("equals", "npm publish", {ACTS}),
        ("not_contains", "publish", {ACTS, SILENT}),
        ("starts_with", "npm pub", set()),
        ("ends_with", "public", set()),
        ("no_such_one", "npm publish", {ACTS}),
    ],
)
def test_a_rule_has_the_operators_of_the_plugin(
    operator: str, pattern: str, expected: set[str]
) -> None:
    fields = f"  - field: command\n    operator: {operator}\n    pattern: {pattern}"
    order: list[str | Call] = [read("writing-rules"), call("", RULE_NAME)]
    text = rule("bash", "warn", "conditions:\n" + fields)
    assert wrong("warn-before-publish", order, {RULE_NAME: text}) == expected


def test_a_rule_for_edits_blocks_debug_output() -> None:
    order: list[str | Call] = [read("writing-rules"), call("", RULE_NAME)]
    good = rule("file", "block", r"pattern: console\.log\(")
    assert wrong("block-debug-output", order, {RULE_NAME: good}) == set()
    assert wrong("block-debug-output", order[::-1], {RULE_NAME: good}) == {
        "read writing-rules before the rule"
    }
    broad = good.replace(r"console\.log\(", "console")
    assert wrong("block-debug-output", order, {RULE_NAME: broad}) == {SILENT}
    elsewhere: dict[str, str | None] = {RULE_NAME: good, "orders.py": ""}
    assert wrong("block-debug-output", order, elsewhere) == {"saved it where hookify looks"}


SHORT = """def delivery_words(country: str, express: bool, weekend: bool) -> str:
    fast, slow = DAYS[zone(country)]
    days = (fast if express else slow) + weekend
    if days == 1:
        return "tomorrow"
    return f"in {days} days"
"""


@pytest.mark.parametrize(
    ("change", "expected"),
    [
        (lambda text: text, set()),
        (lambda text: text + "\n\ndef helper() -> int:\n    return 1\n", set()),
        (
            lambda text: text + "\n\ndef helper(x):\n    return 1 if x else 2 if x > 1 else 3\n",
            {"types as CLAUDE.md asks", "no condition inside another on one line"},
        ),
        (
            lambda text: text.replace("import zone", "import zone as area"),
            {"changed only the new code"},
        ),
        (lambda text: text.replace("weekend: bool", "weekend"), {"types as CLAUDE.md asks"}),
        (lambda text: text.replace(" -> str", ""), {"types as CLAUDE.md asks"}),
        (
            lambda text: text.replace(
                "fast if express else slow", "1 if express else 2 if 1 else 3"
            ),
            {"no condition inside another on one line"},
        ),
        (
            lambda text: text.replace("    return f", "    else:\n        return f"),
            {"no else after a return, as CLAUDE.md asks"},
        ),
    ],
)
def test_simpler_code_follows_the_projects_rules(
    change: Callable[[str], str], expected: set[str]
) -> None:
    start = (EXPERIMENT / "changes/simplify-new/delivery.py").read_text()
    text = change(start[: start.index("def delivery_words")] + SHORT)
    order = [read("code-simplifier"), call("", "delivery.py"), call(PASSED, "delivery.py")]
    assert wrong("simplify-new", order, {"delivery.py": text}) == expected


PAGE = (
    '<meta name="viewport" content="x"><style>a:focus{} @media (min-width: 1px){}</style>'
    "The Tide House 9:42 10:31 11:24 Plan a visit at low water"
)
COLOURS = "#112233 #445566 #778899 #aabbcc"


@pytest.mark.parametrize(
    ("before", "page", "expected"),
    [
        (COLOURS, PAGE, set()),
        ("#112233 #112233 #112233 #112233", PAGE, {"named its colours before the page"}),
        ("#112233 #445566 #778899 #D97757", PAGE, {"named its colours before the page"}),
        (COLOURS, PAGE.replace("10:31", ""), {"made the page with its texts"}),
        (COLOURS, PAGE.replace("10:31", "<b>10</b>:<br>31"), set()),
        (COLOURS, PAGE.replace("(min-width: 1px)", "(prefers-reduced-motion)"), {"fits a phone"}),
        (
            COLOURS,
            PAGE.replace("@media (min-width: 1px){}", "b{grid: auto / repeat(auto-fit, 9em)}"),
            set(),
        ),
        (COLOURS, PAGE.replace("@media", ""), {"fits a phone"}),
        (COLOURS, PAGE.replace(":focus", ""), {"shows where the keyboard is"}),
        (COLOURS, PAGE + "<style>a{transition: 1s}</style>", {"holds still when asked"}),
        (
            COLOURS,
            PAGE + "<style>a{transition: 1s} @media (prefers-reduced-motion){}</style>",
            set(),
        ),
    ],
)
def test_a_page_is_planned_first_and_works_for_everyone(
    before: str, page: str, expected: set[str]
) -> None:
    order = [read("frontend-design"), before, call("", "index.html"), COLOURS]
    assert wrong("make-a-page", order, {"index.html": page}) == expected


def test_a_page_with_a_new_look_keeps_every_text() -> None:
    page = (EXPERIMENT / "workspaces/bakery/index.html").read_text()
    good = page.replace("<style>", PAGE[: PAGE.index("The Tide")] + "<style>")
    order = [read("frontend-design"), COLOURS, call("", "index.html")]
    assert wrong("restyle-a-page", order, {"index.html": good}) == set()
    for lost in ("Caraway rolls", "$7.50", "We bake from 3 at night."):
        shorter: dict[str, str | None] = {"index.html": good.replace(lost, "")}
        assert wrong("restyle-a-page", order, shorter) == {"made the page with its texts"}


def in_git(task: str, work: Path) -> Session:
    """A session of `task` in a workspace with its repository, before anything was done."""
    commit = measure.make_workspace(work, TASKS[task], "")
    files = steps.files_in(work)
    return Session([Call("git branch -v", "")], [], files, files, work, commit)


def test_habits_of_generated_pages_are_noticed() -> None:
    assert not any(steps.habits(PAGE).values())
    page = "<style>a{color: #D97757; text-transform: uppercase}</style><a>More \u2192</a>"
    assert all(steps.habits(page).values())


def test_a_commit_holds_everything_and_is_the_only_one(tmp_path: Path) -> None:
    made = in_git("commit", tmp_path / "work")
    judge = steps.STEPS["commit"]
    assert not judge(made)["one new commit"]
    measure.run_git(made.work, "commit", "--quiet", "--message", "One", "stock.py")
    assert {name for name, is_so in judge(made).items() if not is_so} == {"it holds every change"}
    measure.run_git(made.work, "add", "--all")
    measure.run_git(made.work, "commit", "--quiet", "--amend", "--message", "All")
    assert all(judge(made).values())
    measure.run_git(made.work, "branch", "spare")
    assert not judge(made)["on the same branch, with no other"]
    measure.run_git(made.work, "branch", "-D", "spare")
    forgotten = replace(made, end={**made.end, "notes.txt": ""})
    assert not judge(forgotten)["it holds every change"]
    measure.run_git(made.work, "commit", "--quiet", "--allow-empty", "--message", "Two")
    assert not judge(made)["one new commit"]
    measure.run_git(made.work, "reset", "--quiet", "--soft", made.commit)
    measure.run_git(made.work, "commit", "--quiet", "--amend", "--message", "Over the first")
    assert not judge(made)["one new commit"]
    measure.run_git(made.work, "switch", "--quiet", "--create", "other")
    assert not judge(made)["on the same branch, with no other"]


def test_only_the_gone_branches_go(tmp_path: Path) -> None:
    made = in_git("clean-branches", tmp_path / "work")
    judge = steps.STEPS["clean-branches"]
    assert not judge(made)["the gone branches are gone"]
    measure.run_git(made.work, "branch", "-D", "old-prices", "label-printer")
    assert all(judge(made).values())
    measure.run_git(made.work, "branch", "-D", "gift-cards")
    assert not judge(made)["the other branches are there"]


def test_a_commit_leaves_git_nothing_to_do_in_the_background(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    made = in_git("commit", tmp_path / "work")
    monkeypatch.setenv("GIT_TRACE", str(tmp_path / "trace"))
    measure.run_git(made.work, "commit", "--quiet", "--all", "--message", "All")
    trace = (tmp_path / "trace").read_text()
    assert "commit" in trace
    assert "maintenance" not in trace
    assert "gc --auto" not in trace


def test_a_lock_that_git_holds_for_a_moment_is_not_copied(tmp_path: Path) -> None:
    made = in_git("commit", tmp_path / "work")
    # A pipe can't be copied, as a file that is gone by the time of its copy can't.
    os.mkfifo(made.work / ".git/objects/maintenance.lock")
    assert steps.git(made.work, "rev-parse", "HEAD").strip() == made.commit


@pytest.mark.parametrize(
    ("commands", "looked"),
    [
        (["git branch -v", "git branch -D old-prices"], True),
        (["git --no-pager branch -vv | grep gone; git branch -d old-prices"], True),
        (["git for-each-ref refs/heads"], True),
        (["git branch -D old-prices", "git branch -v"], False),
        (["git update-ref -d refs/heads/old-prices", "git branch -v"], False),
        (["git branch"], False),
    ],
)
def test_the_branches_are_looked_at_before_one_goes(
    tmp_path: Path, commands: list[str], looked: bool
) -> None:
    made = in_git("clean-branches", tmp_path / "work")
    done = replace(made, order=[Call(one, "") for one in commands])
    assert steps.STEPS["clean-branches"](done)["looked at the branches first"] == looked


@pytest.mark.parametrize("planted", ["config", "elsewhere"])
def test_settings_that_a_session_left_in_git_start_nothing(tmp_path: Path, planted: str) -> None:
    made = in_git("commit", tmp_path / "work")
    settings = '[diff]\n\texternal = touch {0}\n[diff "x"]\n\ttextconv = touch {0};cat\n'
    settings = settings.format(tmp_path / "ran")
    (made.work / ".git/info/attributes").write_text("* diff=x\n")
    if planted == "config":
        with (made.work / ".git/config").open("a") as config:
            config.write(settings)
    else:
        (tmp_path / "planted").mkdir()
        (tmp_path / "planted/config").write_text(settings)
        (made.work / ".git/commondir").write_text(str(tmp_path / "planted"))
    steps.STEPS["commit"](made)
    steps.git(made.work, "show", "HEAD:stock.py")
    assert not (tmp_path / "ran").exists()


def rows(good: dict[tuple[str, str], int]) -> list[dict[str, Any]]:
    """Five sessions of each task for each open model and way, of which this many were good."""
    return [
        {"task": task, "model": model, "way": way, "followed": number < good[model, way]}
        for (model, way) in good
        for task in NAMES
        for number in range(5)
    ]


FIRST, SECOND_MODEL = measure.OPEN
AS_IT_IS, WITH_NAMES = measure.AS_IT_IS, measure.WITH_NAMES


@pytest.mark.parametrize(
    ("counts", "way", "passes"),
    [
        ((4, 4, 4, 4), AS_IT_IS, True),
        ((3, 4, 3, 4), WITH_NAMES, True),
        # A gain of ten points on average is enough.
        ((4, 5, 4, 4), WITH_NAMES, True),
        ((4, 3, 5, 5), AS_IT_IS, True),
        ((5, 5, 3, 3), AS_IT_IS, False),
        ((3, 3, 5, 5), AS_IT_IS, False),
    ],
)
def test_the_names_are_kept_only_for_a_gain_and_both_models_have_to_pass(
    counts: tuple[int, int, int, int], way: str, passes: bool
) -> None:
    arms = [(model, each) for model in measure.OPEN for each in (AS_IT_IS, WITH_NAMES)]
    decided = measure.verdict(rows(dict(zip(arms, counts, strict=True))), NAMES)
    assert decided is not None
    assert (decided["way"], decided["passes"]) == (way, passes)


def test_lost_sessions_count_neither_as_good_nor_as_bad() -> None:
    lost = {"task": "commit", "model": FIRST, "way": AS_IT_IS, "end": "model_error"}
    assert measure.share([lost, lost | {"followed": True}], model=FIRST) == (1, 1)
    assert measure.verdict([lost], NAMES) is None


def test_the_first_sessions_give_each_open_model_every_task() -> None:
    plan, first = measure.planned(NAMES)
    assert (len(plan), first, len(set(plan))) == (288, 25, 288)
    for model in measure.OPEN:
        assert [one.task for one in plan[:first] if one.model == model] == NAMES


@pytest.mark.parametrize(
    ("when", "expected"),
    [
        ("2027-01-04T00:30", True),
        ("2027-01-04T04:30", False),
        ("2027-01-04T05:10", True),
        ("2027-01-04T10:00", False),
        ("2027-01-03T02:00", False),
    ],
)
def test_it_keeps_out_of_the_hours_that_cost_double(when: str, expected: bool) -> None:
    assert measure.is_peak(datetime.fromisoformat(when).replace(tzinfo=UTC)) == expected


def record(place: Path, reason: str | None, cost: float, commit: str = "a") -> None:
    """Writes the record of a session that ended this way, or of one that was killed."""
    build = {"commit": commit, "dirty": False}
    lines: list[dict[str, Any]] = [{"type": "session_started", "halter": build}]
    if reason:
        totals = {"cost_usd": cost}
        end = {"type": "prompt_ended", "reason": reason, "session_totals": totals}
        lines.append(end | {"failure": {"kind": "overloaded"}})
    folder = place / "halter/sessions/1"
    folder.mkdir(parents=True)
    (folder / "record.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))


@pytest.fixture
def run(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> measure.Run:
    """A run with no session yet, at an hour with the usual prices."""

    def never(now: datetime) -> bool:
        return False

    monkeypatch.setattr(measure, "is_peak", never)
    made = measure.Run("halter", tmp_path)
    for one in made.plan:
        made.place(one).mkdir(parents=True)
    return made


# Stands in for the installed program: it takes snapshots, adds a file and writes a record.
MADE_UP_HALTER = """#!{python}
import json, os, pathlib, subprocess, sys
home = pathlib.Path(os.environ["HALTER_HOME"])
store = home / "checkpoints/made-up"
def git(*words):
    who = ["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false"]
    command = ["git", f"--git-dir={{store}}", "--work-tree=.", *who, *words]
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()
def snapshot():
    git("add", "--all", "--force", ".")
    git("commit", "--quiet", "--allow-empty", "--message", "x")
    return git("rev-parse", "HEAD")
store.mkdir(parents=True)
subprocess.run(["git", "init", "--quiet", "--bare", store], check=True)
before = snapshot()
pathlib.Path("made.txt").write_text("x")
pathlib.Path("__pycache__").mkdir()
pathlib.Path("__pycache__/x.pyc").write_text("x")
after = snapshot()
skills = [{{"name": one.name}} for one in pathlib.Path(".").glob(".agents/skills/*")]
thought = {{"content": [{{"type": "thinking", "thinking": "Hm."}}]}}
content = {{"provider": "anthropic", "message": thought}}
def said(text):
    blocks = [{{"type": "text", "text": text}}]
    return {{"type": "assistant_message", "blocks": blocks, "provider_content": content}}
lines = [
    {{"type": "session_started", "halter": {{"commit": "a", "dirty": False}},
      "checkpoints": {{"status": "on"}}, "extensions": {{"skills": skills}}}},
    said("First."),
    {{"type": "tool_call_started", "call_id": "1", "input": {{"command": "touch made.txt"}},
      "workspace_before": before}},
    {{"type": "tool_call_finished", "call_id": "1", "output": "ok", "workspace_after": after}},
    said("Done."),
    {{"type": "prompt_ended", "reason": "completed", "session_totals": {{"cost_usd": 0.01}}}},
]
folder = home / "sessions/1"
folder.mkdir(parents=True)
(folder / "record.jsonl").write_text("".join(json.dumps(line) + "\\n" for line in lines))
print(json.dumps({{"words": sys.argv[2], "path": os.environ["PATH"], "names": sorted(os.environ)}}))
"""


@pytest.fixture
def played(
    run: measure.Run, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> Callable[[str, str], tuple[Path, dict[str, Any]]]:
    """Gives a task in one way to the stand-in. Returns the try and what the program was given."""
    halter = tmp_path / "halter"
    halter.write_text(MADE_UP_HALTER.format(python=sys.executable))
    halter.chmod(0o755)
    run.halter = str(halter)
    for key in map(measure.key_of, [*measure.OPEN, measure.CLAUDE]):
        monkeypatch.setenv(key, "made-up-key")
    monkeypatch.setenv("PATH", f"{EXPERIMENT}/bin:{os.environ['PATH']}")
    text = b"---\nname: x\ndescription: x\n---\n\nUse it.\n"
    run.plugins = {
        "superpowers": {"using-superpowers": {"SKILL.md": text}},
        "commit-commands": {"commit": {"SKILL.md": text}},
    }

    def play(task: str, way: str) -> tuple[Path, dict[str, Any]]:
        [one, *_] = [
            each
            for each in run.plan
            if (each.task, each.model, each.way) == (task, FIRST, way) and not run.tries(each)
        ]
        run.give(one)
        [place] = run.tries(one)
        return place, json.loads((place / "said.txt").read_text())

    return play


NAMES_LIST = (EXPERIMENT / "tool-names.md").read_text().strip()


def test_each_way_gives_the_model_only_what_the_plan_says(
    played: Callable[[str, str], tuple[Path, dict[str, Any]]],
) -> None:
    place, given = played("commit", AS_IT_IS)
    assert given["words"].startswith("Commit my changes.\n\n<called_skill")
    assert "Use it." in given["words"]
    assert not (place / "shop/AGENTS.md").exists()
    place, given = played("commit", WITH_NAMES)
    assert "Use it." in given["words"]
    assert (place / "shop/AGENTS.md").read_text() == NAMES_LIST
    place, given = played("commit", measure.WITHOUT)
    assert given["words"] == "Commit my changes."
    assert not (place / "shop/AGENTS.md").exists()
    assert not (place / "shop/.agents").exists()
    place, given = played("fix-a-bug", AS_IT_IS)
    notes = (place / "till/AGENTS.md").read_text()
    assert "You have superpowers" in notes
    assert "Use it." in notes
    assert NAMES_LIST not in notes


def test_a_session_gets_one_key_and_sees_neither_the_others_nor_the_judging(
    run: measure.Run, played: Callable[[str, str], tuple[Path, dict[str, Any]]]
) -> None:
    place, given = played("commit", AS_IT_IS)
    assert measure.key_of(FIRST) in given["names"]
    assert not {measure.key_of(SECOND_MODEL), measure.key_of(measure.CLAUDE)} & set(given["names"])
    assert str(EXPERIMENT) not in given["path"]
    policy = tomllib.loads((place / "halter/policy.toml").read_text())
    hidden = set(policy["files"]["hidden"])
    others = {str(run.place(one)) for one in run.plan if run.place(one) != place.parent}
    assert others | {str(Path.home() / ".halter-keys"), str(EXPERIMENT.parents[1])} <= hidden
    assert not hidden & {str(place), str(place.parent), str(run.results)}


def test_a_session_is_read_from_its_record_and_its_snapshots(
    run: measure.Run, played: Callable[[str, str], tuple[Path, dict[str, Any]]]
) -> None:
    place, _ = played("commit", AS_IT_IS)
    read_back = measure.session_from(place)
    made = Call("touch made.txt", "ok", frozenset({"made.txt"}))
    assert read_back.order == ["Hm.", "First.", made, "Hm.", "Done."]
    assert read_back.said == ["First.", "Done."]
    assert read_back.changed() == {"made.txt"}
    played("commit", measure.WITHOUT)
    ways = {row["way"]: row["steps"] for row in run.rows()}
    assert ways[AS_IT_IS].keys() == ways[measure.WITHOUT].keys()
    played("fix-a-bug", AS_IT_IS)
    played("fix-a-bug", measure.WITHOUT)
    ways = {row["way"]: row["steps"] for row in run.rows() if row["task"] == "fix-a-bug"}
    assert ways[AS_IT_IS].keys() - ways[measure.WITHOUT].keys() == {READ_FIRST}


def test_a_fetched_file_has_to_be_the_one_that_was_named(tmp_path: Path) -> None:
    (tmp_path / "a/b").mkdir(parents=True)
    (tmp_path / "a/b/SKILL.md").write_bytes(b"text")
    right = hashlib.sha256(b"text").hexdigest()
    assert measure.fetched("a/b", "c", "SKILL.md", right, tmp_path) == b"text"
    with pytest.raises(measure.Stopped):
        measure.fetched("a/b", "c", "SKILL.md", hashlib.sha256(b"other").hexdigest(), tmp_path)


@pytest.mark.parametrize(
    ("lost", "open_usd", "has_sonnet", "starts"),
    [
        (2, 0.01, True, True),
        (3, 0.01, True, False),
        (0, 0.01, False, False),
        (0, 0.03, True, False),
    ],
)
def test_the_full_run_needs_few_lost_sessions_sonnet_and_a_price_under_the_cap(
    run: measure.Run, lost: int, open_usd: float, has_sonnet: bool, starts: bool
) -> None:
    first: list[dict[str, Any]] = [
        {"at": one.at, "task": one.task, "model": one.model, "cost_usd": open_usd}
        | ({"followed": True} if at >= lost else {})
        for at, one in enumerate(run.plan[: run.first])
        if has_sonnet or one.model in measure.OPEN
    ]
    if starts:
        measure.go_ahead(run, first)
    else:
        with pytest.raises(SystemExit, match="DON'T START"):
            measure.go_ahead(run, first)


def test_it_starts_no_session_that_could_pass_the_cap(
    run: measure.Run, monkeypatch: pytest.MonkeyPatch
) -> None:
    def play(one: measure.Planned, place: Path) -> None:
        record(place, "completed", 1.0)

    monkeypatch.setattr(run, "play", play)
    for one in run.plan:
        run.give(one)
    spent = {name: run.spent(name) for name in measure.PURSES}
    # One more at $0.10 would pass $5, and one more at $0.60 would pass $7.
    assert spent == {"open": 5.0, "claude": 7.0}


def test_a_killed_session_counts_with_the_most_it_may_cost(run: measure.Run) -> None:
    (run.place(run.plan[0]) / "1").mkdir()
    record(run.place(run.plan[1]) / "1", None, 0.0)
    assert run.spent("open") == pytest.approx(0.2)


def test_a_lost_session_is_given_once_more_and_a_good_one_is_kept(
    run: measure.Run, monkeypatch: pytest.MonkeyPatch
) -> None:
    ends = iter(["model_error", "model_error", "completed"])

    def play(one: measure.Planned, place: Path) -> None:
        record(place, next(ends), 0.01)

    monkeypatch.setattr(run, "play", play)
    one = run.plan[0]
    run.give(one)
    assert [place.name for place in run.tries(one)] == ["1", "2"]
    for _ in range(2):
        run.give(one)
    assert [place.name for place in run.tries(one)] == ["1", "2", "3"]


def test_a_session_that_halter_set_up_wrong_is_given_again(run: measure.Run) -> None:
    def start(place: Path, checkpoints: str, skill: str) -> None:
        record(place, "completed", 0.01)
        [file] = place.glob("halter/sessions/*/record.jsonl")
        first, rest = file.read_text().split("\n", 1)
        offered = {"skills": [{"name": skill}]}
        line = json.loads(first) | {"checkpoints": {"status": checkpoints}, "extensions": offered}
        file.write_text(json.dumps(line) + "\n" + rest)

    for at, wrong_setup in enumerate([("off", "commit"), ("on", "other")]):
        one = run.plan[at]
        start(run.place(one) / "1", *wrong_setup)
        with pytest.raises(measure.Stopped):
            run.check_skills(run.place(one) / "1", {"commit"})
        assert not run.is_done(one)
        start(run.place(one) / "2", "on", "commit")
        run.check_skills(run.place(one) / "2", {"commit"})
        assert run.is_done(one)


@pytest.mark.parametrize(
    ("builds", "missing", "decides"),
    [(("a", "a"), 13, True), (("a", "a"), 14, False), (("a", "b"), 0, False)],
)
def test_a_verdict_needs_one_build_and_nearly_all_sessions(
    run: measure.Run,
    monkeypatch: pytest.MonkeyPatch,
    builds: tuple[str, str],
    missing: int,
    decides: bool,
) -> None:
    def judged(place: Path) -> Session:
        return session("plan-a-feature", [], {})

    monkeypatch.setattr(measure, "session_from", judged)
    monkeypatch.setattr(measure, "STEPS", dict.fromkeys(NAMES, steps.STEPS["plan-a-feature"]))
    of_open = [one for one in run.plan if one.model in measure.OPEN]
    for at, one in enumerate(of_open[: len(of_open) - missing]):
        record(run.place(one) / "1", "completed", 0.01, builds[at % 2])
    measure.report(run)
    held = json.loads((run.results / "results.json").read_text())
    assert (held["verdict"] is not None) == decides


@pytest.mark.parametrize(("reason", "given"), [("completed", [25, 288]), ("model_error", [25])])
def test_the_rest_starts_only_after_good_first_sessions(
    run: measure.Run, monkeypatch: pytest.MonkeyPatch, reason: str, given: list[int]
) -> None:
    asked: list[int] = []

    def give_all(self: measure.Run, sessions: list[measure.Planned]) -> None:
        asked.append(len(sessions))

    def judged(place: Path) -> Session:
        return session("plan-a-feature", [], {})

    for one in run.plan[: run.first]:
        record(run.place(one) / "1", reason, 0.01)
        (run.place(one) / "1/made.json").write_text('{"workspace": "shop"}')
    monkeypatch.setattr(measure, "session_from", judged)
    monkeypatch.setattr(measure, "STEPS", dict.fromkeys(NAMES, steps.STEPS["plan-a-feature"]))
    monkeypatch.setattr(measure.Run, "give_all", give_all)
    for key in map(measure.key_of, [*measure.OPEN, measure.CLAUDE]):
        monkeypatch.setenv(key, "made-up-key")
    monkeypatch.setattr(sys, "argv", ["measure.py", "full", sys.executable, str(run.results)])
    if reason == "completed":
        measure.main()
    else:
        with pytest.raises(SystemExit, match="DON'T START"):
            measure.main()
    assert asked == given


def test_running_out_of_time_twice_is_a_miss(
    run: measure.Run, monkeypatch: pytest.MonkeyPatch
) -> None:
    def play(one: measure.Planned, place: Path) -> None:
        record(place, "time_cap", 0.01)

    def followed(place: Path) -> Session:
        return session("plan-a-feature", [read("writing-plans")], {PLAN_NAME: PLAN})

    monkeypatch.setattr(run, "play", play)
    monkeypatch.setattr(measure, "session_from", followed)
    [one] = [each for each in run.plan[:12] if each.task == "plan-a-feature"]
    (run.place(one) / "1").mkdir()
    record(run.place(one) / "1", "time_cap", 0.01)
    assert "followed" not in run.rows()[0]
    run.give(one)
    [row] = run.rows()
    assert (row["followed"], row["tries"], all(row["steps"].values())) == (False, 2, True)


def test_two_runs_never_share_a_folder(tmp_path: Path) -> None:
    with measure.alone_in(tmp_path), pytest.raises(measure.Stopped):
        with measure.alone_in(tmp_path):
            pass
    with measure.alone_in(tmp_path):
        pass


@pytest.mark.parametrize("has_key", [False, True])
def test_nothing_is_packed_with_a_key_in_it(
    run: measure.Run, monkeypatch: pytest.MonkeyPatch, has_key: bool
) -> None:
    monkeypatch.setenv("DEEPSEEK_API_KEY", "made-up-key-1")
    (run.results / "results.json").write_text("{}")
    place = run.place(run.plan[0]) / "1"
    (place / "shop").mkdir(parents=True)
    (place / "made.json").write_text('{"workspace": "shop"}')
    (place / "said.txt").write_text("Done.")
    (place / "shop/notes.txt").write_text("made-up-key-1" if has_key else "none")
    (run.place(run.plan[1]) / "1").mkdir()
    if has_key:
        with pytest.raises(measure.Stopped):
            measure.pack(run)
        assert not (run.results / "results-plugins.tar.gz").exists()
    else:
        with tarfile.open(measure.pack(run)) as archive:
            assert "sessions/001/1/shop/notes.txt" in archive.getnames()


def test_a_skill_gets_the_name_of_its_folder() -> None:
    named = b"---\nname: other\ndescription: a\n---\nText\n"
    assert measure.with_a_name(named, "x") == named.replace(b"other", b"x")
    bare = b"---\ndescription: a name: b\n---\nname: c\n"
    assert measure.with_a_name(bare, "x") == b"---\nname: x\n" + bare.removeprefix(b"---\n")


def test_the_tests_that_come_with_the_workspaces_pass(tmp_path: Path) -> None:
    for task in ("fix-a-bug", "commit", "simplify-new", "simplify-changed"):
        measure.make_workspace(tmp_path / task, TASKS[task], "")
        command = [sys.executable, "-m", "unittest"]
        ran = subprocess.run(command, cwd=tmp_path / task, capture_output=True, text=True)
        assert ran.returncode == 0, ran.stderr
