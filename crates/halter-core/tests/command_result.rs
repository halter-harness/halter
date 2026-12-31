//! Tests for what is known of how a command went.

use halter_core::command_result::{
    CommandResult,
    CommandVerdict::{self, Ended, Failed, NotKnown, Passed},
};
use halter_core::test_counts::TestCounts;

fn verdict(command: &str, exit_code: i32, output: &str) -> CommandVerdict {
    CommandResult::new(command, exit_code, output).verdict
}

/// The counts in what `command` printed: tests that failed, errors, tests that passed, packages that
/// passed, and whether the run failed.
fn counts(command: &str, output: &str) -> Option<(u64, u64, u64, u64, bool)> {
    let TestCounts {
        failed,
        errors,
        passed,
        packages_passed,
        run_failed,
        ..
    } = CommandResult::new(command, 0, output).tests?;
    Some((failed, errors, passed, packages_passed, run_failed))
}

#[test]
fn a_failed_test_run_whose_exit_code_a_pipe_hid_has_failed() {
    let result = CommandResult::new(
        "cd /work && python -m pytest -q 2>&1 | tail -5",
        0,
        "exit code 0\nFAILED tests/test_dates.py::test_leap_year\n1 failed, 5 passed in 0.06s\n",
    );
    assert_eq!(result.verdict, Failed);
    assert!(result.tests_and_exit_code_disagree());
    let tests = result.tests.unwrap();
    assert_eq!((tests.failed, tests.passed), (1, 5));
}

#[test]
fn a_count_and_an_exit_code_that_say_the_same_do_not_disagree() {
    for (exit_code, output, verdict, disagree) in [
        (0, "31 passed in 1.90s", Passed, false),
        (1, "1 failed, 30 passed in 1.90s", Failed, false),
        // A limit on the coverage, for one, fails a run whose tests all passed.
        (1, "31 passed in 1.90s", Failed, true),
        (0, "no tests ran in 0.01s", Passed, false),
        (5, "no tests ran in 0.01s", Failed, false),
    ] {
        let result = CommandResult::new("pytest", exit_code, output);
        assert_eq!(result.verdict, verdict, "{exit_code} {output}");
        assert_eq!(result.tests_and_exit_code_disagree(), disagree, "{output}");
        assert_eq!(result.exit_code, exit_code);
    }
}

#[test]
fn a_piped_command_with_no_count_is_not_known_unless_it_only_shows_something() {
    for (command, expected) in [
        ("make", Passed),
        ("make && ls || echo no", Passed),
        ("make 2>&1 | tail -5", NotKnown),
        ("make |& tail -5", NotKnown),
        ("make | tail -5; echo done", NotKnown),
        ("(cd web; npm run build) | tail", NotKnown),
        ("for each in a b; do make $each | tail -1; done", NotKnown),
        ("bash -c 'make | tail'", NotKnown),
        ("timeout 60 make | tail", NotKnown),
        ("python -m build | tail", NotKnown),
        ("$TOOL | tail", NotKnown),
        ("git push | tail", NotKnown),
        ("git -C web push | tail", NotKnown),
        ("pytest | tail", NotKnown),
        // The last program of a pipe is the one whose exit code counts.
        ("cat answers.txt | make install", Ended),
        ("rg -n 'a|b' src | head -20", Ended),
        ("cd web && git log --oneline | head", Ended),
        ("git | head", Ended),
        ("git branch | head", Ended),
        ("make; ls | head", Ended),
        ("yes | make install", Ended),
        ("find . -name '*.c' | head", Ended),
        ("find . -name '*.c' -exec wc -l {} + | tail", Ended),
        ("find . -name '*.c' -exec cc -c {} + | tail", NotKnown),
        ("find . -name '*.o' -delete | tail", NotKnown),
        ("find . -exec ls {} + -delete | tail", NotKnown),
        ("find . -exec | tail", NotKnown),
        ("find . -exec ls {} \\; -exec rm {} \\; | tail", NotKnown),
        ("find . -exec rm {} \\; -exec ls {} \\; | tail", NotKnown),
        ("find . -exec sed -i s/a/b/ {} + | tail", NotKnown),
        ("sed -n 1,5p notes.md | head", Ended),
        ("sed --quiet 1,5p notes-i.md | head", Ended),
        ("sed -Ei s/a/b/ notes.md | tail", NotKnown),
        ("awk '{print $1}' notes.md | head", Ended),
        ("awk -i inplace 1 notes.md | tail", NotKnown),
        ("fd -e md | head", Ended),
        ("fd -e o -x rm | tail", NotKnown),
        ("fd -e o --exec-batch rm | tail", NotKnown),
        ("sort -u notes.md | head", Ended),
        ("sort -o notes.md notes.md | tail", NotKnown),
        ("sort --output=notes.md notes.md | tail", NotKnown),
        ("env | grep PATH", Ended),
        ("env MODE=ci make | tail", NotKnown),
        ("command -v node | head", Ended),
        ("command -V node | head", Ended),
        ("command make | tail", NotKnown),
        ("exec -v | head", NotKnown),
        ("sed -i s/a/b/ notes.md | tail", NotKnown),
        ("sed --in-place s/a/b/ notes.md | tail", NotKnown),
        ("echo 'make | tail'", Passed),
    ] {
        assert_eq!(
            verdict(command, 0, "exit code 0\ndone\n"),
            expected,
            "{command}"
        );
        assert_eq!(verdict(command, 2, "exit code 2\n"), Failed, "{command}");
    }
}

#[test]
fn a_pipe_hides_no_exit_code_while_pipefail_is_set() {
    for (command, expected) in [
        ("set -o pipefail; make | tail", Passed),
        ("set -euo pipefail\nmake | tail", Passed),
        ("cd web && set -o pipefail && make | tail", Passed),
        ("{ set -o pipefail; }; make | tail", Passed),
        ("bash -o pipefail -c 'make | tail'", Passed),
        ("set -e; make | tail", NotKnown),
        ("set -o errexit; make | tail", NotKnown),
        ("make | tail; set -o pipefail", NotKnown),
        ("set -o pipefail; set +o pipefail; make | tail", NotKnown),
        // It lasts as long as the shell that set it.
        ("(set -o pipefail; ls); make | tail", NotKnown),
        ("echo $(set -o pipefail); make | tail", NotKnown),
        ("ls | set -o pipefail; make | tail", NotKnown),
        ("set -o pipefail; bash -c 'make | tail'", NotKnown),
        ("bash -o pipefail -c 'ls | wc'; make | tail", NotKnown),
        ("set -o pipefail || ls; make | tail", Passed),
        ("set -o pipefail && make | tail", Passed),
        // Nobody knows whether these set it.
        ("[ -n \"$CI\" ] && set -o pipefail; make | tail", NotKnown),
        ("ls || set -o pipefail; make | tail", NotKnown),
        ("ls && set -o pipefail || make | tail", NotKnown),
        (
            "set -o pipefail; ls && set +o pipefail; make | tail",
            NotKnown,
        ),
        (
            "if [ -f x ]; then set -o pipefail; fi; make | tail",
            NotKnown,
        ),
        ("strict() { set -o pipefail; }; make | tail", NotKnown),
        ("trap 'set -o pipefail' EXIT; make | tail", NotKnown),
    ] {
        assert_eq!(verdict(command, 0, ""), expected, "{command}");
    }
}

#[test]
fn a_command_of_thousands_of_parts_is_read_like_a_short_one() {
    let piped = format!("{}pytest | tail", "a|".repeat(30_000));
    assert_eq!(verdict(&piped, 0, ""), NotKnown);
    let nested = format!("{}ls | tail", "find -exec ".repeat(5_000));
    assert_eq!(verdict(&nested, 0, ""), Ended);
}

#[test]
fn a_command_that_cannot_be_read_is_not_known_only_when_it_may_have_a_pipe() {
    let nested = format!("{}make{}", "(".repeat(300), ")".repeat(300));
    assert_eq!(verdict(&nested, 0, ""), Passed);
    assert_eq!(verdict(&format!("{nested} | tail"), 0, ""), NotKnown);
}

#[test]
fn an_old_log_that_a_command_shows_is_not_taken_for_its_tests() {
    let log = "1 failed, 5 passed in 0.06s";
    for command in [
        "cat pytest.log",
        "tail -5 pytest.log",
        "git show HEAD:log",
        "cat old.log; cargo build",
        "cat old.log; go vet ./...",
        "cat old.log; npm install jest",
        "cat old.log; uv pip install pytest",
        "cat notes/pytest",
        "docker logs ci",
        "docker ps",
        "docker compose logs web",
    ] {
        assert_eq!(counts(command, log), None, "{command}");
        assert_eq!(verdict(command, 0, log), Passed, "{command}");
    }
    for command in [
        "pytest",
        ".venv/bin/pytest",
        "coverage run -m pytest",
        "make test",
        "node node_modules/jest/bin/jest.js",
        "pytest > log 2>&1; tail -5 log",
        "timeout 60 npx vitest run",
        "uv run --extra dev pytest",
        "cargo +nightly test",
        "cargo xtask ci",
        "make ci",
        "docker run app make test",
        "docker compose run web npm test",
    ] {
        assert_eq!(counts(command, log), Some((1, 0, 5, 0, false)), "{command}");
    }
}

#[test]
fn the_summary_of_pytest_is_read() {
    for (output, expected) in [
        (
            "===== 3 passed, 1 skipped in 75.20s (0:01:15) =====",
            Some((0, 0, 3, 0, false)),
        ),
        (
            "1 failed, 2 passed, 1 warning, 2 errors in 1.20s",
            Some((1, 2, 2, 0, false)),
        ),
        ("1 error in 0.50s", Some((0, 1, 0, 0, false))),
        (
            "\u{1b}[31m\u{1b}[1m1 failed\u{1b}[0m, \u{1b}[32m2 passed\u{1b}[0m\u{1b}[31m in 0.02s\u{1b}[0m",
            Some((1, 0, 2, 0, false)),
        ),
        (
            "1 failed in 0.10s\n4 passed in 0.20s",
            Some((1, 0, 4, 0, false)),
        ),
        (
            "FAILED tests/test_dates.py::test_leap_year - assert 1 == 2",
            Some((0, 0, 0, 0, true)),
        ),
        // A number that no run has does not turn into none.
        (
            "18446744073709551615 failed, 1 failed in 0.1s\n1 failed in 0.1s",
            Some((u64::MAX, 0, 0, 0, false)),
        ),
        ("2 skipped in 0.10s", None),
        ("FAILED to reach the server", None),
        ("wrote 2 files, 1 failed in 0.10s", None),
        ("1 failed in the end", None),
        ("1 failed, 2 passed", None),
    ] {
        assert_eq!(counts("pytest | tail", output), expected, "{output}");
    }
}

#[test]
fn the_results_of_cargo_test_are_added_up() {
    let passed = "test result: ok. 12 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s";
    let failed = "test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s";
    let nothing = "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s";
    let rerun = "error: test failed, to rerun pass `--lib`";
    for (output, expected) in [
        (
            format!("{passed}\n\n{passed}\n{nothing}"),
            Some((0, 0, 24, 0, false)),
        ),
        (
            format!("{passed}\n{failed}\n{rerun}"),
            Some((2, 0, 15, 0, true)),
        ),
        // A test program that crashed prints no result.
        (format!("{passed}\n{rerun}"), Some((0, 0, 12, 0, true))),
        (
            format!("{passed}\nerror: 1 target failed:\n    `--lib`"),
            Some((0, 0, 12, 0, true)),
        ),
        (
            format!("{passed}\nerror: 2 targets failed:"),
            Some((0, 0, 12, 0, true)),
        ),
        (
            format!("{passed}\nerror: no such file"),
            Some((0, 0, 12, 0, false)),
        ),
        (nothing.to_owned(), None),
    ] {
        assert_eq!(counts("cargo test | tail", &output), expected, "{output}");
    }
}

#[test]
fn go_test_is_counted_by_the_tests_that_failed_and_the_packages_that_passed() {
    for (output, expected) in [
        (
            "ok  \tshop/dates\t0.010s\nok  \tshop/web\t(cached)\n?   \tshop/api\t[no test files]",
            Some((0, 0, 0, 2, false)),
        ),
        (
            "--- FAIL: TestLeap (0.00s)\n    --- FAIL: TestLeap/2024 (0.00s)\nFAIL\nFAIL\tshop/dates\t0.010s\nok  \tshop/web\t0.010s\nFAIL",
            Some((1, 0, 0, 1, true)),
        ),
        ("FAIL\tshop/dates [build failed]", Some((0, 0, 0, 0, true))),
        (
            "ok  \tshop/web\t0.010s\n\nFAIL\nexit: 0",
            Some((0, 0, 0, 1, true)),
        ),
        (
            "?   \tshop/api\t[no test files]\nFAIL\nexit: 0",
            Some((0, 0, 0, 0, true)),
        ),
        ("FAIL\n", Some((0, 0, 0, 0, true))),
        ("ok  \tshop/web\t0.010s [no tests to run]", None),
        (
            "ok\tshop/web\t0.010s\nprinted\nFAIL\nexit: 0",
            Some((0, 0, 0, 1, false)),
        ),
        ("note\tshop/web", None),
    ] {
        assert_eq!(counts("go test ./... | tail", output), expected, "{output}");
    }
}

#[test]
fn the_summaries_of_jest_and_vitest_are_read() {
    for (output, expected) in [
        (
            "Test Suites: 1 failed, 2 passed, 3 total\nTests:       1 failed, 10 passed, 11 total",
            Some((1, 0, 10, 0, true)),
        ),
        (
            "Test Suites: 3 passed, 3 total\nTests:       2 skipped, 11 passed, 13 total",
            Some((0, 0, 11, 0, false)),
        ),
        // A file that could not be loaded has no test that failed.
        (
            "Test Suites: 1 failed, 1 total\nTests:       0 total",
            Some((0, 0, 0, 0, true)),
        ),
        (
            "FAIL src/dates.test.ts\n  ● Test suite failed to run",
            Some((0, 0, 0, 0, true)),
        ),
        (
            " Test Files  1 failed | 2 passed (3)\n      Tests  1 failed | 10 passed (11)",
            Some((1, 0, 10, 0, true)),
        ),
        (
            " Test Files  1 passed (1)\n      Tests  8 passed (8)\n     Errors  1 error",
            Some((0, 1, 8, 0, false)),
        ),
        (
            " FAIL  test/dates.spec.ts > leap years",
            Some((0, 0, 0, 0, true)),
        ),
        ("FAIL build/out.bin", None),
        ("      Tests  no tests", None),
        ("Tests: see below", None),
    ] {
        assert_eq!(counts("npx jest | tail", output), expected, "{output}");
    }
}

#[test]
fn too_little_coverage_fails_a_run_whose_tests_all_passed() {
    for (command, line) in [
        (
            "pytest | tail -3",
            "FAIL Required test coverage of 90% not reached. Total coverage: 75.00%",
        ),
        (
            "npx jest | tail",
            "Jest: \"global\" coverage threshold for lines (90%) not met: 75%",
        ),
        (
            "npx vitest run | tail",
            "ERROR: Coverage for lines (75%) does not meet global threshold (90%)",
        ),
    ] {
        let output = format!("{line}\n1 passed in 0.02s");
        assert_eq!(verdict(command, 0, &output), Failed, "{line}");
    }
    for line in [
        "Jest: done",
        "ERROR: Coverage for lines",
        "Required test coverage of 9%",
    ] {
        let output = format!("{line}\n1 passed in 0.02s");
        assert_eq!(verdict("pytest | tail", 0, &output), Passed, "{line}");
    }
}

#[test]
fn passes_show_that_a_run_passed_only_when_no_filter_can_have_hidden_a_failure() {
    let package = "ok  \tshop/dates\t0.010s";
    let crates = "test result: ok. 3 passed; 0 failed; 0 ignored; finished in 0.01s";
    let files = "Test Suites: 1 passed, 1 total";
    let tests = "Tests:       3 passed, 3 total";
    let both = format!("{files}\n{tests}");
    let vitest = " Test Files  1 passed (1)\n      Tests  8 passed (8)";
    for (command, output, expected) in [
        ("go test ./... | tail -40", package, Passed),
        ("go test ./... 2>&1 | tee log | cat | tail", package, Passed),
        ("go test ./... | head -40", package, NotKnown),
        ("go test ./... | grep ^ok", package, NotKnown),
        ("go test ./... | tail | grep ^ok", package, NotKnown),
        (
            "(cd api; go test ./... | grep ^ok) | tail",
            package,
            NotKnown,
        ),
        (
            "go test ./... | while read line; do echo $line; done",
            package,
            NotKnown,
        ),
        ("go test ./... | (( 1 ))", package, NotKnown),
        // Either run can have printed it.
        (
            "go test ./api | tail; go test ./web | tail",
            package,
            NotKnown,
        ),
        ("go test ./api && go test ./web", package, Passed),
        // Cargo says in its errors that a test program crashed.
        ("cargo test 2>/dev/null | tail", crates, NotKnown),
        ("cargo test 2>>log | tail", crates, NotKnown),
        ("cargo test 2>|log | tail", crates, NotKnown),
        ("2>log cargo test | tail", crates, NotKnown),
        ("(cd api; cargo test) 2>log | tail", crates, NotKnown),
        ("cargo test 2>&1 | tail", crates, Passed),
        ("cargo test 3>log | tail", crates, Passed),
        ("cargo test 2>log", crates, Passed),
        // Another pipe cuts nothing that the tests printed.
        ("git log | head -3; go test ./...", package, Passed),
        ("git log | head -3; go test ./... | tail", package, Passed),
        // pytest tells how the run went in one line.
        ("pytest | head -40", "3 passed in 0.10s", Passed),
        ("pytest | grep passed", "3 passed in 0.10s", Passed),
        // A file that could not be loaded is missing from the line on the tests.
        ("npx jest | tail", both.as_str(), Passed),
        ("npx jest | tail -1", tests, NotKnown),
        ("npx jest | grep Tests:", both.as_str(), NotKnown),
        ("npx vitest run | tail", vitest, Passed),
        ("npx vitest run | head", vitest, NotKnown),
    ] {
        assert_eq!(verdict(command, 0, output), expected, "{command}");
    }
    let failed = format!("{package}\nFAIL\tshop/web\t0.010s");
    assert_eq!(verdict("go test ./... | head -40", 0, &failed), Failed);
}

#[test]
fn passes_say_nothing_of_what_else_a_pipe_hid() {
    let one = "3 passed in 0.10s";
    let two = "3 passed in 0.10s\n4 passed in 0.10s";
    for (command, output, expected) in [
        ("mypy src | tail -3; pytest -q | tail -3", one, NotKnown),
        ("mypy src && pytest -q | tail -3", one, Passed),
        ("ls | head; pytest -q", one, Passed),
        // A build tool can fail after the tests passed.
        ("make check | tail", one, NotKnown),
        ("npm test | tail", one, NotKnown),
        ("make check", one, Passed),
        // The other run crashed before its summary.
        ("pytest web | tail; pytest api | tail", one, NotKnown),
        ("pytest web | tail; pytest api | tail", two, Passed),
        (
            "for each in web api; do pytest $each | tail; done",
            one,
            NotKnown,
        ),
        ("while ls; do pytest | tail; done", one, NotKnown),
        ("while pytest | tail; do ls; done", one, NotKnown),
        ("for ((;;)); do pytest | tail; done", one, NotKnown),
        ("check() { pytest | tail; }; check", one, NotKnown),
        ("for each in web api; do pytest $each; done", one, Passed),
        // Too little coverage fails a run, in a line that is not among the last ones.
        ("pytest --cov-fail-under=90 | tail -1", one, NotKnown),
        ("pytest --cov-fail-under=90", one, Passed),
        ("npx jest --coverage=false | tail", one, Passed),
    ] {
        assert_eq!(verdict(command, 0, output), expected, "{command}");
    }
}

#[test]
fn a_failure_before_a_run_that_passed_is_told_with_no_verdict_on_it() {
    let output = "1 failed in 0.10s\n1 passed in 0.10s";
    for (command, expected) in [
        ("pytest -x || pytest --lf", Ended),
        ("pytest web && pytest api", Ended),
        ("cd web && { pytest -x || pytest --lf; }", Ended),
        // These go on after a failure.
        ("pytest web; pytest api", Failed),
        ("pytest web\npytest api", Failed),
        ("pytest web & pytest api", Failed),
        ("pytest web &", Failed),
        ("pytest || true", Failed),
        ("pytest -x || pytest --lf || true", Failed),
        ("pytest -x || pytest --lf | tail", Failed),
        ("(pytest web || echo failed) && pytest api", Failed),
        ("pytest web || true && pytest api", Failed),
        ("pytest web || [[ x ]]", Failed),
        ("! pytest", Failed),
        ("if pytest; then ls; fi", Failed),
        ("if ls; then ls; elif pytest; then ls; fi", Failed),
        ("while pytest; do ls; done", Failed),
        ("until ls; do pytest; done", Failed),
        ("for each in web api; do pytest $each; done", Failed),
        ("for ((;;)); do pytest; done", Failed),
        ("check() { pytest; }; check", Failed),
        ("coproc pytest", Failed),
        ("echo \"$(pytest)\"", Failed),
        ("cat <<EOF\n$(pytest)\nEOF", Failed),
        ("cat <(pytest)", Failed),
        ("cat < <(pytest)", Failed),
        ("trap pytest EXIT", Failed),
        // A build tool can end well after its tests failed.
        ("make test", Failed),
        ("make test && pytest", Failed),
    ] {
        let result = CommandResult::new(command, 0, output);
        assert_eq!(result.verdict, expected, "{command}");
        assert!(result.tests_and_exit_code_disagree(), "{command}");
        assert_eq!(verdict(command, 1, output), Failed, "{command}");
    }
}

#[test]
fn tests_that_an_alias_of_git_runs_fail_a_command_that_goes_on_after_them() {
    let command = "git -c alias.check='!pytest -q' check; echo done";
    assert_eq!(
        verdict(command, 0, "1 failed, 5 passed in 0.06s\ndone\n"),
        Failed
    );
    assert_eq!(verdict(command, 0, "6 passed in 0.06s\ndone\n"), Passed);
}
