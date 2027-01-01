//! A check that can never fail or that hides a failure is told from one that can fail.

use halter_core::check_command::{CheckFault, check_fault};

/// The last command in each check that always works, and what can be given instead.
#[test]
fn a_check_that_ends_well_whatever_happens_is_told_with_what_to_give_instead() {
    let cases = [
        ("pytest | head -5", "head -5", Some("pytest")),
        ("pytest 2>&1 | head -n 20", "head -n 20", Some("pytest")),
        ("pytest |& head -5", "head -5", Some("pytest")),
        (
            "cd api && pytest -k 'a b' | head",
            "head",
            Some("cd api && pytest -k 'a b'"),
        ),
        (
            "cd api && cd v2 && pytest | head",
            "head",
            Some("cd api && cd v2 && pytest"),
        ),
        ("pytest | grep FAILED | tail -5", "tail -5", Some("pytest")),
        ("pytest | grep -c x | tee log", "tee log", Some("pytest")),
        ("make test; echo done", "echo done", Some("make test")),
        ("make test\necho done", "echo done", Some("make test")),
        ("make test || true", "true", Some("make test")),
        ("make test || : ; echo", "echo", Some("make test")),
        // The pipe that is left runs with `pipefail`, so it can fail.
        (
            "make lint | tail; echo done",
            "echo done",
            Some("make lint | tail"),
        ),
        (
            "make lint | tail; pytest | grep x | wc -l",
            "wc -l",
            Some("make lint | tail; pytest"),
        ),
        (
            "test -f a && echo good || echo bad",
            "echo bad",
            Some("test -f a && echo good"),
        ),
        ("(pytest; echo done)", "(pytest; echo done)", None),
        ("{ pytest; true; }", "{ pytest; true; }", None),
        ("true", "true", None),
        ("echo tested | tail", "tail", None),
        // `find` takes the `\;` at its end.
        (
            r"find . -exec ./try {} \; || true",
            "true",
            Some(r"find . -exec ./try {} \;"),
        ),
        // What is taken out may be what checks.
        ("curl -s localhost | jq -e .ok | head -1", "head -1", None),
        ("git diff | grep TODO | wc -l", "wc -l", None),
        (
            "curl -s localhost | tail | head -1",
            "head -1",
            Some("curl -s localhost"),
        ),
        // What is left would take two lines.
        ("make a\nmake b; echo done", "echo done", None),
        (
            "écho=1; make é | head -5",
            "head -5",
            Some("écho=1; make é"),
        ),
    ];
    for (check, last, instead) in cases {
        let why = CheckFault::NeverFails {
            last: last.to_owned(),
            instead: instead.map(str::to_owned),
        };
        assert_eq!(check_fault(check), Some(why), "{check}");
    }
}

/// The reader at the end of the pipe that hides it, where Halter can't set `pipefail` for that pipe.
#[test]
fn a_check_with_a_pipe_that_goes_on_hiding_a_failure_is_told_by_what_reads_from_it() {
    let cases = [
        ("bash -c 'pytest | tail -5'", "tail"),
        ("cd api && sh -c 'pytest | tee log'", "tee"),
        ("bash -c \"sh -c 'pytest | cat'\"", "cat"),
        ("bash -c 'pytest | tee log | tail -5; true'", "tail"),
        // With `pipefail` for all of it, `curl` would fail when `grep` stops reading early.
        ("pytest | tail -5 && curl -s localhost | grep -q ok", "tail"),
        ("curl -s localhost | grep -q ok && pytest | tee log", "tee"),
    ];
    for (check, reader) in cases {
        let why = CheckFault::HidesAFailure {
            reader: reader.to_owned(),
        };
        assert_eq!(check_fault(check), Some(why), "{check}");
    }
}

#[test]
fn a_check_that_can_fail_or_that_halter_cannot_tell_of_is_let_through() {
    let checks = [
        "make test",
        "pytest | tail -5",
        "pytest | tee log | tail -3",
        "pytest | tee log-$(date +%s)",
        "pytest | tail -n $(nproc)",
        "pytest -n $(nproc | head -1) | tail -5",
        "test \"$(make port | tail -1)\" = 80 && curl -s localhost | grep -q ok",
        "diff <(make list | tail -5) list && curl -s localhost | grep -q ok",
        "cat log | tail -1 && curl -s localhost | grep -q ok",
        "set -o pipefail; pytest | tail -5 && curl -s localhost | grep -q ok",
        "bash -o pipefail -c 'pytest | tail -5'",
        "bash -c 'curl -s localhost | grep -q ok'",
        "bash -c 'cat log | tail -5'",
        "mypy . | tail -1 && pytest | tail -1",
        "pytest | grep passed",
        "curl -s localhost:8000 | grep -q ok",
        "! grep TODO notes | head -1",
        "test -f a && echo good",
        "echo start && make test",
        "false || make test",
        "make test; test -s log",
        "make test; [[ -s log ]]",
        // These can end before the last part or change how it ends.
        "set -e; make test; echo done",
        "bash -e -c 'make test; echo done'",
        "make test || exit 1; echo done",
        "trap 'exit 1' ERR; make test; echo done",
        // A file or a variable can be missing, and a redirect can fail.
        "make test; cat report",
        "cd api",
        "cd api || make test",
        "! cd api && echo none",
        "make test && cd api && echo done",
        "cd api && make test && echo done",
        "cd api || make test && echo done",
        "make test | head -5 log",
        "make test; head -5",
        "make test; echo done > /no-such/file",
        "make test; x=1 echo done",
        "make test & ",
        "if make test; then echo good; fi",
        "make test; (echo done) > log",
        "echo 'not closed",
        "",
    ];
    for check in checks {
        assert_eq!(check_fault(check), None, "{check}");
    }
}
