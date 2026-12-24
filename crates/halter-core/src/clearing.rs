//! The clearing rule: when old tool output is cleared from the requests, and which.
//!
//! It is worked out from the record before each turn and keeps no state, so a resumed session
//! decides the same as the process that stopped.

use crate::active_path::active_path;
use crate::changed_profile::profile_now;
use crate::event::{Entry, Line};
use crate::message_file::sent_as_pictures;
use crate::model::{ModelFailure, Usage};
use crate::notes;
use crate::picture_clearing::{cleared_through, pictures_on, results_cleared_through};
use crate::profile::ContextSettings;
use crate::skills;
use crate::tool::ToolSpec;

/// The bytes Halter counts as one token when it estimates, since it carries no tokenizer.
const BYTES_PER_TOKEN: u64 = 4;

/// The tokens Halter counts for one picture when it estimates. Providers count more for a large one and
/// fewer for a small one.
const TOKENS_PER_PICTURE: u64 = 1600;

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

/// The batch to clear before the next turn, if one is due.
///
/// A batch is due when the next request is estimated at `clear_at_tokens` or more and the batch
/// would free at least `clear_at_least_tokens`. The minimum is dropped when the estimate is past
/// the whole window, and right after a request the provider refused as too long, which the loop
/// said it would try again. A batch holds every result not cleared yet but the newest
/// `keep_results`, so once it is written the next turn finds nothing to clear.
///
/// The estimate is the size the provider reported for the last call that reported one, its
/// reply's output included, plus a token for every 4 bytes of text and 1,600 for every picture the
/// record gained since, less what was cleared since. With no reported size at all, every byte from line 0 on is
/// counted, the system prompt, the tool specs, the list of skills and the user's notes included.
pub fn batch_before_turn(lines: &[Line], settings: &ContextSettings, window: u64) -> Option<Batch> {
    let path = active_path(lines);
    let batch = batch(&path, settings)?;
    if retry_promised(&path) {
        return Some(batch);
    }
    let estimate = estimated_tokens(&path);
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
    let cleared_through = path
        .iter()
        .filter_map(|line| {
            let Entry::ContextCleared { through_seq, .. } = line.entry else {
                return None;
            };
            Some(through_seq)
        })
        .max();
    let open: Vec<(u64, u64)> = path
        .iter()
        .filter(|line| cleared_through.is_none_or(|through| line.seq > through))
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
/// again, with no clear written since.
fn retry_promised(path: &[&Line]) -> bool {
    for line in path.iter().rev() {
        match &line.entry {
            Entry::ModelCallFailed {
                failure,
                retry_in_ms,
                ..
            } => return *failure == ModelFailure::ContextTooLong && retry_in_ms.is_some(),
            Entry::ContextCleared { .. }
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
            | Entry::RewindStarted { .. }
            | Entry::Rewound { .. }
            | Entry::PicturesCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::NotesWritten { .. }
            | Entry::Compacted { .. }
            | Entry::CheckStarted { .. }
            | Entry::CheckFinished { .. }
            | Entry::JobStarted { .. }
            | Entry::JobEnded { .. }
            | Entry::SessionResumed { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::PromptEnded { .. } => {}
        }
    }
    false
}

/// How many tokens the conversation that `lines` are on puts into the next request, as
/// `batch_before_turn` estimates them, or none when no call on it has a count yet.
pub fn conversation_tokens(lines: &[Line]) -> Option<u64> {
    let path = active_path(lines);
    path.iter()
        .any(|line| reported_tokens(line).is_some())
        .then(|| estimated_tokens(&path))
}

/// The next request's size in tokens, estimated as `batch_before_turn` says.
fn estimated_tokens(path: &[&Line]) -> u64 {
    let reported = path
        .iter()
        .enumerate()
        .rev()
        .find_map(|(at, line)| reported_tokens(line).map(|tokens| (at, tokens)));
    let (start, base) = reported.map_or((0, 0), |(at, tokens)| (at + 1, tokens));
    let mut added = 0_u64;
    let mut cleared = 0_u64;
    for line in &path[start..] {
        match &line.entry {
            Entry::ContextCleared { bytes, .. } => cleared = cleared.saturating_add(*bytes),
            entry => added = added.saturating_add(text_bytes(entry)),
        }
    }
    let (before, now) = (Cleared::on(&path[..start]), Cleared::on(path));
    let pictures = now.pictures(path) - before.pictures(path);
    cleared = cleared.saturating_add(picture_bytes(pictures));
    base.saturating_add(added / BYTES_PER_TOKEN)
        .saturating_sub(cleared / BYTES_PER_TOKEN)
}

/// How far the clears reach that a part of the record holds.
#[derive(Debug, Clone, Copy)]
struct Cleared {
    /// The newest result line that is cleared.
    results: Option<u64>,
    /// The newest line whose pictures are cleared.
    pictures: Option<u64>,
}

impl Cleared {
    fn on(part: &[&Line]) -> Cleared {
        Cleared {
            results: results_cleared_through(part),
            pictures: cleared_through(part),
        }
    }

    /// How many pictures of `path` are out of the conversation, whichever clear took them.
    fn pictures(self, path: &[&Line]) -> u64 {
        let is_out = |line: &&&Line| {
            Some(line.seq) <= self.pictures
                || matches!(line.entry, Entry::ToolCallFinished { .. })
                    && Some(line.seq) <= self.results
        };
        let out = path.iter().filter(is_out);
        widen(out.map(|line| pictures_on(line).len()).sum())
    }
}

/// The tokens a call's request held and its reply added, when the provider reported them.
fn reported_tokens(line: &Line) -> Option<u64> {
    let (usage, output) = match &line.entry {
        Entry::AssistantMessage {
            usage: Some(usage), ..
        } => (usage, usage.output_tokens),
        // A failed or stopped call's reply is not sent again, so only its request counts.
        Entry::ModelCallFailed {
            usage: Some(usage), ..
        }
        | Entry::ModelCallStopped {
            usage: Some(usage), ..
        } => (usage, 0),
        Entry::AssistantMessage { usage: None, .. }
        | Entry::ModelCallFailed { usage: None, .. }
        | Entry::ModelCallStopped { usage: None, .. }
        | Entry::SessionStarted(_)
        | Entry::PromptStarted { .. }
        | Entry::UserMessage { .. }
        | Entry::GuardMessage { .. }
        | Entry::TurnStarted { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::ToolCallFinished { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::SessionChanged(_)
        | Entry::HookFinished { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::Compacted { .. }
        | Entry::CheckStarted { .. }
        | Entry::CheckFinished { .. }
        | Entry::JobStarted { .. }
        | Entry::JobEnded { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => return None,
    };
    let request = request_tokens(usage);
    // A call cut off before the provider counted the request reports no input, and says
    // nothing about the request's size.
    (request > 0).then(|| request.saturating_add(output))
}

fn request_tokens(usage: &Usage) -> u64 {
    usage
        .input_tokens
        .saturating_add(usage.cache_read_tokens)
        .saturating_add(usage.cache_write_tokens)
}

/// The bytes of text that would count for as much as this many `pictures`.
fn picture_bytes(pictures: u64) -> u64 {
    pictures.saturating_mul(TOKENS_PER_PICTURE * BYTES_PER_TOKEN)
}

/// The bytes of text a line adds to the next request, with a picture counted as text of its size in
/// tokens.
fn text_bytes(entry: &Entry) -> u64 {
    match entry {
        Entry::SessionStarted(manifest) => {
            let extensions = manifest.extensions.as_ref();
            let skills = extensions.and_then(|extensions| skills::block(&extensions.skills));
            let notes = extensions.and_then(|extensions| notes::block(&extensions.notes));
            byte_count(&manifest.prompt.text)
                .saturating_add(tool_bytes(&manifest.tools))
                .saturating_add(skills.as_deref().map_or(0, byte_count))
                .saturating_add(notes.as_deref().map_or(0, byte_count))
        }
        Entry::PromptStarted { text, attached, .. } | Entry::UserMessage { text, attached, .. } => {
            byte_count(text)
                .saturating_add(picture_bytes(widen(sent_as_pictures(attached).count())))
        }
        Entry::GuardMessage { text, .. } => byte_count(text),
        Entry::Rewound { message, .. } => message.as_deref().map_or(0, byte_count),
        Entry::AssistantMessage { blocks, .. } => {
            serde_json::to_string(blocks).map_or(0, |json| widen(json.len()))
        }
        Entry::ToolCallFinished {
            output, pictures, ..
        } => byte_count(output).saturating_add(picture_bytes(widen(pictures.len()))),
        Entry::TurnStarted { .. }
        | Entry::ModelCallFailed { .. }
        | Entry::ModelCallStopped { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::HookFinished { .. }
        | Entry::RewindStarted { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::Compacted { .. }
        | Entry::CheckStarted { .. }
        | Entry::CheckFinished { .. }
        | Entry::JobStarted { .. }
        | Entry::JobEnded { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => 0,
        Entry::SessionChanged(change) => {
            let more = change.more_tools.as_ref();
            more.map_or(0, |more| tool_bytes(&more.specs))
        }
    }
}

/// The bytes that the texts of `tools` take in a request.
fn tool_bytes(tools: &[ToolSpec]) -> u64 {
    serde_json::to_string(tools).map_or(0, |json| widen(json.len()))
}

fn byte_count(text: &str) -> u64 {
    widen(text.len())
}

fn widen(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}
