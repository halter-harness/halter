//! What is known of how a command went. Its exit code alone does not tell: in `pytest | tail` it is
//! the one of `tail`.

use crate::approval::UnreadableReason;
use crate::command_walk::{Call, Walk, WhenItFails, walk_command};
use crate::project_runner::{TestRun, started_program, test_run};
use crate::repository_write::git_only_reads;
use crate::shell_invocation::CallInput;
use crate::test_counts::{TestCounts, test_counts};
use crate::tool::shell::NO_OUTPUT;
use crate::wrapper_command::{Word, program_name};

/// Programs that show files, folders or text. What a pipe hides of one is at most that there was
/// nothing to show, and the user can see that.
const SHOWING_PROGRAMS: [&str; 49] = [
    ":", "[", "awk", "basename", "cat", "cd", "cmp", "column", "cut", "date", "df", "diff",
    "dirname", "du", "echo", "egrep", "env", "fd", "fgrep", "file", "find", "grep", "head",
    "hexdump", "jq", "less", "ls", "nl", "od", "printf", "ps", "pwd", "readlink", "realpath", "rg",
    "sed", "seq", "sort", "stat", "strings", "tac", "tail", "tee", "test", "tr", "tree", "uniq",
    "wc", "yes",
];

/// Programs among them that end with the exit code 1 when they find nothing, or a difference, and with
/// a higher one when they fail.
const SEARCHING_PROGRAMS: [&str; 8] = ["[", "cmp", "diff", "egrep", "fgrep", "grep", "rg", "test"];

/// The words of `find` that start the program after them for the files it found.
const FIND_STARTS: [&str; 4] = ["-exec", "-execdir", "-ok", "-okdir"];

/// How a command that ran to its end went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandResult {
    /// What its exit code and its output say together.
    pub verdict: CommandVerdict,
    /// Its exit code.
    pub exit_code: i32,
    /// The counts of the tests it ran, or none when it ran none or printed none that Halter reads.
    pub tests: Option<TestCounts>,
}

/// What can be said of a command that ran to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandVerdict {
    /// It worked.
    Passed,
    /// Its exit code or a count of its tests says that it failed.
    Failed,
    /// It ended well, which says little: a pipe dropped the exit codes of programs that only show
    /// something, or tests failed before others in it passed.
    Ended,
    /// A pipe dropped the exit code that would tell, and no count of tests does.
    NotKnown,
}

impl CommandResult {
    /// How `command` went, which ended with `exit_code` and printed `output`. It is for people to
    /// read: Halter itself and the model go by the exit code.
    #[must_use]
    pub fn new(command: &str, exit_code: i32, output: &str) -> Self {
        let walk = walk_command(command);
        let may_run_tests = walk.calls.iter().any(|call| test_run(call).is_some());
        let tests = may_run_tests.then(|| test_counts(output)).flatten();
        let some_failed = tests.is_some_and(|tests| tests.is_failure());
        let verdict = if exit_code != 0 {
            CommandVerdict::Failed
        } else if some_failed && exit_code_tells_of_the_tests(&walk) {
            CommandVerdict::Ended
        } else if some_failed {
            CommandVerdict::Failed
        } else {
            without_a_failure(command, &walk, tests)
        };
        Self {
            verdict,
            exit_code,
            tests,
        }
    }

    /// Whether the counts of its tests say that it failed and its exit code that it worked, or the
    /// other way round.
    #[must_use]
    pub fn tests_and_exit_code_disagree(&self) -> bool {
        self.tests
            .is_some_and(|tests| tests.is_failure() == (self.exit_code == 0))
    }
}

/// Whether `command`, which ended with `exit_code` and printed `output` below the line that says so,
/// only looked for something that is not there, as `rg` says with the exit code 1. A program that
/// could not look prints why, and so does bash when it could not start one.
pub(crate) fn only_found_nothing(command: &str, exit_code: i32, output: &str) -> bool {
    if exit_code != 1 {
        return false;
    }
    let walk = walk_command(command);
    let is_blank = |line: &str| line.trim().is_empty() || line == NO_OUTPUT;
    let says_nothing = || output.lines().skip(1).all(is_blank);
    let bash_failed = || output.lines().any(|line| line.starts_with("bash: "));
    // The exit code of any other call is not the one that the command ended with.
    let decides = |call: &&Call| call.when_it_fails == WhenItFails::CommandFails;
    let deciding = || walk.calls.iter().filter(decides);
    // What feeds a search can fail unseen and leave nothing to find.
    let only_searched = || {
        deciding().next().is_some()
            && deciding().all(|call| says_no_with_1(call) && call.input != CallInput::Pipe)
    };
    walk.unreadable.is_empty()
        && walk.calls.iter().all(only_shows)
        && (says_nothing() || (only_searched() && !bash_failed()))
}

/// Whether the exit code 1 of `call` says that it found nothing or a difference, and any other one
/// but 0 that it failed.
fn says_no_with_1(call: &Call) -> bool {
    SEARCHING_PROGRAMS.contains(&started_program(call))
}

/// Whether the exit code 0 of the command that `walk` is of proves that its last test run passed. The
/// failures it printed are then those of an earlier try, as in `pytest || pytest --lf`.
fn exit_code_tells_of_the_tests(walk: &Walk) -> bool {
    let is_direct = |at: usize| walk.calls.get(at).and_then(test_run) == Some(TestRun::Direct);
    let mut ends_with_a_run = false;
    for call in &walk.calls {
        match (test_run(call), call.when_it_fails) {
            (None, _) => {}
            (Some(TestRun::Direct), WhenItFails::AnotherRuns(other)) if is_direct(other) => {}
            (Some(TestRun::Direct), WhenItFails::CommandFails) => ends_with_a_run = true,
            // A build tool can end well after its tests failed.
            (Some(TestRun::ByAProject), _)
            | (_, WhenItFails::AnotherRuns(_) | WhenItFails::CanGoUnseen) => return false,
        }
    }
    ends_with_a_run
}

/// What can be said of `command`, which `walk` is of, when it ended with exit code 0 and `tests`, if
/// it printed any, tell of no failure.
fn without_a_failure(command: &str, walk: &Walk, tests: Option<TestCounts>) -> CommandVerdict {
    let is_unread = walk.unreadable.iter().any(|reason| match reason {
        UnreadableReason::DoesNotParse | UnreadableReason::TooLong | UnreadableReason::TooDeep => {
            true
        }
        UnreadableReason::WordNotLiteral
        | UnreadableReason::RunsBuiltText
        | UnreadableReason::WordsByAnotherPath => false,
    });
    if is_unread && command.contains('|') {
        return CommandVerdict::NotKnown;
    }
    let is_direct = |call: &&Call| test_run(call) == Some(TestRun::Direct);
    let direct_runs = walk.calls.iter().filter(is_direct).count();
    let has_passed = |call: &Call| {
        is_direct(&call)
            && !call.is_repeated
            && !measures_coverage(call)
            && tests.is_some_and(|tests| {
                if tests.in_parts {
                    // Nobody can tell which of two runs a part belongs to.
                    direct_runs == 1 && !call.may_hide_its_failure
                } else {
                    tests.runs_in_one_line >= direct_runs
                }
            })
    };
    let dropped = || walk.calls.iter().filter(|call| call.exit_code_is_dropped);
    if !dropped().all(|call| only_shows(call) || has_passed(call)) {
        CommandVerdict::NotKnown
    } else if tests.is_some() || dropped().next().is_none() {
        CommandVerdict::Passed
    } else {
        CommandVerdict::Ended
    }
}

/// Whether `call` measures how much of the code its tests reach. Too little of that fails a run whose
/// tests all passed, in a line that a pipe can cut.
fn measures_coverage(call: &Call) -> bool {
    let mut words = call.words.iter().flatten();
    words.any(|word| word.starts_with("--cov") && !word.ends_with("=false"))
}

/// Whether `call` only shows something, so that nothing is lost when it fails.
pub(crate) fn only_shows(call: &Call) -> bool {
    let Some(first) = call.words.first() else {
        return shows_as_a_wrapper(call);
    };
    match first.as_deref().map(program_name) {
        Some("git") => git_only_reads(&call.words[1..]),
        Some("find") => {
            let mut parts = call.words.split(|word| {
                let word = word.as_deref().unwrap_or("");
                FIND_STARTS.contains(&word)
            });
            let itself = parts.next().unwrap_or_default();
            !call.words.contains(&Some("-delete".to_owned())) && shows(itself) && parts.all(shows)
        }
        _ => shows(&call.words),
    }
}

/// Whether the program of `words` is one that shows something and none of its options makes it
/// change a file or start another program.
fn shows(words: &[Word]) -> bool {
    let Some(Some(program)) = words.first() else {
        return false;
    };
    let program = program_name(program);
    let is_short = |word: &str, letters: &[char]| {
        word.starts_with('-') && !word.starts_with("--") && word.contains(letters)
    };
    let does_more = |word: &str| match program {
        "sed" => is_short(word, &['i']) || word.starts_with("--in-place"),
        "awk" => word == "inplace",
        "fd" => is_short(word, &['x', 'X']) || word.starts_with("--exec"),
        "sort" => is_short(word, &['o']) || word.starts_with("--output"),
        _ => false,
    };
    SHOWING_PROGRAMS.contains(&program) && !words[1..].iter().flatten().any(|word| does_more(word))
}

/// Whether `call` is `env` or `command -v`, which start the program after them when there is one.
fn shows_as_a_wrapper(call: &Call) -> bool {
    let last = call.wrapped.last().map_or(&[][..], Vec::as_slice);
    match last {
        [Some(program)] => program_name(program) == "env",
        [Some(program), Some(option), ..] => {
            program == "command" && matches!(option.as_str(), "-v" | "-V")
        }
        _ => false,
    }
}
