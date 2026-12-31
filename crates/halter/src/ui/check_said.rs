//! What the status line says of the work after a run of the user's check.

use halter_core::command_result::CommandVerdict;
use halter_core::user_check::Verdict;

/// What the last run of the check said, as far as it can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CheckSaid {
    Passed,
    Failed,
    /// It did not run to its end.
    NotRun,
    /// Halter counts it as passed, since its exit code is 0, but a pipe hid the one that would tell.
    NotKnown,
}

impl CheckSaid {
    /// What a run said that Halter counts as `counted` and whose output and exit code together say
    /// `told`.
    pub(crate) fn new(counted: Verdict, told: Option<CommandVerdict>) -> Self {
        match (counted, told) {
            (Verdict::NotRun, _) => CheckSaid::NotRun,
            (Verdict::Failed, _) | (Verdict::Passed, Some(CommandVerdict::Failed)) => {
                CheckSaid::Failed
            }
            (Verdict::Passed, Some(CommandVerdict::NotKnown)) => CheckSaid::NotKnown,
            (Verdict::Passed, Some(CommandVerdict::Passed | CommandVerdict::Ended) | None) => {
                CheckSaid::Passed
            }
        }
    }
}
