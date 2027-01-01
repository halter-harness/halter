//! The clearing rule: when old tool output is cleared from the requests, and which.
//!
//! It is worked out from the record before each turn and keeps no state, so a resumed session
//! decides the same as the process that stopped.

use crate::active_path::active_path;
use crate::changed_profile::profile_now;
use crate::compacted_view::Covered;
use crate::event::{Entry, Line};
use crate::model::ModelFailure;
use crate::picture_clearing::results_cleared_through;
use crate::profile::ContextSettings;
use crate::request_estimate::{
    BYTES_PER_TOKEN, Cleared, byte_count, estimated_tokens, picture_bytes,
};

/// Old results to clear, as a `context_cleared` line records them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batch {
    /// The `seq` of the newest result line to clear.
    pub through_seq: u64,
    /// How many results the batch clears.
    pub results: u32,
    /// How many bytes of output they hold.
    pub bytes: u64,
}

impl Batch {
    /// The line that clears it.
    pub(crate) fn line(&self) -> Entry {
        Entry::ContextCleared {
            through_seq: self.through_seq,
            results: self.results,
            bytes: self.bytes,
        }
    }
}

/// The batch to clear before the next turn, if one is due.
///
/// A batch is due when the next request is estimated at `clear_at_tokens` or more and the batch
/// would free at least `clear_at_least_tokens`. The minimum is dropped when the estimate is past
/// the whole window, and right after a request the provider refused as too long, which the loop
/// said it would try again. A batch holds every result not cleared yet but the newest
/// `keep_results`, so once it is written the next turn finds nothing to clear.
///
/// The size is estimated from the last one that the provider reported.
pub fn batch_before_turn(lines: &[Line], settings: &ContextSettings, window: u64) -> Option<Batch> {
    let path = active_path(lines);
    let batch = batch(&path, settings)?;
    if retry_promised(&path) {
        return Some(batch);
    }
    let estimate = estimated_tokens(lines, &path);
    let now = Cleared::on(&path);
    let after = Cleared {
        results: Some(batch.through_seq),
        ..now
    };
    let pictures = after.pictures(&path) - now.pictures(&path);
    let freed = batch.bytes.saturating_add(picture_bytes(pictures));
    let worth_it = estimate > window || freed / BYTES_PER_TOKEN >= settings.clear_at_least_tokens;
    (estimate >= settings.clear_at_tokens && worth_it).then_some(batch)
}

/// The batch that would let a request the provider refused as too long be tried again, or none
/// when nothing is left to clear. Right after such a clear only the newest `keep_results` are
/// left, so a second refusal in the same turn finds nothing and the prompt ends.
pub fn batch_after_too_long(lines: &[Line], settings: &ContextSettings) -> Option<Batch> {
    let path = active_path(lines);
    batch(&path, settings)
}

/// Whether the session's profile clears old output and a batch is left to clear, so a request
/// refused as too long can be tried again shorter.
pub(crate) fn can_clear_after_too_long(lines: &[Line]) -> bool {
    profile_now(lines)
        .and_then(|profile| profile.context)
        .is_some_and(|settings| batch_after_too_long(lines, &settings).is_some())
}

/// Every result not cleared yet but the newest `keep_results`, or none when that is nothing.
///
/// Only results the model has read go in a batch: those written before the last reply, whose
/// request carried them. A result the model has not read yet is never cleared, whatever
/// `keep_results` says, so it can't be replaced before the model has seen it once.
fn batch(path: &[&Line], settings: &ContextSettings) -> Option<Batch> {
    let last_reply = path
        .iter()
        .rev()
        .find(|line| matches!(line.entry, Entry::AssistantMessage { .. }))
        .map_or(0, |line| line.seq);
    let cleared_through = results_cleared_through(path);
    let covered = Covered::on(path);
    let open: Vec<(u64, u64)> = path
        .iter()
        .filter(|line| cleared_through.is_none_or(|through| line.seq > through))
        .filter(|line| !covered.covers(line.seq))
        .filter_map(|line| {
            let Entry::ToolCallFinished { output, .. } = &line.entry else {
                return None;
            };
            Some((line.seq, byte_count(output)))
        })
        .collect();
    let keep = usize::try_from(settings.keep_results).unwrap_or(usize::MAX);
    let older = &open[..open.len().saturating_sub(keep)];
    let read = older
        .iter()
        .take_while(|(seq, _)| *seq < last_reply)
        .count();
    let to_clear = &older[..read];
    let (through_seq, _) = *to_clear.last()?;
    Some(Batch {
        through_seq,
        results: u32::try_from(to_clear.len()).unwrap_or(u32::MAX),
        bytes: to_clear.iter().map(|(_, bytes)| bytes).sum(),
    })
}

/// Whether the last model call failed as too long for the window and the loop said it would try
/// again, with neither a clear nor a compaction written since.
pub(crate) fn retry_promised(path: &[&Line]) -> bool {
    for line in path.iter().rev() {
        match &line.entry {
            Entry::ModelCallFailed {
                failure,
                retry_in_ms,
                ..
            } => return *failure == ModelFailure::ContextTooLong && retry_in_ms.is_some(),
            Entry::ContextCleared { .. }
            | Entry::Compacted { .. }
            | Entry::AssistantMessage { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::PromptStarted { .. } => return false,
            Entry::SessionStarted(_)
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::TurnStarted { .. }
            | Entry::ToolCallStarted { .. }
            | Entry::ToolCallFinished { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::SessionChanged(_)
            | Entry::HookFinished { .. }
            | Entry::GitChecked { .. }
            | Entry::RewindStarted { .. }
            | Entry::Rewound { .. }
            | Entry::PicturesCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::NotesWritten { .. }
            | Entry::PartTitled { .. }
            | Entry::CheckStarted { .. }
            | Entry::CheckFinished { .. }
            | Entry::JobStarted { .. }
            | Entry::JobEnded { .. }
            | Entry::HelperStarted { .. }
            | Entry::HelperEnded { .. }
            | Entry::Inspected { .. }
            | Entry::SessionResumed { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::PromptEnded { .. } => {}
        }
    }
    false
}
