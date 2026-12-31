//! What a run of the user's check said of the work, for people to read.

use crate::command_result::{CommandResult, CommandVerdict};
use crate::event::ToolStatus;
use crate::user_check::{Verdict, verdict};

/// What a run of the check said, as far as it can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckSaid {
    /// The work passed.
    Passed,
    /// The work failed.
    Failed,
    /// It did not run to its end.
    NotRun,
    /// Halter counts it as passed, since its exit code is 0, but a pipe hid the one that would tell.
    NotKnown,
}

impl CheckSaid {
    /// What a run said that ended with this status and exit code, and whose command went as `result`
    /// says. Halter itself goes by the status and the exit code alone.
    pub fn new(status: ToolStatus, exit_code: Option<i32>, result: Option<CommandResult>) -> Self {
        match (
            verdict(status, exit_code),
            result.map(|result| result.verdict),
        ) {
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
