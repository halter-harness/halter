//! What a user should look at after a session: what failed, was refused or is not known.

use std::collections::{BTreeMap, BTreeSet};

use crate::approval::DecidedBy;
use crate::checkpoints::CheckpointFailure;
use crate::command_result::{CommandResult, CommandVerdict};
use crate::context::id_and_name;
use crate::event::{Entry, Line, NotesFailure, ToolStatus};
use crate::handover_notes::waiting_notes;
use crate::job_ending::JobEnding;
use crate::job_input::asked_for;
use crate::model::Block;
use crate::past_calls::{PastCall, RefusedBy, past_calls};
use crate::receipt::RewindKind;
use crate::report::jobs::runs_as_jobs;
use crate::run_outside::{RUN_OUTSIDE, command_outside};
use crate::tool_call::{Checked, check};

/// Something in a session that needs the user's look. Each names the line it comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NeedsALook {
    /// The last run of a command in the conversation ended with an error, and it never ran again.
    CommandFailed {
        /// The command.
        call: CallNamed,
        /// How it went, or none when it ended without an exit code.
        result: Option<CommandResult>,
    },
    /// The last run of a command in the conversation passed its time limit, and it never ran again.
    CommandTimedOut {
        /// The command.
        call: CallNamed,
        /// How long it ran, or none when that isn't known.
        after_ms: Option<u64>,
    },
    /// The last run of a command in the conversation was stopped, and it never ran again.
    CommandStopped {
        /// The command.
        call: CallNamed,
    },
    /// Nobody can tell how far a call got.
    ResultUnknown {
        /// The call.
        call: CallNamed,
    },
    /// The record ends inside a call: it still runs, or Halter was stopped with it.
    NoResult {
        /// The call.
        call: CallNamed,
    },
    /// The last run of a command was a background job that failed, or that was stopped and nobody had
    /// asked for that, and it never ran again.
    JobEnded {
        /// The line that starts it.
        seq: u64,
        /// The job's number.
        job: u32,
        /// The command.
        command: String,
        /// How it ended.
        ending: JobEnding,
        /// How long it ran, or none when that isn't known.
        ran_ms: Option<u64>,
        /// How its command went, or none when it has no exit code.
        result: Option<CommandResult>,
    },
    /// A call was refused.
    Refused {
        /// The call.
        call: CallNamed,
        /// Who refused it, or none when Halter did by its own rules.
        by: Option<RefusedBy>,
    },
    /// Snapshots of the workspace failed, so a rewind can't take back what ran without them.
    SnapshotsFailed {
        /// The line of the first one.
        seq: u64,
        /// How many failed.
        times: u32,
        /// Why the last one did.
        failure: CheckpointFailure,
    },
    /// The user went back.
    Rewound {
        /// The line that says so.
        seq: u64,
        /// The line it went back to.
        target: u64,
        /// What it took back.
        kind: RewindKind,
        /// Whether it could do all of that.
        is_whole: bool,
    },
    /// Older turns left the model's view with no notes of its own on them.
    CompactedWithoutNotes {
        /// The compaction's line.
        seq: u64,
        /// Why the model gave none, or none when it was not asked.
        failure: Option<NotesFailure>,
    },
    /// An inspection of the work left something changed.
    InspectionLeftAChange {
        /// The line that says so.
        seq: u64,
        /// The files it changed that were not put back.
        files: Vec<String>,
        /// Whether it moved the project's repository.
        repository_moved: bool,
    },
}

/// A tool call as a person knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallNamed {
    /// The line that starts it, or the one with its result when it never started.
    pub seq: u64,
    /// The command, or the tool's name with what it was called with.
    pub text: String,
}

impl NeedsALook {
    /// The line it comes from.
    #[must_use]
    pub fn seq(&self) -> u64 {
        match self {
            NeedsALook::CommandFailed { call, .. }
            | NeedsALook::CommandTimedOut { call, .. }
            | NeedsALook::CommandStopped { call }
            | NeedsALook::ResultUnknown { call }
            | NeedsALook::NoResult { call }
            | NeedsALook::Refused { call, .. } => call.seq,
            NeedsALook::JobEnded { seq, .. }
            | NeedsALook::SnapshotsFailed { seq, .. }
            | NeedsALook::Rewound { seq, .. }
            | NeedsALook::CompactedWithoutNotes { seq, .. }
            | NeedsALook::InspectionLeftAChange { seq, .. } => *seq,
        }
    }
}

/// What needs a look in the session of `lines`, of which `path` are those of the conversation as it
/// is now, in the record's order.
///
/// A command that failed on a branch that a rewind left is not in it. All the rest is, since a
/// rewind does not undo it.
pub(super) fn needs_a_look(lines: &[Line], path: &[&Line]) -> Vec<NeedsALook> {
    let all: Vec<&Line> = lines.iter().collect();
    let calls = past_calls(&all);
    let mut found = of_calls(lines, path, &calls);
    found.extend(call_without_result(lines));
    found.extend(failed_snapshots(lines));
    found.extend(rewinds(lines));
    found.extend(compactions_without_notes(lines));
    found.extend(inspections_that_left_a_change(lines));
    found.sort_by_key(NeedsALook::seq);
    found
}

/// What came of the calls. A command counts by its last run, in a call or as a job.
fn of_calls(
    lines: &[Line],
    path: &[&Line],
    calls: &BTreeMap<u64, PastCall<'_>>,
) -> Vec<NeedsALook> {
    let on_path: BTreeSet<u64> = path.iter().map(|line| line.seq).collect();
    let mut runs: Vec<(u64, String, Option<NeedsALook>)> = runs_as_jobs(lines, &on_path).collect();
    let mut found = Vec::new();
    for (seq, call) in calls {
        let named = CallNamed {
            seq: call.number,
            text: call_words(call.block),
        };
        if call.status == ToolStatus::RefusedByBoundary {
            // A question that the user's cancel closed was not refused.
            if call.refused_by != Some(RefusedBy::Answer(DecidedBy::Cancel)) {
                found.push(NeedsALook::Refused {
                    call: named,
                    by: call.refused_by,
                });
            }
        } else if call.is_command() && call.started {
            let is_unknown = call.status == ToolStatus::Unknown;
            if is_unknown || on_path.contains(seq) {
                let ran_ms = duration_ms(lines, *seq);
                // One that failed in the sandbox and then worked outside it has worked.
                let command = outside(call.block).unwrap_or_else(|| named.text.clone());
                let end = command_end(call, named, &command, ran_ms);
                runs.push((*seq, command, end));
            }
        } else if call.status == ToolStatus::Unknown {
            found.push(NeedsALook::ResultUnknown { call: named });
        }
    }
    // Calls run one after the other, so the line that ends one lies before any later start of a job.
    runs.sort_by_key(|(seq, ..)| *seq);
    let last_runs: BTreeMap<String, Option<NeedsALook>> = runs
        .into_iter()
        .map(|(_, command, look)| (command, look))
        .collect();
    found.extend(last_runs.into_values().flatten());
    found
}

/// What to say of `command`, which ran in `call`, or none when nothing says that it failed. One whose result a
/// pipe hid is not named: most of them worked, and the list would hide the ones that did not.
fn command_end(
    call: &PastCall<'_>,
    named: CallNamed,
    command: &str,
    after_ms: Option<u64>,
) -> Option<NeedsALook> {
    Some(match call.status {
        ToolStatus::TimedOut => NeedsALook::CommandTimedOut {
            call: named,
            after_ms,
        },
        ToolStatus::Cancelled => NeedsALook::CommandStopped { call: named },
        ToolStatus::Unknown => NeedsALook::ResultUnknown { call: named },
        ToolStatus::Completed
        | ToolStatus::Failed
        | ToolStatus::NotRun
        | ToolStatus::Rejected
        | ToolStatus::RefusedByBoundary => {
            let result = call
                .exit_code
                .map(|code| CommandResult::new(command, code, call.output));
            let has_failed = result.is_none_or(|result| result.verdict == CommandVerdict::Failed);
            if call.status == ToolStatus::Completed && !has_failed {
                return None;
            }
            NeedsALook::CommandFailed {
                call: named,
                result,
            }
        }
    })
}

/// How long the call ran whose result is on the line `seq`.
fn duration_ms(lines: &[Line], seq: u64) -> Option<u64> {
    let line = lines.get(usize::try_from(seq).ok()?)?;
    match line.entry {
        Entry::ToolCallFinished { duration_ms, .. } => duration_ms,
        _ => None,
    }
}

/// The command, what a call to the job tool asks for, or the tool's name with the path of an edit or
/// with its input.
pub(super) fn call_words(block: &Block) -> String {
    let Some((_, name)) = id_and_name(block) else {
        return String::new();
    };
    match block {
        Block::Text { .. } => String::new(),
        Block::MalformedToolCall { arguments, .. } => format!("{name} {arguments}"),
        Block::ToolCall { input, .. } => match check(name, input) {
            Checked::Shell { command, .. } => command,
            Checked::Edit { edit, .. } => format!("{name} {}", edit.path),
            Checked::Job { .. } => asked_for(input).unwrap_or_else(|| format!("{name} {input}")),
            Checked::Other { .. } | Checked::Rejected(_) => match outside(block) {
                Some(command) => format!("{RUN_OUTSIDE} {command}"),
                None => format!("{name} {input}"),
            },
        },
    }
}

/// The command of a call that runs it outside the sandbox.
fn outside(block: &Block) -> Option<String> {
    match block {
        Block::ToolCall { name, input, .. } => command_outside(name, input),
        Block::Text { .. } | Block::MalformedToolCall { .. } => None,
    }
}

/// The last call that started, when no line has its result. Calls run one after the other.
fn call_without_result(lines: &[Line]) -> Option<NeedsALook> {
    let mut back = lines.iter().rev();
    let (seq, call_id) = back.find_map(|line| match &line.entry {
        Entry::ToolCallStarted { call_id, .. } => Some(Some((line.seq, call_id))),
        Entry::ToolCallFinished { .. } => Some(None),
        _ => None,
    })??;
    let blocks = back.find_map(|line| match &line.entry {
        Entry::AssistantMessage { blocks, .. } => Some(blocks),
        _ => None,
    })?;
    let is_it = |block: &&Block| id_and_name(block).is_some_and(|(id, _)| id == call_id.as_str());
    let text = call_words(blocks.iter().find(is_it)?);
    Some(NeedsALook::NoResult {
        call: CallNamed { seq, text },
    })
}

fn failed_snapshots(lines: &[Line]) -> Option<NeedsALook> {
    let mut failed = lines.iter().filter_map(|line| match &line.entry {
        Entry::CheckpointFailed { failure, .. } => Some((line.seq, failure)),
        _ => None,
    });
    let (seq, first) = failed.next()?;
    let (times, failure) = failed.fold((1, first), |(times, _), (_, failure)| (times + 1, failure));
    Some(NeedsALook::SnapshotsFailed {
        seq,
        times,
        failure: failure.clone(),
    })
}

fn inspections_that_left_a_change(lines: &[Line]) -> impl Iterator<Item = NeedsALook> {
    lines.iter().filter_map(|line| match &line.entry {
        Entry::Inspected {
            not_put_back,
            repository_moved,
            ..
        } if *repository_moved || !not_put_back.is_empty() => {
            Some(NeedsALook::InspectionLeftAChange {
                seq: line.seq,
                files: not_put_back.clone(),
                repository_moved: *repository_moved,
            })
        }
        _ => None,
    })
}

fn rewinds(lines: &[Line]) -> impl Iterator<Item = NeedsALook> {
    lines.iter().filter_map(|line| match &line.entry {
        Entry::Rewound {
            target,
            kind,
            receipt,
            ..
        } => Some(NeedsALook::Rewound {
            seq: line.seq,
            target: *target,
            kind: *kind,
            is_whole: receipt.files_untouched.is_none() && receipt.files_unfinished.is_none(),
        }),
        _ => None,
    })
}

fn compactions_without_notes(lines: &[Line]) -> Vec<NeedsALook> {
    let mut failed = None;
    let mut without = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        match &line.entry {
            Entry::NotesWritten { failure, .. } => failed.clone_from(failure),
            // Notes from before a reply are out of date, and so is why there were none.
            Entry::AssistantMessage { .. } => failed = None,
            Entry::Compacted { .. } => {
                let failure = failed.take();
                if waiting_notes(&lines[..index]).is_none() {
                    without.push(NeedsALook::CompactedWithoutNotes {
                        seq: line.seq,
                        failure,
                    });
                }
            }
            _ => {}
        }
    }
    without
}
