//! Finds the programs in a command that try out the work so far, and tells when one tries as much as
//! another.

use std::collections::BTreeMap;

use crate::check_command::as_run;
use crate::command_result::only_shows;
use crate::command_walk::{Call, Walk, WhenItFails, walk_command};
use crate::project_runner::{
    FETCHING_WORDS, LAUNCHERS, TEST_PROGRAMS, TestRun, started_program, test_run,
};
use crate::wrapper_command::{Word, program_name};

/// Programs that only look through a project's code for faults or run its tests, beside those that
/// [`test_run`] knows by name.
const CHECKERS: [&str; 15] = [
    "ctest",
    "eslint",
    "flake8",
    "golangci-lint",
    "mypy",
    "nox",
    "pre-commit",
    "pylint",
    "pyright",
    "ruff",
    "shellcheck",
    "staticcheck",
    "tox",
    "tsc",
    "unittest",
];

/// Those of them that do something else for each first word.
const CHECKERS_WITH_COMMANDS: [&str; 3] = ["golangci-lint", "pre-commit", "ruff"];

/// Programs that write the code anew, each with the options that make it only tell of what it would
/// change and fail when that is something.
const FORMATTERS: [(&str, &[&str]); 5] = [
    ("black", &["--check"]),
    ("cargo fmt", &["--check"]),
    ("isort", &["--check", "--check-only", "-c"]),
    ("prettier", &["--check", "--list-different", "-c", "-l"]),
    ("ruff format", &["--check", "--diff"]),
];

/// Programs that start whatever is named after them, so that they say nothing of what runs.
const RUN_ANYTHING: [&str; 8] = [
    "bun", "bundle", "deno", "docker", "hatch", "npx", "poetry", "uv",
];

/// Programs that fetch what a project needs when they are given no word.
const FETCH_WITHOUT_A_WORD: [&str; 4] = ["composer", "npm", "pnpm", "yarn"];

/// How a word in the name of a target or a script starts when that tries out the work.
const TRYING_WORDS: [&str; 8] = [
    "all", "build", "check", "compile", "lint", "test", "type", "verify",
];

/// Options of a build tool whose value is the word after them and names no target.
const TARGETLESS_OPTIONS: [&str; 4] = ["-C", "-f", "-j", "-p"];

/// Options of a test program that change what it prints or how long it takes, and not what it tries.
const HARMLESS_OPTIONS: [&str; 12] = [
    "--colors",
    "--no-header",
    "--quiet",
    "--runInBand",
    "--verbose",
    "-q",
    "-qq",
    "-rA",
    "-ra",
    "-v",
    "-vv",
    "-x",
];

/// Those with a value, in the same word after the sign `=` or in the next one.
const HARMLESS_OPTIONS_WITH_A_VALUE: [&str; 5] =
    ["--color", "--tb", "--timeout", "-count", "-timeout"];

/// Options with a value that keep only the tests with some name or mark.
const NAMING_OPTIONS: [&str; 6] = ["--testNamePattern", "-k", "-m", "-run", "-t", "--filter"];

/// Other options of a test program that make it try less than with no word at all.
const PICKING_OPTIONS: [&str; 7] = [
    "--bin",
    "--deselect",
    "--ignore",
    "--last-failed",
    "--lf",
    "--lib",
    "--test",
];

/// Options that make Cargo take every package.
const EVERY_PACKAGE: [&str; 2] = ["--all", "--workspace"];

/// Options that make a check only tell something about itself.
const TELLING_OPTIONS: [&str; 8] = [
    "--co",
    "--collect-only",
    "--fixtures",
    "--help",
    "--list",
    "--version",
    "-V",
    "-h",
];

/// Programs that print their version for `-v`, which makes others print more.
const TELL_THEIR_VERSION: [&str; 5] = ["eslint", "jest", "jest.js", "tsc", "vitest"];

/// The programs in a command that try out the work so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct WorkChecks {
    /// Those programs, in their order.
    pub(crate) all: Vec<WorkCheck>,
    /// Whether the command can also fail when something else in it does.
    pub(crate) others_decide: bool,
}

/// A program in a command that tries out the work so far: it runs tests, builds the project or looks
/// through its code for faults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkCheck {
    /// What runs, such as `go test` or `ruff`.
    name: String,
    /// The folders that the command went into before it.
    folders: Vec<Word>,
    /// The variables that the command set for it.
    variables: BTreeMap<String, Word>,
    /// The words before its name that say more than its name does.
    started_with: Vec<Word>,
    /// The words after the name, without the harmless ones.
    words: Vec<Word>,
    /// Whether it tries all it can when it is given no word, as a test program does. A build tool does
    /// something else for each word.
    words_pick: bool,
    /// Whether it is a test program.
    pub(crate) is_test_program: bool,
    /// Whether the command can only end well when this ran and did too.
    pub(crate) decides: bool,
}

impl WorkCheck {
    /// Whether a run of this one tries all that a run of `other` does, as strictly. That is so when both
    /// are the same, when this one only leaves out which names or marks the tests have, and when it is
    /// the run of everything. When it can't tell, it says no.
    pub(crate) fn covers(&self, other: &WorkCheck) -> bool {
        let starts = self.folders.iter().chain(&self.started_with);
        let mut words = starts.chain(self.variables.values()).chain(&self.words);
        self.name == other.name
            && self.folders == other.folders
            && self.variables == other.variables
            && self.started_with == other.started_with
            && words.all(Option::is_some)
            && (self.words == other.words
                || (self.has_options_that_pick() && self.words == other.words_for_every_name())
                || self.is_the_whole_of(other))
    }

    /// Whether it is a program whose options in [`NAMING_OPTIONS`] and [`PICKING_OPTIONS`] pick tests.
    fn has_options_that_pick(&self) -> bool {
        self.is_test_program || self.name.starts_with("cargo ")
    }

    /// Its words without those that pick tests by name or by mark.
    fn words_for_every_name(&self) -> Vec<Word> {
        let mut kept = Vec::new();
        let mut words = self.words.iter().flatten();
        while let Some(word) = words.next() {
            if NAMING_OPTIONS.contains(&option_name(word)) {
                if !word.contains('=') {
                    words.next();
                }
            } else {
                // Pytest takes `tests/test_dates.py::test_leap` for one test of a file.
                let file = word.split_once("::").filter(|_| self.name == "pytest");
                kept.push(Some(
                    file.map_or(word.as_str(), |(file, _)| file).to_owned(),
                ));
            }
        }
        kept
    }

    /// Whether it tries everything there is, and the words of `other` only made that one try less.
    fn is_the_whole_of(&self, other: &WorkCheck) -> bool {
        let is_cargo = self.name.starts_with("cargo ");
        let every_package = is_cargo && !self.words.is_empty();
        let is_whole = if every_package {
            self.words.iter().all(|word| is_in(word, &EVERY_PACKAGE))
        } else {
            self.words.is_empty()
        };
        let only_picks = |word: &Word| {
            !is_option(word.as_deref().unwrap_or(""))
                || (self.has_options_that_pick()
                    && (is_in(word, &NAMING_OPTIONS) || is_in(word, &PICKING_OPTIONS)))
                || (every_package
                    && (is_in(word, &EVERY_PACKAGE) || is_in(word, &["--package", "-p"])))
        };
        self.words_pick && is_whole && other.words.iter().all(only_picks)
    }
}

fn is_option(word: &str) -> bool {
    word.starts_with(['-', '+'])
}

/// The option in `word`, without the value that can follow the sign `=`.
fn option_name(word: &str) -> &str {
    word.split_once('=').map_or(word, |(option, _)| option)
}

/// Whether `word` is one of `options`, with or without a value after the sign `=`.
fn is_in(word: &Word, options: &[&str]) -> bool {
    word.as_deref()
        .is_some_and(|word| options.contains(&option_name(word)))
}

fn have_one_of(words: &[Word], options: &[&str]) -> bool {
    words.iter().any(|word| is_in(word, options))
}

/// The programs in `command` that try out the work.
pub(crate) fn work_checks(command: &str) -> WorkChecks {
    let walk = walk_command(command);
    checks_among(&walk.calls, &walk, command)
}

/// The programs in `command` that try out the work when it runs with `pipefail`.
pub(crate) fn work_checks_with_pipefail(command: &str) -> WorkChecks {
    let walk = walk_command(&as_run(command, true));
    // The first call is the one that sets the option.
    checks_among(walk.calls.get(1..).unwrap_or_default(), &walk, command)
}

/// Those among `calls`, which are of `walk`, the walk through `command`.
fn checks_among(calls: &[Call], walk: &Walk, command: &str) -> WorkChecks {
    let mut folders: Vec<Word> = Vec::new();
    let mut checks = WorkChecks {
        others_decide: !walk.unreadable.is_empty(),
        ..WorkChecks::default()
    };
    for call in calls {
        let decides = call.when_it_fails == WhenItFails::CommandFails;
        match started_program(call) {
            "cd" | "pushd" => {
                folders.extend(call.words.iter().skip(1).cloned());
                // What stands after a subshell runs outside the folder again.
                folders.extend(command.contains('(').then_some(None));
            }
            "popd" => folders.push(None),
            "export" | "sleep" => {}
            // The first can make the command end at any failure, and the second ends it.
            "set" | "exit" => checks.others_decide = true,
            _ => match work_check(call, &folders, walk) {
                Some(check) => checks.all.push(check),
                None => checks.others_decide |= decides && !only_shows(call),
            },
        }
    }
    checks
}

/// What `call`, one of those in `walk` and in the last of `folders`, tries out, or none when it does
/// something else.
fn work_check(call: &Call, folders: &[Word], walk: &Walk) -> Option<WorkCheck> {
    let (name, name_at, words_pick) = named_check(call)?;
    let after = &call.words[name_at + 1..];
    let tells_version = TELL_THEIR_VERSION.contains(&name.as_str()) && have_one_of(after, &["-v"]);
    let formatter = FORMATTERS.iter().find(|(formatter, _)| *formatter == name);
    let writes = formatter.is_some_and(|(_, only_check)| !have_one_of(after, only_check));
    if tells_version || writes || have_one_of(after, &TELLING_OPTIONS) {
        return None;
    }
    let is_test_program = test_run(call) == Some(TestRun::Direct);
    let mut words = if is_test_program {
        without_harmless(after)
    } else {
        after.to_vec()
    };
    if name == "vitest" {
        // It only keeps the program from waiting for changes.
        words.retain(|word| word.as_deref() != Some("run"));
    }
    if name.starts_with("go ") {
        name_the_folder(&mut words);
    }
    let says_no_more = |word: &Word| {
        let word = word.as_deref().unwrap_or("");
        ["-m", "exec", "python", "python3", "run"].contains(&word) || LAUNCHERS.contains(&word)
    };
    let before = call.words[..name_at].iter();
    let before = before.filter(|word| !says_no_more(word));
    Some(WorkCheck {
        folders: folders.to_vec(),
        variables: walk
            .set_variables
            .iter()
            .chain(call.passed_on.iter().flat_map(|set| set.iter()))
            .chain(&call.assignments)
            .cloned()
            .collect(),
        started_with: before.cloned().collect(),
        name,
        words,
        words_pick,
        is_test_program: is_test_program && !have_one_of(after, &["--no-run"]),
        decides: call.when_it_fails == WhenItFails::CommandFails && !walk.can_leave_parts_out,
    })
}

/// `words` without the harmless options and their values.
fn without_harmless(words: &[Word]) -> Vec<Word> {
    let mut kept = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if is_in(word, &HARMLESS_OPTIONS_WITH_A_VALUE) {
            if !word.as_deref().unwrap_or("").contains('=') {
                words.next();
            }
        } else if !is_in(word, &HARMLESS_OPTIONS) {
            kept.push(word.clone());
        }
    }
    kept
}

/// The name of what `call` tries the work out with, the place of the last word of that name, and
/// whether that tries all it can when no word follows. None when it does something else.
fn named_check(call: &Call) -> Option<(String, usize, bool)> {
    let program = started_program(call);
    let is_word = |word: &&str| !is_option(word) && !word.is_empty();
    let words = || call.words.iter().map(|word| word.as_deref().unwrap_or(""));
    let verb = words().enumerate().skip(1).find(|(_, word)| is_word(word));
    let (verb_at, verb) = verb.unwrap_or_default();
    match (program, verb) {
        ("cargo", "t") => return Some(("cargo test".to_owned(), verb_at, true)),
        ("cargo", "b" | "build" | "c" | "check" | "clippy" | "fmt" | "test")
        | ("go", "build" | "test" | "vet")
        | ("bun" | "deno", "test") => return Some((format!("{program} {verb}"), verb_at, true)),
        (_, verb) if FETCHING_WORDS.contains(&verb) => return None,
        _ => {}
    }
    let is_one = |name: &str| {
        TEST_PROGRAMS.contains(&name)
            || CHECKERS.contains(&name)
            || FORMATTERS.iter().any(|(formatter, _)| *formatter == name)
    };
    let starts_another = LAUNCHERS.contains(&program) || program.starts_with("python");
    let named = words()
        .enumerate()
        .map(|(at, word)| (at, program_name(word)))
        .find(|(_, name)| is_one(name));
    if let Some((at, name)) = named.filter(|_| starts_another || is_one(program)) {
        let command = words().nth(at + 1).filter(is_word);
        let command = command.filter(|_| CHECKERS_WITH_COMMANDS.contains(&name));
        return Some(match command {
            Some(command) => (format!("{name} {command}"), at + 1, true),
            None => (name.to_owned(), at, true),
        });
    }
    let mut targets = Vec::new();
    let mut after = words().skip(1);
    while let Some(word) = after.next() {
        if TARGETLESS_OPTIONS.contains(&word) {
            after.next();
        } else if is_word(&word) || word == "--build" {
            targets.push(word);
        }
    }
    let tries_out = |target: &&str| {
        let mut parts = target.split(|letter: char| !letter.is_ascii_alphanumeric());
        parts.any(|part| TRYING_WORDS.iter().any(|start| part.starts_with(start)))
    };
    let tries = if targets.is_empty() {
        !FETCH_WITHOUT_A_WORD.contains(&program)
    } else {
        targets.iter().any(tries_out)
    };
    let is_a_runner = test_run(call).is_some() && !RUN_ANYTHING.contains(&program);
    (is_a_runner && tries).then(|| (program.to_owned(), 0, false))
}

/// Makes the `words` of a Go command say that it does not take everything below its folder, unless it
/// does with `./...`, for which no word is left.
fn name_the_folder(words: &mut Vec<Word>) {
    let all = Some("./...".to_owned());
    if words.contains(&all) {
        words.retain(|word| *word != all);
    } else {
        words.push(Some(".".to_owned()));
    }
}
