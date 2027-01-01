//! Finds the line of a failed command's output that says why it failed.

/// How the line begins in which a program says what went wrong.
const STARTS: [&str; 6] = ["E  ", "error", "Error", "ERROR", "fatal:", "panic:"];

/// What stands in the line in which a program says what went wrong, after the name of the error or of
/// the place.
const MARKS: [&str; 4] = ["Error: ", "Exception: ", " error: ", "panicked at "];

/// The line of `output` that says why a command failed, as far as its words tell, or else its last line.
/// None when it printed nothing. Of several such lines it is the last one, since a program tells of what
/// stopped it at the end.
pub(crate) fn failure_reason(output: &str) -> Option<&str> {
    let lines = || output.lines().rev().filter(|line| !line.trim().is_empty());
    let says_why = |line: &&str| {
        let line = line.trim_start();
        STARTS.iter().any(|start| line.starts_with(start))
            || MARKS.iter().any(|mark| line.contains(mark))
    };
    let reason = lines().find(says_why).or_else(|| lines().next())?.trim();
    // pytest puts this letter in front of what it explains.
    Some(reason.strip_prefix("E  ").map_or(reason, str::trim_start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_that_says_what_went_wrong_is_found_among_the_others() {
        let pytest = "F.\n>       assert valid(2, 30) is False\n\
            E       AssertionError: assert True is False\n\n\
            tests/test_dates.py:14: AssertionError\n1 failed, 1 passed in 0.06s\n";
        let cargo = "error[E0308]: mismatched types\n --> src/a.rs:3:5\n\n\
            error: could not compile `dates`\n";
        for (output, reason) in [
            (pytest, "AssertionError: assert True is False"),
            (cargo, "error: could not compile `dates`"),
            (
                "Traceback (most recent call last):\n  File \"a.py\", line 1\nValueError: bad day\n",
                "ValueError: bad day",
            ),
            (
                "src/a.py:4:1: F401 `os` imported but unused\n\n",
                "src/a.py:4:1: F401 `os` imported but unused",
            ),
            ("make: *** [test] Error 1\n", "make: *** [test] Error 1"),
        ] {
            assert_eq!(failure_reason(output), Some(reason), "{output}");
        }
        assert_eq!(failure_reason("\n  \n"), None);
    }
}
