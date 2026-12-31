//! Picks the lines of a long output that name an error, so they are shown when the part they are
//! in is left out.

use crate::tool::kept_ends::{output_text, whole_chars_end};

/// The line before the lines that are kept.
pub(crate) const ERROR_LINES_LINE: &str = "[Lines in that part that name an error:]";

/// The line after them, before the end of the output.
pub(crate) const GOES_ON_LINE: &str = "[The end of the output:]";

/// How many lines are kept. The first ones are, since later errors often follow from them.
const MOST_LINES: usize = 10;

/// How much of one line is looked at and kept.
const MOST_LINE_BYTES: usize = 200;

/// Words that make a line one about an error, in any case.
const ERROR_WORDS: [&str; 8] = [
    "error",
    "errors",
    "failed",
    "failure",
    "failures",
    "fatal",
    "panicked",
    "exception",
];

/// How the names of many error types end, such as `ValueError`.
const ERROR_ENDINGS: [&str; 2] = ["Error", "Exception"];

/// The words that make an error word say all is well, as in "0 tests failed" and "Errors: 0".
const NONE: [&str; 2] = ["0", "no"];

/// Words a test runner prints on the line of a test that passed, whatever the test's name says.
const PASSED: [&str; 2] = ["PASSED", "PASS"];

/// The first lines of a stream that name an error.
#[derive(Debug, Default)]
pub(crate) struct ErrorLines {
    found: Vec<ErrorLine>,
    /// The start of the line that has not ended yet.
    line: Vec<u8>,
    total: u64,
}

#[derive(Debug)]
struct ErrorLine {
    text: String,
    /// How many bytes of the stream there were when the line ended.
    ends_at: u64,
}

impl ErrorLines {
    /// Takes the next bytes of the stream.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|&byte| byte == b'\n') {
            if self.found.len() == MOST_LINES {
                return;
            }
            let part = piece.strip_suffix(b"\n").unwrap_or(piece);
            let room = MOST_LINE_BYTES - self.line.len();
            self.line.extend_from_slice(&part[..part.len().min(room)]);
            self.total += piece.len() as u64;
            if part.len() < piece.len() {
                self.end_line();
            }
        }
    }

    /// The lines found that end within the first `bytes` bytes of the stream.
    pub(crate) fn within(self, bytes: u64) -> Vec<String> {
        let found = self.found.into_iter();
        found
            .take_while(|line| line.ends_at <= bytes)
            .map(|line| line.text)
            .collect()
    }

    fn end_line(&mut self) {
        let text = output_text(&self.line[..whole_chars_end(&self.line)]);
        self.line.clear();
        let text = without_colours(&text);
        let text = text.trim();
        if names_an_error(text) && self.found.iter().all(|line| line.text != text) {
            self.found.push(ErrorLine {
                text: text.to_owned(),
                ends_at: self.total,
            });
        }
    }
}

/// `lines` between a line that says what they are and one that says the output goes on, or nothing
/// when there are none.
pub(crate) fn shown_between(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    format!("{ERROR_LINES_LINE}\n{}\n{GOES_ON_LINE}\n", lines.join("\n"))
}

fn names_an_error(line: &str) -> bool {
    let words: Vec<&str> = line
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if words.last() == Some(&"ok") || words.iter().any(|word| PASSED.contains(word)) {
        return false;
    }
    words.iter().enumerate().any(|(at, word)| {
        let names_one = ERROR_ENDINGS.iter().any(|ending| word.ends_with(ending))
            || is_one_of(&ERROR_WORDS, word);
        let none_before = words[at.saturating_sub(2)..at]
            .iter()
            .any(|before| is_one_of(&NONE, before));
        names_one && !none_before && words.get(at + 1) != Some(&"0")
    })
}

/// `line` without the terminal codes that set a colour, whose letters would stick to its words.
pub(crate) fn without_colours(line: &str) -> String {
    let mut pieces = line.split("\u{1b}[");
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        // A code is digits and one letter.
        let code = piece.find(|letter: char| !letter.is_ascii_digit() && letter != ';');
        text.push_str(
            code.and_then(|end| piece.get(end + 1..))
                .unwrap_or_default(),
        );
    }
    text
}

fn is_one_of(words: &[&str], word: &str) -> bool {
    words.iter().any(|one| one.eq_ignore_ascii_case(word))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(chunks: &[&[u8]]) -> Vec<String> {
        let mut lines = ErrorLines::default();
        for chunk in chunks {
            lines.push(chunk);
        }
        lines.within(u64::MAX)
    }

    #[test]
    fn a_line_that_names_an_error_is_told_from_one_that_does_not() {
        for line in [
            "error[E0308]: mismatched types",
            "make: *** [all] Error 2",
            "ValueError: day is out of range",
            "java.lang.NullPointerException",
            "FAILED tests/test_dates.py::test_leap_year",
            "thread 'main' panicked at src/main.rs:3",
            "10 failed, 2 passed",
            "fatal: not a git repository",
            "0 warnings, 3 errors",
            "Tests run: 5, Failures: 1, Errors: 0",
            "test dates::leap_year ... FAILED",
        ] {
            assert!(names_an_error(line), "{line}");
        }
        for line in [
            "",
            "Compiling thiserror v2.0.0",
            "0 errors, 2 warnings",
            "No errors found",
            "12 passed; 0 failed",
            "0 tests failed",
            "Tests run: 5, Failures: 0, Errors: 0, Skipped: 0",
            "0  failed",
            "test parse_error_is_shown ... ok",
            "tests/test_a.py::test_error PASSED [ 10%]",
            "--- PASS: TestError (0.00s)",
            "terrors of the deep",
        ] {
            assert!(!names_an_error(line), "{line}");
        }
    }

    #[test]
    fn a_coloured_line_is_found_and_shown_without_its_colours() {
        assert_eq!(
            found(&[b"\x1b[0m\x1b[1;31merror\x1b[0m\x1b[K: no such file \x1b[1mmain.c\n"]),
            ["error: no such file main.c"]
        );
    }

    #[test]
    fn a_line_that_comes_in_pieces_is_found_whole_and_once() {
        let lines = found(&[
            b"ok\n  err",
            b"or: one\nok\nerror",
            b": one\nerror: two\nerror: not e",
        ]);
        assert_eq!(lines, ["error: one", "error: two"]);
    }

    #[test]
    fn the_first_lines_are_kept_and_no_more_than_fit() {
        let many: Vec<String> = (1..=30).map(|n| format!("error {n}")).collect();
        assert_eq!(found(&[many.join("\n").as_bytes()]), many[..MOST_LINES]);
    }

    #[test]
    fn a_long_line_keeps_its_start_and_splits_no_character() {
        let line = format!("error: {}\n", "é".repeat(MOST_LINE_BYTES));
        let kept = found(&[line.as_bytes()]);
        assert_eq!(
            kept,
            [format!("error: {}", "é".repeat((MOST_LINE_BYTES - 7) / 2))]
        );
        let pieces: Vec<&[u8]> = line.as_bytes().chunks(150).collect();
        assert_eq!(found(&pieces), kept);
        assert_eq!(found(&[b"error: \0\n"]), ["error: \u{FFFD}"]);
    }

    #[test]
    fn a_line_that_ends_after_the_place_asked_for_is_not_given() {
        let lines = || {
            let mut lines = ErrorLines::default();
            lines.push(b"error 1\nerror 2\n");
            lines
        };
        assert_eq!(lines().within(16), ["error 1", "error 2"]);
        assert_eq!(lines().within(15), ["error 1"]);
        assert_eq!(lines().within(7), Vec::<String>::new());
    }
}
