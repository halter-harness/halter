//! Tests for the parts of the work on a prompt and what the record says of each.

#[path = "parts/ticks.rs"]
mod ticks;
#[path = "parts/titles.rs"]
mod titles;

use std::collections::BTreeSet;
use std::ops::Range;

use halter_core::checkpoints::CheckpointsOff;
use halter_core::clock::ManualClock;
use halter_core::event::Line;
use halter_core::last_command::{LastCommand, last_command};
use halter_core::parts::{NotPassed, PartFacts, changed_by_command, part_facts, parts_by_checks};
use halter_core::rewind::part_changes::{ChangedFile, PartChanges, part_changes};
use halter_core::session_checkpoints::CheckpointSetup;
use halter_core::steps::{Step, Steps};
use serde_json::{Value, json};

/// Where the record's session works.
const WORKSPACE: &str = "/home/dev/dates";

/// The lines of a session with one prompt, on which `steps` were done.
fn record(steps: &[Vec<Value>]) -> Vec<Line> {
    let first = include_str!("fixtures/record.jsonl").lines().next();
    let first = serde_json::from_str(first.unwrap_or("")).expect("the fixture is a record");
    let mut record: Vec<Line> = vec![first];
    let prompt = json!({"type": "prompt_started", "prompt": 1, "text": "fix the dates"});
    for (seq, line) in (1..).zip([prompt].iter().chain(steps.iter().flatten())) {
        let mut line = line.clone();
        line["seq"] = json!(seq);
        line["parent"] = json!(seq - 1);
        line["ts"] = json!("2026-12-24T00:00:00.000Z");
        record.push(serde_json::from_value(line).expect("the line is one of a record"));
    }
    record
}

fn steps(steps: &[Vec<Value>]) -> Steps {
    Steps::of_prompt(&record(steps).iter().collect::<Vec<_>>(), 1)
}

fn call(name: &str, input: &Value, finished: Value) -> Vec<Value> {
    let mut end = json!({"type": "tool_call_finished", "call_id": "call_1", "status": "completed",
        "output": "", "exit_code": null, "duration_ms": 1, "bytes_left_out": 0});
    let Value::Object(finished) = finished else {
        unreachable!("the end of a call is an object");
    };
    end.as_object_mut()
        .expect("the end is an object")
        .extend(finished);
    vec![
        json!({"type": "tool_call_started", "call_id": "call_1", "name": name, "input": input,
            "before_sha256": null, "after_sha256": null}),
        end,
    ]
}

/// A command that ended with this exit code and printed this.
fn ran(command: &str, exit_code: i32, printed: &str) -> Vec<Value> {
    let output = format!("exit code {exit_code}\n{printed}");
    let end = json!({"output": output, "exit_code": exit_code});
    call("shell", &json!({"command": command}), end)
}

/// A command that ended with this status and no exit code.
fn ended(command: &str, status: &str) -> Vec<Value> {
    call(
        "shell",
        &json!({"command": command}),
        json!({"status": status}),
    )
}

fn edit(path: &str) -> Vec<Value> {
    let input = json!({"path": path, "old_text": "a", "new_text": "b"});
    call("edit", &input, json!({}))
}

/// `step` with these snapshots before and after it.
fn around(mut step: Vec<Value>, before: &str, after: &str) -> Vec<Value> {
    step[0]["workspace_before"] = json!(before);
    step[1]["workspace_after"] = json!(after);
    step
}

const PASSED: &str = "8 passed in 0.05s";
const FAILED: &str = "1 failed, 7 passed in 0.06s";

fn passes(command: &str) -> Vec<Value> {
    ran(command, 0, PASSED)
}

fn fails(command: &str) -> Vec<Value> {
    ran(command, 1, FAILED)
}

/// What the record says of all of `done` as one part.
fn facts(done: &[Vec<Value>]) -> PartFacts {
    let steps = steps(done);
    let all = 0..steps.all().len();
    part_facts(&steps, all)
}

/// The places of the steps of `done` that failed with nothing after them that settles it.
fn not_passed(done: &[Vec<Value>]) -> Vec<usize> {
    let facts = facts(done);
    facts
        .not_passed
        .iter()
        .map(|failure| failure.step)
        .collect()
}

#[test]
fn a_new_part_starts_after_each_round_of_checks() {
    let done = [
        ran("cat dates.py", 0, "import datetime"),
        passes("pytest"),
        ran("ruff check .", 0, "All checks passed!"),
        edit("dates.py"),
        fails("pytest"),
        edit("dates.py"),
        edit("calendar.py"),
    ];
    assert_eq!(parts_by_checks(steps(&done).all()), [0..3, 3..5, 5..7]);
    assert_eq!(parts_by_checks(steps(&[]).all()), [] as [Range<usize>; 0]);
}

#[test]
fn checks_before_any_work_are_in_the_first_part() {
    let done = [fails("pytest"), edit("dates.py"), passes("pytest")];
    assert_eq!(parts_by_checks(steps(&done).all()), [0..3; 1]);
    assert_eq!(parts_by_checks(steps(&done[..1]).all()), [0..1; 1]);
}

#[test]
fn a_command_checks_the_work_when_it_tests_builds_or_lints() {
    for (command, checks) in [
        ("python3 -m pytest -q", true),
        ("cd src && uv run pytest", true),
        ("cargo t", true),
        ("cargo clippy --all-targets", true),
        ("cargo +nightly build", true),
        ("go vet ./...", true),
        ("bun test", true),
        ("npm test", true),
        ("npm run lint", true),
        ("make", true),
        ("npx tsc --noEmit", true),
        ("npx jest dates", true),
        ("poetry run mypy .", true),
        ("python -m ruff check .", true),
        ("eslint src", true),
        ("sed -i s/a/b/ dates.py && go test ./...", true),
        ("cargo add serde", false),
        ("cargo run", false),
        ("go mod tidy", false),
        ("npm install jest", false),
        ("uv pip install ruff", false),
        ("uv run dates.py", false),
        ("npx serve", false),
        ("docker run dates", false),
        ("python3 dates.py", false),
        ("rg pytest", false),
        ("pytest --collect-only -q", false),
        ("npx jest -v", false),
        ("cargo clippy --version", false),
        ("cargo test --no-run", true),
        ("npm ci", false),
        ("npm start", false),
        ("yarn", false),
        ("make clean", false),
        ("make -j 8", true),
        ("make -C web build", true),
        ("make -C web", true),
        ("make -f other.mk clean", false),
        ("make install-deps", false),
        ("make uninstall", false),
        ("make --version", false),
        ("just --list", false),
        ("npm run latest", false),
        ("npm run type-check", true),
        ("npm run docs:lint", true),
        ("tox -e py312", true),
        ("python3 -m unittest tests.a", true),
        ("npx prettier -c .", true),
        ("isort -c .", true),
        ("black -c 'x = 1'", false),
        ("cmake --build .", true),
        ("pre-commit run --all-files", true),
        ("cargo fmt --all --check", true),
        ("cargo fmt", false),
        ("ruff format .", false),
        ("black --check .", true),
        ("npx prettier --write .", false),
        ("pytest -v", true),
        ("cat ruff.toml", false),
    ] {
        let done = [edit("a.py"), ran(command, 0, "done"), edit("b.py")];
        let parts = parts_by_checks(steps(&done).all());
        assert_eq!(parts.len() == 2, checks, "{command}");
    }
}

/// A command in the background that the call with this id starts, and that ends later as `ending`
/// says.
fn job(number: u32, command: &str) -> Vec<Value> {
    let input = json!({"action": "start", "command": command});
    let mut step = call(
        "job",
        &input,
        json!({"output": format!("Job {number} is running.")}),
    );
    let started = json!({"type": "job_started", "job": number, "call_id": "call_1",
        "command": command, "ports": [], "output_file": "outputs/job.txt"});
    step.insert(1, started);
    step
}

/// The wait for the job with this number, which ends meanwhile.
fn wait_for(number: u32, ending: Value, printed: &str) -> Vec<Value> {
    let input = json!({"action": "wait", "job": number});
    let output = format!("Job {number} (make test) ended.\n{printed}");
    let mut step = call("job", &input, json!({"output": output}));
    // The call goes on until the job has ended.
    step.insert(1, job_end(number, ending));
    step
}

fn job_end(number: u32, ending: Value) -> Value {
    let mut end = json!({"type": "job_ended", "job": number, "ran_ms": 1, "output_bytes": 1});
    let Value::Object(ending) = ending else {
        unreachable!("the end of a job is an object");
    };
    end.as_object_mut()
        .expect("the end is an object")
        .extend(ending);
    end
}

#[test]
fn waiting_for_a_check_in_the_background_starts_no_part() {
    let done = [
        edit("dates.py"),
        job(1, "make test"),
        wait_for(1, json!({"ending": "exited", "exit_code": 0}), ""),
        edit("dates.py"),
    ];
    assert_eq!(parts_by_checks(steps(&done).all()), [0..3, 3..4]);
}

#[test]
fn a_command_in_the_background_counts_by_how_its_job_ended() {
    for (ending, has_failed) in [
        (json!({"ending": "exited", "exit_code": 2}), true),
        (
            json!({"ending": "exited", "exit_code": null, "signal": 9}),
            true,
        ),
        (json!({"ending": "disk_limit"}), true),
        (
            json!({"ending": "failed_to_start", "reason": "no folder"}),
            true,
        ),
        (json!({"ending": "exited", "exit_code": 0}), false),
        (json!({"ending": "exited", "exit_code": null}), false),
        (json!({"ending": "stopped_by_model"}), false),
        (json!({"ending": "cut_off"}), false),
    ] {
        let done = [job(1, "./serve"), wait_for(1, ending.clone(), "")];
        let expected: &[usize] = if has_failed { &[0] } else { &[] };
        assert_eq!(not_passed(&done), expected, "{ending}");
        // The start of a job says nothing of it, and neither does a call that waits for it.
        assert_eq!(not_passed(&done[..1]), [] as [usize; 0]);
    }
    let exited = json!({"ending": "exited", "exit_code": 0});
    let tests_failed = [job(1, "pytest | tail"), wait_for(1, exited.clone(), FAILED)];
    assert_eq!(not_passed(&tests_failed), [0]);
    let passed_later = [
        fails("pytest"),
        job(1, "pytest"),
        wait_for(1, exited, PASSED),
    ];
    assert_eq!(not_passed(&passed_later), [] as [usize; 0]);
}

#[test]
fn each_background_job_is_judged_by_its_own_command() {
    let exited = json!({"ending": "exited", "exit_code": 0});
    let done = [
        job(1, "pytest | tail"),
        job(2, "./serve"),
        wait_for(1, exited.clone(), FAILED),
        wait_for(2, exited, ""),
    ];
    assert_eq!(not_passed(&done), [0]);
}

#[test]
fn a_result_without_its_start_is_a_step_of_its_own() {
    let refused = passes("pytest").split_off(1);
    let steps = steps(&[edit("a.py"), refused, edit("b.py")]);
    let places: Vec<_> = steps.all().iter().map(|it| (it.seq, it.ended)).collect();
    assert_eq!(places, [(2, Some(3)), (4, Some(4)), (5, Some(6))]);
}

#[test]
fn a_job_that_ends_after_the_next_prompt_began_still_counts_and_nothing_else_does() {
    let next = json!({"type": "prompt_started", "prompt": 2, "text": "and the docs"});
    let mut later = vec![next];
    later.extend(passes("pytest"));
    later.push(job_end(1, json!({"ending": "exited", "exit_code": 2})));
    let done = [fails("pytest"), job(1, "./serve"), later];
    let steps = steps(&done);
    assert_eq!(steps.all().len(), 2);
    let failures = part_facts(&steps, 0..2).not_passed;
    let failures: Vec<usize> = failures.iter().map(|failure| failure.step).collect();
    assert_eq!(failures, [0, 1]);
}

#[test]
fn a_failure_is_settled_when_the_same_command_passes() {
    let settled = |failed: &str, later: &str| {
        let done = [ran(failed, 3, "no"), ran(later, 0, "yes")];
        not_passed(&done).is_empty()
    };
    assert!(settled("./try.sh one", "./try.sh one"));
    assert!(settled(
        &format!("cd {WORKSPACE} && ./try.sh one 2>&1"),
        "./try.sh one"
    ));
    assert!(!settled("./try.sh one", "./try.sh two"));
    assert!(!settled("./try.sh one", "cd one && ./try.sh one"));
}

#[test]
fn a_command_that_ran_again_outside_the_sandbox_has_the_result_it_had_there() {
    let outside = |exit_code: i32| {
        let end = json!({"output": format!("exit code {exit_code}\nsaid"), "exit_code": exit_code});
        call("run_outside", &json!({"command": "./try.sh one"}), end)
    };
    let failed = || ran("./try.sh one", 1, "no");
    let counts = |done: &[Vec<Value>]| not_passed(done).len();
    assert_eq!(counts(&[failed(), outside(0)]), 0);
    // As when it failed twice in the sandbox.
    let twice = counts(&[failed(), failed()]);
    assert_eq!([counts(&[failed(), outside(2)]), twice], [2, 2]);
    assert_eq!(counts(&[outside(2)]), 1);
}

#[test]
fn a_failed_check_is_settled_by_one_that_tries_as_much() {
    for (failed, later, is_settled) in [
        ("pytest tests/test_dates.py", "python3 -m pytest -q", true),
        ("pytest -k leap -vv tests", "pytest tests", true),
        (
            "cat > a.py <<'E'\nx\nE\npytest a.py",
            "pytest a.py --tb=short",
            true,
        ),
        ("cargo test --lib leap", "cargo test", true),
        ("go test ./dates -run Leap", "go test ./...", true),
        ("go test ./dates", "go test ./dates -count=1", true),
        ("cd web && npm test", "cd web && npm test && echo ok", true),
        ("ruff check src", "ruff check", true),
        ("ruff check src", "ruff format --check src", false),
        ("ruff check . && pytest", "pytest && ruff check .", true),
        ("pytest", "pytest tests/test_dates.py", false),
        ("pytest tests/a.py tests/b.py", "pytest", true),
        ("cargo test -p dates leap", "cargo test --workspace", true),
        ("cargo test --all --lib", "cargo test --workspace", true),
        ("cargo test --lib", "cargo test", true),
        ("pytest tests/a.py::test_leap", "pytest tests/a.py", true),
        ("pytest a.py -k leap", "pytest a.py", true),
        ("pytest a.py -k=leap", "pytest a.py", true),
        ("npx vitest run src/a.test.ts", "npx vitest run", true),
        ("pytest", "pytest --tb short --timeout 60", true),
        ("python3 -m unittest a", "python3 -m unittest", true),
        ("vitest run a.test.ts", "vitest run b.test.ts", false),
        ("cargo test -p dates", "cargo test", false),
        ("cargo test", "cargo test --workspace --lib", false),
        ("cargo test -- --ignored", "cargo test", false),
        ("tsc -t es5", "tsc", false),
        (
            "go test ./... -run Leap/Feb",
            "go test -run Leap/Feb",
            false,
        ),
        ("go build -o bin/app ./...", "go build -o bin/app", false),
        ("go test -v ./dates -run Leap", "go test ./dates", true),
        ("jest -t leap dates", "jest dates", true),
        ("pytest --lf", "pytest", true),
        ("pytest tests/a.py", "pytest tests/b.py", false),
        ("pytest tests/a.py tests/b.py", "pytest tests/a.py", false),
        ("cargo test -p dates -p web", "cargo test -p dates", false),
        ("cargo test --lib --test web", "cargo test --lib", false),
        ("pytest -k a.py b.py", "pytest a.py", false),
        ("pytest --timeout=5 --strict", "pytest", false),
        ("npx tsc -p strict.json", "npx tsc", false),
        ("mypy --quiet src", "mypy src", false),
        ("pytest --cov-fail-under=90", "pytest --no-cov", false),
        ("jest --coverage", "jest", false),
        (
            "uv run --python 3.9 pytest",
            "uv run --python 3.13 pytest",
            false,
        ),
        ("uv run pytest", "python3 -m pytest", true),
        ("python3.9 -m pytest", "python3.13 -m pytest", false),
        ("cargo +1.70 build", "cargo build", false),
        ("cargo +1.70 build", "cargo +1.70 build --quiet", false),
        ("CI=1 pytest", "pytest", false),
        ("CI=1 pytest", "CI=1 pytest -q", true),
        ("env CI=1 pytest", "CI=1 pytest -q", true),
        ("export CI=1; pytest", "pytest", false),
        ("CI=1 sh make.sh && pytest", "pytest", true),
        ("CI=1 sh -c pytest", "pytest", false),
        ("pushd web && pytest", "pytest", false),
        ("pushd web && pytest", "cd web && pytest -q", true),
        ("pushd web; popd; pytest", "pytest", false),
        ("pushd web; pytest", "pushd web; popd; pytest -q", false),
        ("(cd web && make); pytest", "cd web && pytest", false),
        ("cargo fmt --check", "cargo fmt --all --check", false),
        ("pytest", "pytest -k leap", false),
        ("pytest -W error", "pytest", false),
        ("pytest", "cd web && pytest", false),
        ("pytest", "pytest $ONE", false),
        ("pytest $ONE", "pytest $ONE -q", false),
        ("go test ./...", "go test", false),
        ("go test -race ./...", "go test ./...", false),
        ("cargo test", "cargo build", false),
        ("cargo clippy -- -D warnings", "cargo clippy", false),
        ("make test", "make", false),
        ("npm run lint", "npm run build", false),
        ("ruff check . && pytest", "pytest", false),
        ("make test", "make test -q", false),
    ] {
        let done = [fails(failed), edit("dates.py"), passes(later)];
        assert_eq!(
            not_passed(&done).is_empty(),
            is_settled,
            "{failed} | {later}"
        );
    }
}

#[test]
fn a_check_settles_a_failure_only_when_its_own_result_is_known() {
    let failed = ran("ruff check .", 1, "Found 3 errors.");
    for (later, is_settled) in [
        ("ruff check . && echo ok", true),
        ("ls; ruff check .", true),
        ("ruff check .; echo \"exit $?\"", false),
        ("ruff check . || true", false),
        ("ruff check . | wc -l", false),
        ("test -f a || ruff check .", false),
        ("if [ -f a ]; then ruff check .; fi", false),
        ("for f in $(ls); do ruff check .; done", false),
        ("(ruff check .)", true),
        ("{ ruff check .; }", true),
    ] {
        let done = [failed.clone(), ran(later, 0, "Found 3 errors.")];
        assert_eq!(not_passed(&done).is_empty(), is_settled, "{later}");
    }
    // The count of the tests says how they went.
    let counted = [fails("pytest"), passes("pytest -q; echo \"exit $?\"")];
    assert_eq!(not_passed(&counted), [] as [usize; 0]);
    for later in [
        "pytest --lf || pytest",
        "pytest; pytest a.py",
        "pytest; cargo test",
    ] {
        assert_eq!(
            not_passed(&[fails("pytest"), passes(later)]),
            [0],
            "{later}"
        );
    }
    let not_counted = [fails("pytest"), ran("pytest -q; echo done", 0, "done")];
    assert_eq!(not_passed(&not_counted), [0]);
}

#[test]
fn a_check_settles_nothing_that_another_program_can_have_failed() {
    for (failed, exit_code, printed, later, is_settled) in [
        (
            "cargo build && ./dates --selftest",
            1,
            "panicked",
            "cargo build",
            false,
        ),
        (
            "cd web && export CI=1 && cat a && make",
            2,
            "no",
            "cd web && export CI=1; make",
            true,
        ),
        ("make && bash -c \"$NEXT\"", 2, "no", "make", false),
        // The tests ran and failed, so what stands before them had worked.
        (". venv/bin/activate && pytest", 1, FAILED, "pytest", true),
        (
            ". venv/bin/activate && pytest",
            1,
            "no such file",
            "pytest",
            false,
        ),
        ("./prepare && pytest | tail -5", 0, FAILED, "pytest", true),
        ("pytest; ./dates --selftest", 1, FAILED, "pytest", false),
        ("./prepare || exit 1; pytest", 1, "no", "pytest", false),
        ("set -e\n./prepare\npytest", 1, "no", "pytest", false),
        ("sleep 1 && pytest", 1, "no", "pytest", true),
        ("eval \"$NEXT\"; make", 2, "no", "make", false),
    ] {
        let done = [ran(failed, exit_code, printed), passes(later)];
        assert_eq!(not_passed(&done).is_empty(), is_settled, "{failed}");
    }
}

#[test]
fn tests_that_pass_settle_an_earlier_failure_of_a_command_that_is_no_check() {
    let script = ran("python3 - <<'E'\nimport dates\nE", 1, "ImportError");
    let settled = |later| not_passed(&[script.clone(), later]).is_empty();
    assert!(settled(passes("pytest")));
    // None of these says that the tests passed.
    assert!(!settled(fails("pytest")));
    assert!(!settled(ran("ruff check .", 0, "All checks passed!")));
    assert!(!settled(ran("python3 other.py", 0, "ok")));
    assert_eq!(not_passed(&[passes("pytest"), script]), [1]);
}

#[test]
fn a_step_is_named_by_its_command_without_the_step_into_the_project() {
    let done = steps(&[
        passes("cd /home/dev/dates && pytest | tail -3"),
        edit("dates.py"),
    ]);
    let labels: Vec<_> = done.all().iter().map(|step| done.label_of(step)).collect();
    assert_eq!(labels, [Some("pytest".to_owned()), None]);
}

#[test]
fn a_settled_failure_tells_whether_the_same_command_passed() {
    let done = facts(&[
        fails("python3 make.py"),
        fails("pytest tests/a.py"),
        fails("ruff check"),
        passes("pytest"),
        passes("pytest tests/a.py"),
    ]);

    let settled = done.settled.iter().map(|it| (it.step, it.passed_later));
    assert_eq!(settled.collect::<Vec<_>>(), [(0, false), (1, true)]);
    let still: Vec<_> = done.not_passed.iter().map(|it| it.step).collect();
    assert_eq!(still, [2]);
}

#[test]
fn a_run_whose_result_is_not_known_settles_nothing() {
    let hidden = ran("make test | tail -5", 0, "done");
    assert_eq!(not_passed(&[ran("make test", 2, "no"), hidden]), [0]);
    let running = passes("pytest")[..1].to_vec();
    assert_eq!(not_passed(&[fails("pytest"), running]), [0]);
}

#[test]
fn a_run_on_the_old_code_settles_nothing() {
    let failed = || fails("pytest");
    let git = |command: &str| ran(command, 0, "");
    let nothing = "No local changes to save";
    let saved = "Saved working directory and index state WIP on main";
    for (between, is_settled) in [
        (vec![passes("git stash && pytest; git stash pop")], false),
        (
            vec![
                git("git -C . -c user.name=dev --no-pager stash"),
                passes("pytest"),
            ],
            false,
        ),
        (
            vec![ran("git stash; make", 2, saved), passes("pytest")],
            false,
        ),
        (vec![git("git stash"), check_run("pytest", 0)], false),
        (
            vec![
                check_run("git stash && pytest; git stash pop", 0),
                git("ls"),
            ],
            false,
        ),
        (
            vec![git("git stash"), git("git stash drop"), passes("pytest")],
            true,
        ),
        (
            vec![git("git stash"), git("git stash clear"), passes("pytest")],
            true,
        ),
        (
            vec![
                git("git stash"),
                git("git stash branch other"),
                passes("pytest"),
            ],
            true,
        ),
        (vec![ran("git stash", 0, nothing), passes("pytest")], true),
        (
            vec![
                ran("git stash", 128, "fatal: not a git repository"),
                passes("pytest"),
            ],
            true,
        ),
        (
            vec![
                ran("git stash; pytest", 0, &format!("{nothing}\n{PASSED}")),
                git("ls"),
            ],
            true,
        ),
        (
            vec![
                git("git stash"),
                git("git stash drop -q 0"),
                passes("pytest"),
            ],
            true,
        ),
    ] {
        let done = [vec![failed()], between.clone()].concat();
        assert_eq!(not_passed(&done).is_empty(), is_settled, "{between:?}");
    }
}

#[test]
fn the_work_is_away_until_git_brings_it_back() {
    let failed = || fails("pytest");
    let git = |command: &str| ran(command, 0, "");
    let nothing = "No local changes to save";
    let saved = "Saved working directory and index state WIP on main";
    for (between, is_settled) in [
        (vec![git("git stash -u"), passes("pytest")], false),
        (
            vec![git(&format!("git -C {WORKSPACE} stash")), passes("pytest")],
            false,
        ),
        (
            vec![
                ran(
                    "git stash; git log nope",
                    128,
                    &format!("{saved}\nfatal: bad"),
                ),
                passes("pytest"),
            ],
            false,
        ),
        (
            vec![
                git("git stash"),
                ran("git stash pop", 1, "error: Your local changes"),
                passes("pytest"),
            ],
            false,
        ),
        (
            vec![
                git("git stash"),
                git("git stash drop stash@{1}"),
                passes("pytest"),
            ],
            false,
        ),
        (
            vec![
                git("git stash"),
                git("git stash drop stash@{0}"),
                passes("pytest"),
            ],
            true,
        ),
        (
            vec![
                git("git stash"),
                ran("git stash pop; make", 2, "Dropped refs/stash@{0}"),
                passes("pytest"),
            ],
            true,
        ),
        (
            vec![
                git("git stash"),
                ran("git stash", 0, nothing),
                passes("pytest"),
            ],
            false,
        ),
        (
            vec![ended("git stash", "cancelled"), passes("pytest")],
            true,
        ),
        (vec![git("git -C /tmp/other stash"), passes("pytest")], true),
        (
            vec![
                git("git stash push"),
                git("git stash pop"),
                passes("pytest"),
            ],
            true,
        ),
        (
            vec![git("git stash"), git("git stash apply"), passes("pytest")],
            true,
        ),
        (
            vec![
                ran("git -c alias.s='!git stash' s && git stash pop", 0, saved),
                passes("pytest"),
            ],
            true,
        ),
        (vec![git("git stash list"), passes("pytest")], true),
        (vec![git("git status"), passes("pytest")], true),
    ] {
        let done = [vec![failed()], between.clone()].concat();
        assert_eq!(not_passed(&done).is_empty(), is_settled, "{between:?}");
    }
}

#[test]
fn a_run_without_the_work_says_nothing_for_or_against_it() {
    let failed = || fails("pytest");
    let git = |command: &str| ran(command, 0, "");
    let later = [git("git stash"), git("git stash pop"), passes("pytest")];
    for (later, passed_later) in [
        (&later[..], true),
        (&[later[0].clone(), later[2].clone()], false),
    ] {
        let steps = steps(&[&[failed()], later].concat());
        let first = part_facts(&steps, 0..1).last_test_run.unwrap();
        assert_eq!(first.passed_later, passed_later);
    }
    let in_a_job = job(1, "git stash && pytest; git stash pop");
    let ended = wait_for(1, json!({"ending": "exited", "exit_code": 0}), PASSED);
    assert_eq!(not_passed(&[failed(), in_a_job, ended]), [0]);
    // That tests fail without the work says nothing against it.
    let without = [
        passes("pytest"),
        git("git stash"),
        failed(),
        git("git stash pop"),
    ];
    assert_eq!(not_passed(&without), [] as [usize; 0]);
    assert_eq!(facts(&without).last_test_run.unwrap().step, 0);
    let old = passes("git stash && pytest; git stash pop");
    let failed_script = ran("python3 dates.py", 1, "ImportError");
    assert_eq!(not_passed(&[failed_script, old]), [0]);
}

#[test]
fn how_often_a_command_failed_is_counted_since_it_passed() {
    let done = [
        fails("pytest"),
        passes("pytest"),
        fails("pytest"),
        ran("python3 dates.py", 1, "ImportError"),
        fails("pytest -q"),
        fails(&format!("cd {WORKSPACE} && pytest | tail -5")),
    ];
    let failure = |step, times, fails_again| NotPassed {
        step,
        times,
        fails_again,
    };
    assert_eq!(
        facts(&done).not_passed,
        [
            failure(2, 1, true),
            failure(3, 1, false),
            failure(4, 1, true),
            failure(5, 2, false),
        ]
    );
}

#[test]
fn a_command_only_looked_when_it_showed_the_project_and_did_not_fail() {
    for (command, exit_code, printed, looked) in [
        ("cat dates.py", 0, "import datetime", true),
        (
            "cd /home/dev/dates && sed -n 1,9p dates.py | head -4",
            0,
            "",
            true,
        ),
        ("git log --oneline", 0, "1a2b3c4 Add dates", true),
        ("rg leap", 1, "(no output)", true),
        ("rg 'leap", 2, "rg: error", false),
        ("cat gone.py", 1, "cat: gone.py: No such file", false),
        ("cd web && cat app.js", 0, "", false),
        ("(pushd web; cat app.js)", 0, "", false),
        ("cat /home/dev/dates/src/../dates.py", 0, "", true),
        ("rg /api/v1 src", 0, "", true),
        ("sed -n '/def leap/,/return/p' dates.py", 0, "", true),
        ("awk '/leap/ {print $1}' dates.py", 0, "", false),
        ("git diff main..HEAD", 0, "", true),
        ("cat /home/dev/other/dates.py", 0, "", false),
        ("sed -n 1,9p ../other/dates.py", 0, "", false),
        ("rg leap ../other", 0, "", false),
        ("ls ~/notes", 0, "", false),
        ("git -C /home/dev/other log", 0, "", false),
        ("cat dates.py > copy.py", 0, "", false),
        ("cat dates.py | tee copy.py", 0, "", false),
        ("sed -i s/a/b/ dates.py", 0, "", false),
        ("pytest", 0, "1 passed in 0.1s", false),
    ] {
        let steps = steps(&[ran(command, exit_code, printed)]);
        assert_eq!(steps.all()[0].only_looked(), looked, "{command}");
    }
    // Only the snapshots show that a file changed while it ran.
    for (after, looked) in [("1", true), ("2", false)] {
        let shows = ran("cat dates.py", 0, "");
        let steps = steps(&[around(shows, "1", after)]);
        assert_eq!(steps.all()[0].only_looked(), looked, "{after}");
    }
    let running = ran("cat dates.py", 0, "").remove(0);
    assert!(!steps(&[vec![running], edit("dates.py")]).all()[0].only_looked());
    assert!(!steps(&[edit("dates.py")]).all()[0].only_looked());
}

#[test]
fn a_failure_of_a_part_is_settled_by_a_later_part() {
    let done = [
        edit("a.py"),
        fails("pytest"),
        edit("a.py"),
        fails("ruff check ."),
        passes("pytest"),
    ];
    let steps = steps(&done);
    let failures = |part| part_facts(&steps, part).not_passed.len();
    assert_eq!((failures(0..2), failures(2..5)), (0, 1));
}

#[test]
fn a_command_that_did_not_run_to_its_end_failed_unless_someone_stopped_it() {
    for (status, has_failed) in [
        ("completed", true),
        ("timed_out", true),
        ("failed", true),
        ("cancelled", false),
        ("unknown", false),
        ("refused", false),
    ] {
        let failures = not_passed(&[ended("./serve", status)]);
        assert_eq!(!failures.is_empty(), has_failed, "{status}");
    }
    // Only a command can fail like that: an edit that did not fit is tried again in other words.
    let mut wrong = edit("a.py");
    wrong[1]["status"] = json!("failed");
    assert_eq!(not_passed(&[wrong]), [] as [usize; 0]);
}

#[test]
fn finding_nothing_is_no_failure() {
    for (command, exit_code, printed, has_failed) in [
        ("rg leap", 1, "(no output)", false),
        (
            "cat dates.py; rg leap dates.py",
            1,
            "import datetime",
            false,
        ),
        ("diff a.py b.py", 1, "1c1", false),
        ("test -f dates.py", 1, "(no output)", false),
        ("ls | grep leap", 1, "(no output)", false),
        ("rg 'leap", 2, "rg: error", true),
        ("cat dates.py", 1, "cat: dates.py: No such file", true),
        (
            "cat dates.py && rg leap",
            1,
            "cat: dates.py: No such file",
            true,
        ),
        ("python3 dates.py", 1, "(no output)", true),
        ("make; rg leap build.log", 1, "(no output)", true),
        ("rg $(", 1, "(no output)", true),
        (
            "cat a.log | grep error",
            1,
            "cat: a.log: No such file",
            true,
        ),
        (
            "for f in a b; do cat $f; done",
            1,
            "cat: b: No such file",
            true,
        ),
        (
            "rg leap > no/out",
            1,
            "bash: no/out: No such file or directory",
            true,
        ),
    ] {
        let failures = not_passed(&[ran(command, exit_code, printed)]);
        assert_eq!(!failures.is_empty(), has_failed, "{command}");
    }
    let ended = wait_for(1, json!({"ending": "exited", "exit_code": 1}), "");
    assert_eq!(not_passed(&[job(1, "rg leap"), ended]), [] as [usize; 0]);
    // The user asked for what it looks for.
    assert_eq!(not_passed(&[check_run("test -f app.js", 1)]), [0]);
}

#[test]
fn the_last_test_run_of_a_part_is_the_one_that_tells() {
    let last = |done: &[Vec<Value>]| {
        let last = facts(done).last_test_run?;
        Some((last.step, last.passed_later))
    };
    assert_eq!(last(&[edit("a.py"), ran("ruff check .", 0, "ok")]), None);
    let done = [
        fails("pytest"),
        edit("a.py"),
        passes("pytest"),
        edit("b.py"),
    ];
    assert_eq!(last(&done), Some((2, false)));
    // A build tool ran tests when it says how they went.
    let by_make = [
        passes("pytest"),
        ran("make", 0, PASSED),
        ran("make", 0, "ok"),
    ];
    assert_eq!(last(&by_make), Some((1, false)));
    // An older count must not stand for a newer run that tells nothing.
    let hidden = [passes("pytest"), ran("pytest | tail -1", 0, "")];
    assert_eq!(last(&hidden), Some((1, false)));
    // Only the first part, with what the second one shows of it.
    let steps = steps(&done);
    let first = part_facts(&steps, 0..2).last_test_run.unwrap();
    assert_eq!((first.step, first.passed_later), (0, true));
    let other = [fails("pytest tests/a.py"), passes("pytest")];
    assert_eq!(last(&other[..1]), Some((0, false)));
    let steps = self::steps(&other);
    let first = part_facts(&steps, 0..1);
    assert!(first.not_passed.is_empty() && !first.last_test_run.unwrap().passed_later);
}

/// A run of the user's check.
fn check_run(command: &str, exit_code: i32) -> Vec<Value> {
    vec![
        json!({"type": "check_started", "command": command}),
        json!({"type": "check_finished", "status": "completed", "output": "", "exit_code": exit_code,
            "duration_ms": 1, "bytes_left_out": 0}),
    ]
}

#[test]
fn a_run_of_the_users_check_is_a_step_that_checks_the_work() {
    let done = [
        edit("a.py"),
        check_run("./ci.sh", 1),
        edit("a.py"),
        passes("pytest"),
        check_run("./ci.sh", 0),
    ];
    assert_eq!(parts_by_checks(steps(&done).all()), [0..2, 2..5]);
    assert_eq!(not_passed(&done), [] as [usize; 0]);
    // The tests alone are not what the user asked for.
    assert_eq!(not_passed(&done[..4]), [1]);
    let ended = steps(&done).all()[1].ended;
    assert_eq!(ended, Some(5));
}

#[test]
fn a_run_of_the_users_check_with_pipefail_proves_what_a_pipe_would_hide() {
    for (check, failed, pipefail, left) in [
        ("make lint | tail -5", "make lint | tail -5", true, vec![]),
        ("make lint | tail -5", "make lint | tail -5", false, vec![0]),
        ("make test | tee log", "make test", true, vec![]),
        ("make test | tee log", "make test", false, vec![0]),
        ("make test | tee log", "make lint", true, vec![0]),
    ] {
        let mut later = check_run(check, 0);
        later[0]["pipefail"] = json!(pipefail);
        let done = [fails(failed), edit("a.py"), later];
        assert_eq!(not_passed(&done), left, "{check} {failed} {pipefail}");
    }
}

#[test]
fn reading_line_by_line_gives_the_same_steps() {
    let done = [
        around(edit("a.py"), "1", "2"),
        fails("pytest"),
        job(1, "make test"),
        ran("git stash", 0, ""),
        wait_for(1, json!({"ending": "exited", "exit_code": 1}), FAILED),
        check_run("./ci.sh", 1),
    ];
    let record = record(&done);
    let record: Vec<&Line> = record.iter().collect();
    let mut read = Steps::of_prompt(&record[..2], 1);
    for lines in 3..=record.len() {
        read.read_on(&record[..lines]);
    }
    assert_eq!(read, Steps::of_prompt(&record, 1));
    assert_eq!(read.all().len(), 6);
    let calls: Vec<(u64, Option<u64>)> = read
        .all()
        .iter()
        .map(|step| (step.seq, step.ended))
        .collect();
    assert_eq!(calls[..3], [(2, Some(3)), (4, Some(5)), (6, Some(8))]);
}

#[test]
fn a_check_that_was_running_when_halter_died_changed_nobody_knows_what() {
    let start = json!({"type": "check_started", "command": "./ci.sh", "workspace_before": "1"});
    let resumed = json!({"type": "session_resumed", "halter": {"version": "0.1.0",
        "commit": "2".repeat(40), "dirty": false}, "bytes_cut": 0, "calls_in_doubt": [],
        "limits": {"max_turns": 150, "max_seconds": 7200, "max_cost_usd": null}});
    let edited = around(edit("a.py"), "2", "3");
    let running = steps(&[vec![start.clone()]]);
    assert_eq!(running.all()[0].ended, None);
    assert!(part_facts(&running, 0..1).snapshots.is_some());
    let steps = steps(&[vec![start], vec![resumed], edited]);
    assert_eq!(steps.all()[0].ended, Some(3));
    assert!(part_facts(&steps, 0..2).snapshots.is_none());
    assert_eq!(part_facts(&steps, 0..2).not_passed, []);
}

/// What the steps of `done` changed when the store can't be read.
fn changes_without_a_store(done: &[Vec<Value>]) -> Option<PartChanges> {
    let snapshots = facts(done).snapshots?;
    let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"));
    let off = CheckpointSetup::Off(CheckpointsOff::Flag);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a runtime starts");
    let changes = part_changes(&snapshots, &off, None, &clock);
    runtime.block_on(changes).expect("nothing reads a store")
}

#[test]
fn what_changed_is_not_known_once_a_snapshot_is_missing() {
    let whole = || around(passes("pytest"), "1", "2");
    let mut without = whole();
    without[1]
        .as_object_mut()
        .unwrap()
        .remove("workspace_after");
    assert!(facts(&[whole(), without]).snapshots.is_none());
    assert!(facts(&[whole(), passes("pytest")]).snapshots.is_none());
    assert!(facts(&[whole()]).snapshots.is_some());
    // Anyone can have changed what a later process found.
    let mut late = whole();
    late[1]["closed_late"] = json!(true);
    assert!(facts(&[late]).snapshots.is_none());
    // The store has to be read to tell.
    assert_eq!(changes_without_a_store(&[whole()]), None);
    let same = around(passes("pytest"), "1", "1");
    assert_eq!(changes_without_a_store(&[same]), None);
}

#[test]
fn only_a_command_that_changed_something_has_files_to_tell_of() {
    let done = [
        around(passes("./fix.sh"), "s1", "s2"),
        around(passes("make"), "s2", "s2"),
        around(edit("dates.py"), "s2", "s3"),
        passes("./fix.sh"),
        around(fails("./fix.sh"), "s3", "s4"),
    ];
    let steps = steps(&done);
    let all = 0..steps.all().len();
    let changed: Vec<_> = all
        .filter(|at| changed_by_command(&steps, *at).is_some())
        .collect();
    assert_eq!(changed, [0, 4]);
}

#[test]
fn a_step_that_runs_or_can_change_nothing_needs_no_snapshot() {
    let running = passes("pytest")[..1].to_vec();
    let mut view = call("view", &json!({"path": "a.png"}), json!({}));
    view[0]["cannot_write_workspace"] = json!(true);
    let done = [view, running];
    assert_eq!(changes_without_a_store(&done), Some(PartChanges::default()));
    let is_empty = |done: &[Vec<Value>]| facts(done).snapshots.unwrap().is_empty();
    assert!(is_empty(&done));
    assert!(!is_empty(&[around(passes("pytest"), "1", "2")]));
}

#[test]
fn a_file_that_the_edit_tool_wrote_out_of_sight_of_the_snapshots_is_named() {
    let mut failed = around(edit("/tmp/other.txt"), "1", "1");
    failed[1]["status"] = json!("failed");
    let done = [
        around(edit("/tmp/notes.txt"), "1", "1"),
        around(edit(&format!("{WORKSPACE}/big.csv")), "1", "1"),
        around(edit("big.csv"), "1", "1"),
        around(edit("./data/../big.csv"), "1", "1"),
        failed,
    ];
    let file = |path: &str| ChangedFile {
        path: path.to_owned(),
        lines: None,
    };
    let changes = changes_without_a_store(&done).unwrap();
    assert_eq!(changes.files, [file("/tmp/notes.txt"), file("big.csv")]);
}

#[test]
fn a_command_that_only_looks_or_tries_the_work_out_is_not_one_that_may_change_files() {
    let done = [
        passes("python3 make.py"),
        passes("cd /home/dev/dates && cat notes.txt | head -5"),
        passes("ls -la"),
        passes("pytest"),
        edit("a.py"),
    ];
    let steps = steps(&done);
    let may_change: Vec<bool> = steps.all().iter().map(Step::may_change_files).collect();
    assert_eq!(may_change, [true, false, false, false, false]);
    let looked_at = steps.all()[1].looked_at.as_ref().unwrap();
    assert_eq!(looked_at.files, ["notes.txt"]);
    assert_eq!(steps.all()[0].looked_at, None);
}

#[test]
fn the_last_command_is_the_newest_one_that_ran_with_every_change_made() {
    let works = |command: &str, before: &str, after: &str| around(passes(command), before, after);
    let later_failed = || ended("make docs", "timed_out");
    let looks = || passes("cat a.py");
    for (done, last) in [
        (vec![], None),
        (vec![looks()], None),
        (vec![edit("a.py")], Some(LastCommand::NoneAfterTheChange)),
        (
            vec![edit("a.py"), passes("pytest"), looks()],
            Some(LastCommand::Ran(1)),
        ),
        (
            vec![passes("pytest"), edit("a.py"), looks()],
            Some(LastCommand::NoneAfterTheChange),
        ),
        (
            vec![passes("pytest"), works("python3 make.py", "1", "2")],
            Some(LastCommand::NoneAfterTheChange),
        ),
        (
            vec![passes("pytest"), works("python3 make.py", "1", "1")],
            Some(LastCommand::Ran(1)),
        ),
        // Without the snapshots nobody can tell that it changed something.
        (
            vec![passes("pytest"), passes("python3 make.py")],
            Some(LastCommand::Ran(1)),
        ),
        // Tests leave caches behind.
        (vec![works("pytest", "1", "2")], Some(LastCommand::Ran(0))),
        (
            vec![edit("a.py"), later_failed()],
            Some(LastCommand::Ran(1)),
        ),
        (
            vec![edit("a.py"), passes("pytest"), passes("git stash")],
            Some(LastCommand::Ran(1)),
        ),
        // The command with a `>` in quotes could do more than look, for all that Halter can tell.
        (
            vec![edit("a.py"), passes("pytest"), ran("grep '->' a.py", 1, "")],
            Some(LastCommand::Ran(1)),
        ),
    ] {
        let found = last_command(&steps(&done), &BTreeSet::new());
        assert_eq!(found, last, "{done:?}");
    }
}

#[test]
fn what_only_makes_a_page_is_neither_a_change_nor_the_last_command() {
    let writes = || passes("python3 runs.py > \"$HALTER_PAGES/runs.csv\"");
    let page = || edit("$HALTER_PAGES/report.md");
    for (done, last) in [
        (vec![writes(), page()], None),
        (
            vec![edit("a.py"), passes("pytest"), writes(), page()],
            Some(LastCommand::Ran(1)),
        ),
        (
            vec![passes("pytest"), around(writes(), "1", "1")],
            Some(LastCommand::Ran(0)),
        ),
        // It changed the project too.
        (
            vec![passes("pytest"), around(writes(), "1", "2")],
            Some(LastCommand::NoneAfterTheChange),
        ),
        // A page beside it takes nothing from a test run.
        (
            vec![
                edit("a.py"),
                passes("pytest | tee \"$HALTER_PAGES/log.txt\""),
            ],
            Some(LastCommand::Ran(1)),
        ),
    ] {
        assert_eq!(
            last_command(&steps(&done), &BTreeSet::new()),
            last,
            "{done:?}"
        );
    }
}

#[test]
fn an_edit_while_the_work_is_put_away_is_a_change_and_moving_the_work_is_none() {
    let stash = || around(passes("git stash"), "1", "0");
    let pop = || around(passes("git stash pop"), "0", "1");
    let moved = [passes("pytest"), stash(), pop()];
    assert_eq!(
        last_command(&steps(&moved), &BTreeSet::new()),
        Some(LastCommand::Ran(0))
    );
    let tested_without = [passes("pytest"), stash(), passes("pytest -x"), pop()];
    let last = last_command(&steps(&tested_without), &BTreeSet::new());
    assert_eq!(last, Some(LastCommand::Ran(0)), "the work was away");
    let builds = || around(passes("python3 make.py"), "0", "2");
    for change in [edit("b.py"), builds()] {
        let done = [passes("pytest"), stash(), change, pop()];
        let last = last_command(&steps(&done), &BTreeSet::new());
        assert_eq!(last, Some(LastCommand::NoneAfterTheChange), "{done:?}");
    }
}

#[test]
fn a_change_that_was_cut_off_counts_unless_the_snapshots_show_that_nothing_changed() {
    let cut_off = |mut step: Vec<Value>, status: &str| {
        step[1]["status"] = json!(status);
        step[1]["exit_code"] = json!(null);
        step
    };
    let command = || passes("python3 make.py");
    for (step, is_a_change) in [
        (cut_off(edit("b.py"), "unknown"), true),
        (cut_off(edit("b.py"), "cancelled"), true),
        (cut_off(command(), "unknown"), true),
        (cut_off(around(command(), "1", "2"), "cancelled"), true),
        (cut_off(around(edit("b.py"), "1", "2"), "unknown"), true),
        (cut_off(around(command(), "1", "1"), "cancelled"), false),
        (cut_off(around(edit("b.py"), "1", "1"), "cancelled"), false),
        (cut_off(passes("cat a.py"), "cancelled"), false),
        (cut_off(passes("pytest"), "cancelled"), false),
        (cut_off(edit("b.py"), "rejected"), false),
    ] {
        let done = [edit("a.py"), passes("pytest"), step];
        let last = if is_a_change {
            LastCommand::NoneAfterTheChange
        } else {
            LastCommand::Ran(1)
        };
        assert_eq!(
            last_command(&steps(&done), &BTreeSet::new()),
            Some(last),
            "{done:?}"
        );
    }
}

#[test]
fn an_edit_that_failed_is_no_change() {
    let mut failed_edit = edit("a.py");
    failed_edit[1]["status"] = json!("failed");
    let done = [passes("pytest"), failed_edit];
    let found = last_command(&steps(&done), &BTreeSet::new());
    assert_eq!(found, Some(LastCommand::Ran(0)));
}
