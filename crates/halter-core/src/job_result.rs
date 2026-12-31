//! What is known of how the command of a background job went.

use std::collections::BTreeSet;

use crate::command_result::CommandResult;
use crate::event::{Entry, Line};
use crate::job_texts::NO_NEW_OUTPUT;

/// How the command of the job with the number `job` went, which ended with `exit_code`, or none when
/// `lines` don't hold its start.
///
/// A result about a job holds only what the job printed since the one before, so this reads all of
/// them in `lines`. What none of them shows is not looked at.
pub fn job_result<'a>(
    lines: impl IntoIterator<Item = &'a Line>,
    job: u32,
    exit_code: i32,
) -> Option<CommandResult> {
    let mut started = None;
    let mut calls: BTreeSet<&str> = BTreeSet::new();
    let mut printed = String::new();
    for line in lines {
        match &line.entry {
            Entry::JobStarted {
                job: number,
                command,
                ..
            } if *number == job => started = Some(command),
            Entry::ToolCallStarted { call_id, name, .. } if name == "job" => {
                calls.insert(call_id);
            }
            Entry::ToolCallFinished {
                call_id, output, ..
            } if calls.remove(call_id.as_str())
                && output.starts_with(&format!("Job {job} ("))
                // Such a result repeats what an earlier one showed.
                && !output.lines().any(|line| line.starts_with(NO_NEW_OUTPUT)) =>
            {
                printed.push_str(output);
                printed.push('\n');
            }
            _ => {}
        }
    }
    Some(CommandResult::new(started?, exit_code, &printed))
}
