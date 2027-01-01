//! The words on how a command went, the same wherever Halter shows it.

use halter_core::command_result::{CommandResult, CommandVerdict};
use halter_core::test_counts::TestCounts;

/// What stands for a result that a pipe hid.
const NOT_KNOWN: &str = "result not known";

/// The counts of the tests, as in `1 failed, 5 passed`.
fn count_words(tests: &TestCounts) -> String {
    let counted = |count: u64, one: &str, more: &str| match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        _ => Some(format!("{count} {more}")),
    };
    let has_number = tests.failed > 0 || tests.errors > 0;
    let parts = [
        (tests.run_failed && !has_number).then(|| "test run failed".to_owned()),
        counted(tests.failed, "failed", "failed"),
        counted(tests.errors, "error", "errors"),
        counted(tests.passed, "passed", "passed"),
        counted(tests.packages_passed, "package passed", "packages passed"),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// How a command went, in a few words. The exit code is in them when there is no count, and when
/// it says something else than the count.
pub(crate) fn result_words(result: &CommandResult) -> String {
    let code = result.exit_code;
    match (&result.tests, result.verdict) {
        (Some(tests), CommandVerdict::NotKnown) => format!("{}, {NOT_KNOWN}", count_words(tests)),
        (Some(tests), _) if result.tests_and_exit_code_disagree() => {
            format!("{}, exit code {code}", count_words(tests))
        }
        (Some(tests), _) => count_words(tests),
        (None, CommandVerdict::Passed | CommandVerdict::Ended) => "finished".to_owned(),
        (None, CommandVerdict::Failed) => format!("failed with exit code {code}"),
        (None, CommandVerdict::NotKnown) => NOT_KNOWN.to_owned(),
    }
}

/// What a command that failed says of it: the counts of its tests, or its exit code.
pub(crate) fn failure_words(result: &CommandResult) -> String {
    match &result.tests {
        Some(_) => result_words(result),
        None => format!("exit code {}", result.exit_code),
    }
}

/// How a command went in the fewest words: how many tests failed where some did, or else how many
/// passed, unless the exit code says something else or a pipe hid it.
pub(crate) fn fewest_words(result: &CommandResult) -> String {
    let has_failed_tests = result.tests.is_some_and(|tests| tests.is_failure());
    if !has_failed_tests && result.verdict == CommandVerdict::NotKnown {
        return NOT_KNOWN.to_owned();
    }
    if !has_failed_tests && result.tests_and_exit_code_disagree() {
        return format!("exit code {}", result.exit_code);
    }
    let words = match result.verdict {
        CommandVerdict::Failed => failure_words(result),
        CommandVerdict::Passed | CommandVerdict::Ended | CommandVerdict::NotKnown => {
            result_words(result)
        }
    };
    words.split(',').next().unwrap_or_default().to_owned()
}

/// What to add after the exit code where that is always told, or nothing when it says it all.
pub(crate) fn beside_exit_code(result: &CommandResult) -> String {
    let counts = result.tests.as_ref().map(count_words);
    let not_known = (result.verdict == CommandVerdict::NotKnown).then(|| NOT_KNOWN.to_owned());
    let mut words = String::new();
    for part in counts.into_iter().chain(not_known) {
        words.extend([", ", &part]);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_is_told_by_its_counts_and_by_the_exit_code_where_that_says_more() {
        for (command, code, output, words, beside) in [
            ("make", 0, "", "finished", ""),
            ("ls | head", 0, "", "finished", ""),
            ("make", 2, "", "failed with exit code 2", ""),
            (
                "make | tail",
                0,
                "",
                "result not known",
                ", result not known",
            ),
            ("pytest", 0, "1 passed in 0.1s", "1 passed", ", 1 passed"),
            (
                "pytest",
                1,
                "2 passed in 0.1s",
                "2 passed, exit code 1",
                ", 2 passed",
            ),
            (
                "pytest | tail",
                0,
                "1 failed, 2 passed, 1 error in 0.1s",
                "1 failed, 1 error, 2 passed, exit code 0",
                ", 1 failed, 1 error, 2 passed",
            ),
            (
                "pytest -x || pytest --lf",
                0,
                "1 failed in 0.1s\n1 passed in 0.1s",
                "1 failed, 1 passed, exit code 0",
                ", 1 failed, 1 passed",
            ),
            ("pytest", 1, "2 errors in 0.1s", "2 errors", ", 2 errors"),
            (
                "go test ./...",
                1,
                "ok  \tshop/web\t0.1s\nFAIL\tshop/dates [build failed]",
                "test run failed, 1 package passed",
                ", test run failed, 1 package passed",
            ),
            // A number says more than the line that the run failed.
            (
                "go test ./...",
                1,
                "--- FAIL: TestLeap (0.00s)\nFAIL\tshop/dates\t0.1s",
                "1 failed",
                ", 1 failed",
            ),
            (
                "npx vitest run",
                1,
                " Test Files  1 failed (1)\n     Errors  1 error",
                "1 error",
                ", 1 error",
            ),
            (
                "go test ./... | head",
                0,
                "ok  \tshop/web\t0.1s\nok  \tshop/api\t0.1s",
                "2 packages passed, result not known",
                ", 2 packages passed, result not known",
            ),
        ] {
            let result = CommandResult::new(command, code, output);
            assert_eq!(result_words(&result), words, "{command}: {output}");
            assert_eq!(beside_exit_code(&result), beside, "{command}: {output}");
        }
    }

    #[test]
    fn the_fewest_words_never_make_a_result_look_better_than_it_is() {
        for (command, output, code, words) in [
            ("pytest", "2 failed, 5 passed in 0.1s", 1, "2 failed"),
            ("pytest | tail", "2 failed, 5 passed in 0.1s", 0, "2 failed"),
            ("pytest", "5 passed, 1 skipped in 0.1s", 0, "5 passed"),
            ("pytest", "5 passed in 0.1s", 1, "exit code 1"),
            ("make", "", 2, "exit code 2"),
            (
                "make test | tail",
                "5 passed in 0.1s",
                0,
                "result not known",
            ),
        ] {
            let result = CommandResult::new(command, code, output);
            assert_eq!(fewest_words(&result), words, "{command}: {output}");
        }
    }
}
