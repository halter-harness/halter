//! Reads how many tests passed and failed from what a test program printed.

use crate::test_file::is_test_file;
use crate::tool::error_lines::without_colours;

/// What the summary lines of pytest, `cargo test`, `go test`, Jest and Vitest say, added up.
///
/// They are the lines that were printed. When a pipe or Halter cut the output, more tests can have
/// run than these count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TestCounts {
    /// Tests that failed.
    pub failed: u64,
    /// Errors outside the tests themselves, such as a test file that could not be loaded.
    pub errors: u64,
    /// Tests that passed. `go test` tells only of whole packages.
    pub passed: u64,
    /// Go packages whose tests all passed.
    pub packages_passed: u64,
    /// Whether a line says that the run failed, with or without a number of tests.
    pub run_failed: bool,
    /// Whether one line alone does not tell how the run went, so that a filter can hide the one that
    /// says it failed.
    pub(crate) in_parts: bool,
    /// How many results they hold: of a pytest run, a Jest or Vitest run, a Go package or a Cargo test
    /// program.
    pub(crate) results: usize,
}

impl TestCounts {
    /// Whether any of them says that something failed.
    #[must_use]
    pub fn is_failure(&self) -> bool {
        self.failed > 0 || self.errors > 0 || self.run_failed
    }

    fn add(&mut self, other: TestCounts) {
        self.failed = self.failed.saturating_add(other.failed);
        self.errors = self.errors.saturating_add(other.errors);
        self.passed = self.passed.saturating_add(other.passed);
        self.packages_passed = self.packages_passed.saturating_add(other.packages_passed);
        self.run_failed |= other.run_failed;
        self.in_parts |= other.in_parts;
        self.results += other.results;
    }

    /// Adds `number` of what a summary line calls `name`.
    fn count(&mut self, number: u64, name: &str) {
        match name {
            "failed" | "subtests failed" => self.failed = self.failed.saturating_add(number),
            "error" | "errors" => self.errors = self.errors.saturating_add(number),
            "passed" => self.passed = self.passed.saturating_add(number),
            _ => {}
        }
    }
}

/// The counts in the `output` of a command that ran tests, or none when no line has any. A run in
/// which no test ran has none.
pub(crate) fn test_counts(output: &str) -> Option<TestCounts> {
    let mut counts = TestCounts::default();
    let mut after_a_go_package = false;
    let mut lines = output.lines().peekable();
    while let Some(line) = lines.next() {
        let line = without_colours(line);
        let line = line.trim_end();
        let go = go_package(line).or_else(|| go_test(line));
        // Go ends a failed run of several packages with this word alone. Any other program can
        // print it too, so it counts only where Go puts it.
        let ends_a_go_run = line == "FAIL" && (after_a_go_package || lines.peek().is_none());
        if !line.is_empty() {
            after_a_go_package = go_package(line).is_some();
        }
        let found = go
            .or_else(|| ends_a_go_run.then(go_failure))
            .or_else(|| cargo(line))
            .or_else(|| pytest(line))
            .or_else(|| jest(line))
            .or_else(|| vitest(line))
            .or_else(|| failed_by_name(line))
            .or_else(|| too_little_coverage(line));
        counts.add(found.unwrap_or_default());
    }
    let says_something = counts.is_failure() || counts.passed > 0 || counts.packages_passed > 0;
    says_something.then_some(counts)
}

/// `== 1 failed, 5 passed in 0.06s ==`, with or without the signs around it.
fn pytest(line: &str) -> Option<TestCounts> {
    let (items, time) = line.trim_matches(['=', ' ']).rsplit_once(" in ")?;
    let seconds = time.split(' ').next()?.strip_suffix('s')?;
    seconds.parse::<f64>().ok()?;
    let mut counts = counted(items, ", ")?;
    counts.results = 1;
    Some(counts)
}

/// `test result: FAILED. 3 passed; 1 failed; 0 ignored; ...`, one for each test program, and the error
/// that says a test program failed. Without it one that crashed would go unseen, since it prints no
/// result.
fn cargo(line: &str) -> Option<TestCounts> {
    let line = line.trim_start();
    if let Some(result) = line.strip_prefix("test result: ") {
        let (word, items) = result.split_once(". ")?;
        let items = items.split("; ").take_while(|item| !item.contains(" in "));
        let mut counts = all_counted(items)?;
        counts.run_failed = word == "FAILED";
        counts.in_parts = true;
        counts.results = 1;
        return Some(counts);
    }
    let error = line.strip_prefix("error: ")?;
    let some_failed = error.ends_with(" target failed:") || error.ends_with(" targets failed:");
    (some_failed || error.starts_with("test failed, to rerun pass ")).then(|| TestCounts {
        run_failed: true,
        in_parts: true,
        ..TestCounts::default()
    })
}

/// `--- FAIL: TestLeapYear (0.00s)`. A test inside another one is set in, and is not counted again.
fn go_test(line: &str) -> Option<TestCounts> {
    line.starts_with("--- FAIL: ").then(|| TestCounts {
        failed: 1,
        ..go_failure()
    })
}

/// `ok`, `FAIL` or `?` with a tab and the package after it.
fn go_package(line: &str) -> Option<TestCounts> {
    let (word, package) = line.split_once('\t')?;
    match word.trim_end() {
        "ok" => Some(TestCounts {
            packages_passed: u64::from(!package.ends_with("[no tests to run]")),
            in_parts: true,
            results: 1,
            ..TestCounts::default()
        }),
        "FAIL" => Some(go_failure()),
        "?" => Some(TestCounts::default()),
        _ => None,
    }
}

fn go_failure() -> TestCounts {
    TestCounts {
        run_failed: true,
        in_parts: true,
        ..TestCounts::default()
    }
}

/// `Tests:       1 failed, 10 passed, 11 total`, and the same for the files, of which one that could
/// not be loaded has no test that failed.
fn jest(line: &str) -> Option<TestCounts> {
    let line = line.trim_start();
    let (is_files, items) = match line.strip_prefix("Tests: ") {
        Some(items) => (false, items),
        None => (true, line.strip_prefix("Test Suites: ")?),
    };
    let counts = counted(items.trim_start(), ", ")?;
    Some(if is_files {
        of_files(counts)
    } else {
        of_js_tests(counts)
    })
}

/// `Tests  1 failed | 10 passed (11)`, the same for the files, and `Errors  1 error`.
fn vitest(line: &str) -> Option<TestCounts> {
    let line = line.trim_start();
    if let Some(errors) = line.strip_prefix("Errors  ") {
        return counted(errors, " | ").map(of_js_tests);
    }
    let (is_files, items) = match line.strip_prefix("Tests  ") {
        Some(items) => (false, items),
        None => (true, line.strip_prefix("Test Files  ")?),
    };
    let (items, _) = items.strip_suffix(')')?.rsplit_once(" (")?;
    let counts = counted(items, " | ")?;
    Some(if is_files {
        of_files(counts)
    } else {
        of_js_tests(counts)
    })
}

/// The line on a test or a file that failed: `FAILED tests/test_dates.py::test_leap_year - ...` of
/// pytest and `FAIL src/dates.test.ts` of Jest and Vitest. It is all that is left of a failure when
/// a pipe cut the summary, and a test can have several, so it adds no number.
fn failed_by_name(line: &str) -> Option<TestCounts> {
    let named = if let Some(test) = line.strip_prefix("FAILED ") {
        test.contains("::")
    } else {
        let file = line.trim_start().strip_prefix("FAIL ")?.trim_start();
        is_test_file(file.split(' ').next()?)
    };
    named.then(|| TestCounts {
        run_failed: true,
        ..TestCounts::default()
    })
}

/// The line of a coverage tool of pytest, Jest or Vitest that fails a run whose tests all passed.
fn too_little_coverage(line: &str) -> Option<TestCounts> {
    let says_so = line.starts_with("FAIL Required test coverage of ")
        || (line.starts_with("Jest: ") && line.contains(" coverage threshold for "))
        || (line.starts_with("ERROR: Coverage for ") && line.contains(" does not meet "));
    says_so.then(|| TestCounts {
        run_failed: true,
        ..TestCounts::default()
    })
}

/// What the counts of test files say of the run. The tests in them have a line of their own. The run
/// has its result here, since a file that could not be loaded is missing from that other line.
fn of_files(files: TestCounts) -> TestCounts {
    TestCounts {
        run_failed: files.failed > 0,
        in_parts: true,
        results: 1,
        ..TestCounts::default()
    }
}

fn of_js_tests(tests: TestCounts) -> TestCounts {
    TestCounts {
        in_parts: true,
        ..tests
    }
}

/// The counts in a list such as `1 failed, 5 passed`, or none when a part of it is not a number and a
/// name.
fn counted(items: &str, between: &str) -> Option<TestCounts> {
    all_counted(items.split(between))
}

fn all_counted<'a>(items: impl Iterator<Item = &'a str>) -> Option<TestCounts> {
    let mut counts = TestCounts::default();
    for item in items {
        let (number, name) = item.trim().split_once(' ')?;
        counts.count(number.parse().ok()?, name);
    }
    Some(counts)
}
