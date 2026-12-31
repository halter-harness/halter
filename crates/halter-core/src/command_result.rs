//! What is known of how a command went. Its exit code alone does not tell: in `pytest | tail` it is
//! the one of `tail`.

use crate::approval::UnreadableReason;
use crate::command_walk::{Call, Walk, WhenItFails, walk_command};
use crate::project_runner::{TestRun, test_run};
use crate::repository_write::git_only_reads;
use crate::test_counts::{TestCounts, test_counts};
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

/// What `find` can do with a file beside showing it. A program stands after all but the first.
const FIND_ACTIONS: [&str; 5] = ["-delete", "-exec", "-execdir", "-ok", "-okdir"];

/// Programs that pass on the end of what they read. They hide no failure of a test program that
/// tells of it in its last lines.
const PROGRAMS_THAT_KEEP_THE_END: [&str; 3] = ["cat", "tail", "tee"];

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

/// Whether the exit code 0 of the command that `walk` is of proves that its last test run passed. The
/// failures it printed are then those of an earlier try, as in `pytest || pytest --lf`.
fn exit_code_tells_of_the_tests(walk: &Walk) -> bool {
    let mut ends_with_a_run = false;
    for call in &walk.calls {
        match (test_run(call), call.when_it_fails) {
            (None, _) | (Some(TestRun::Direct), WhenItFails::AnotherRuns) => {}
            (Some(TestRun::Direct), WhenItFails::CommandFails) => ends_with_a_run = true,
            // A build tool can end well after its tests failed.
            (Some(TestRun::ByAProject), _) | (_, WhenItFails::CanGoUnseen) => return false,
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
    let direct_runs = walk.calls.iter().map(test_run);
    let direct_runs = direct_runs.filter(|run| *run == Some(TestRun::Direct));
    let direct_runs = direct_runs.count();
    let has_passed = |call: &Call| {
        test_run(call) == Some(TestRun::Direct)
            && tests.is_some_and(|tests| {
                tests.results >= direct_runs && (!tests.in_parts || keeps_the_end(&call.read_by))
            })
    };
    let dropped = || walk.calls.iter().filter(|call| call.exit_code_is_dropped);
    if !dropped().all(|call| only_shows(&call.words) || has_passed(call)) {
        CommandVerdict::NotKnown
    } else if tests.is_some() || dropped().next().is_none() {
        CommandVerdict::Passed
    } else {
        CommandVerdict::Ended
    }
}

fn keeps_the_end(readers: &[String]) -> bool {
    let keeps = |reader: &String| PROGRAMS_THAT_KEEP_THE_END.contains(&reader.as_str());
    readers.iter().all(keeps)
}

/// Whether the program of `words` only shows something. `find` and `sed` can do more, and then what
/// they do can fail.
fn only_shows(words: &[Word]) -> bool {
    let Some(Some(program)) = words.first() else {
        return false;
    };
    let mut arguments = words[1..].iter().map(|word| word.as_deref().unwrap_or(""));
    match program_name(program) {
        "git" => git_only_reads(&words[1..]),
        "find" => match arguments.position(|word| FIND_ACTIONS.contains(&word)) {
            Some(action) => {
                words[1 + action] != Some("-delete".to_owned()) && only_shows(&words[action + 2..])
            }
            None => true,
        },
        "sed" => !arguments.any(|word| word.starts_with("-i") || word.starts_with("--in-place")),
        program => SHOWING_PROGRAMS.contains(&program),
    }
}
