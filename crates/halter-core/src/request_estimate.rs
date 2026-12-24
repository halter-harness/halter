//! How large the next request is, estimated from the record, and which part of it is the largest.

use std::collections::HashSet;

use crate::active_path::active_path;
use crate::changed_profile::is_same_model;
use crate::compacted_view::{Covered, compacted_view, is_message};
use crate::context::{is_complete, opening};
use crate::event::{Entry, LargestPart, Line, RequestPart};
use crate::message_file::sent_as_pictures;
use crate::model::{Provider, Usage};
use crate::picture_clearing::{cleared_through, pictures_on, results_cleared_through};
use crate::profile::Profile;
use crate::tool::ToolSpec;

/// The bytes Halter counts as one token when it estimates, since it carries no tokenizer.
pub(crate) const BYTES_PER_TOKEN: u64 = 4;

/// The tokens Halter counts for one picture when it estimates. Providers count more for a large one and
/// fewer for a small one.
const TOKENS_PER_PICTURE: u64 = 1600;

/// How many tokens the conversation that `lines` are on puts into the next request, estimated from
/// what the provider last reported and the text since, or none when no call on it has a count yet.
#[must_use]
pub fn conversation_tokens(lines: &[Line]) -> Option<u64> {
    let path = active_path(lines);
    path.iter()
        .any(|line| reported_tokens(line).is_some())
        .then(|| estimated_tokens(&path))
}

/// The next request's size in tokens, from the active `path` of the record.
///
/// It is the size the provider reported for the last call that reported one, its reply's output
/// included, plus a token for every 4 bytes of text and 1,600 for every picture the record gained
/// since, less what was cleared since. With no reported size since the last compaction, or none at
/// all, everything that the request holds is counted that way, the system prompt, the tool specs,
/// the project's instructions, the list of skills and the user's notes included.
pub(crate) fn estimated_tokens(path: &[&Line]) -> u64 {
    let last_report = path
        .iter()
        .enumerate()
        .rev()
        .take_while(|(_, line)| !matches!(line.entry, Entry::Compacted { .. }))
        .find_map(|(at, line)| reported_tokens(line).map(|tokens| (at + 1, tokens)));
    let Some((start, base)) = last_report else {
        let bytes: u64 = parts(path).iter().map(|part| part.bytes).sum();
        return bytes / BYTES_PER_TOKEN;
    };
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

/// The part of the next request that takes the most room, each with its size counted from its text.
pub(crate) fn largest_part(path: &[&Line]) -> Option<LargestPart> {
    let largest = parts(path).into_iter().max_by_key(|part| part.bytes)?;
    Some(LargestPart {
        part: largest.kind,
        seq: largest.seq,
        tokens: largest.bytes / BYTES_PER_TOKEN,
    })
}

/// One part of a request and its size.
struct Part {
    kind: RequestPart,
    seq: Option<u64>,
    bytes: u64,
}

/// What the next request holds, part by part, without what was cleared or compacted.
fn parts(path: &[&Line]) -> Vec<Part> {
    let covered = Covered::on(path);
    let cleared = Cleared::on(path);
    // Only a reply without a reported size is counted here before the first compaction, and none of
    // those has reasoning to count.
    let reasoning = ReasoningSent::once_compacted(path);
    let mut fixed = 0_u64;
    let mut parts = Vec::new();
    for line in path {
        let kind = match &line.entry {
            Entry::PromptStarted { .. } | Entry::UserMessage { .. } => RequestPart::UserMessage,
            Entry::AssistantMessage { .. } => RequestPart::Reply,
            Entry::ToolCallFinished { .. } => RequestPart::ToolResult,
            Entry::SessionStarted(_) | Entry::SessionChanged(_) => RequestPart::Fixed,
            Entry::GuardMessage { .. } | Entry::Rewound { .. } => RequestPart::HalterMessage,
            _ => continue,
        };
        if kind == RequestPart::Fixed {
            fixed = fixed.saturating_add(text_bytes(&line.entry));
            continue;
        }
        if !covered.covers(line.seq) {
            parts.push(Part {
                kind,
                seq: Some(line.seq),
                bytes: cleared.left_of(line, reasoning.bytes_of(line)),
            });
        }
    }
    if let Some(view) = compacted_view(path) {
        let digests = view.digests.iter().map(|digest| byte_count(digest)).sum();
        for (kind, bytes) in [
            (RequestPart::Digests, digests),
            (RequestPart::UserWords, byte_count(view.user_words)),
        ] {
            parts.push(Part {
                kind,
                seq: None,
                bytes,
            });
        }
    }
    parts.push(Part {
        kind: RequestPart::Fixed,
        seq: None,
        bytes: fixed,
    });
    parts
}

/// How many bytes of text the lines after `after_seq` up to `through_seq` have in the next request,
/// but for the user's first message.
pub(crate) fn bytes_between(path: &[&Line], after_seq: u64, through_seq: u64) -> u64 {
    let cleared = Cleared::on(path);
    let first_message = path.iter().find(|line| is_message(line));
    path.iter()
        .filter(|line| line.seq > after_seq && line.seq <= through_seq)
        .filter(|line| first_message.is_none_or(|first| line.seq != first.seq))
        .filter(|line| !matches!(line.entry, Entry::SessionChanged(_)))
        .map(|line| cleared.left_of(line, text_bytes(&line.entry)))
        .sum()
}

/// Which replies go back with their reasoning once older turns have left the view. What comes before
/// every reply that stays is another then, so no reply of Anthropic's does.
#[derive(Debug)]
pub(crate) struct ReasoningSent {
    /// The `seq` of each reply that another model than the one now gave.
    of_other_models: HashSet<u64>,
}

impl ReasoningSent {
    /// In a request right after a compaction.
    pub(crate) fn once_compacted(path: &[&Line]) -> ReasoningSent {
        let mut given_under = Vec::new();
        let mut now = None;
        for line in path {
            match &line.entry {
                Entry::SessionStarted(manifest) => now = Some(&manifest.profile),
                Entry::SessionChanged(change) => {
                    now = change.profile.as_ref().map(|new| &new.settings).or(now);
                }
                Entry::AssistantMessage { .. } => given_under.push((line.seq, now)),
                _ => {}
            }
        }
        let is_other = |under: Option<&Profile>| {
            under
                .zip(now)
                .is_some_and(|(under, now)| !is_same_model(under, now))
        };
        ReasoningSent {
            of_other_models: given_under
                .into_iter()
                .filter_map(|(seq, under)| is_other(under).then_some(seq))
                .collect(),
        }
    }

    /// The bytes a line adds to the request. A reply with its reasoning counts by the tokens that the
    /// provider reported for it.
    pub(crate) fn bytes_of(&self, line: &Line) -> u64 {
        match &line.entry {
            Entry::AssistantMessage {
                stop,
                usage: Some(usage),
                provider_content,
                ..
            } if is_complete(*stop)
                && !self.of_other_models.contains(&line.seq)
                && provider_content.provider != Provider::Anthropic =>
            {
                usage.output_tokens.saturating_mul(BYTES_PER_TOKEN)
            }
            entry => text_bytes(entry),
        }
    }
}

/// How far the clears reach that a part of the record holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cleared {
    /// The newest result line that is cleared.
    pub(crate) results: Option<u64>,
    /// The newest line whose pictures are cleared.
    pub(crate) pictures: Option<u64>,
}

impl Cleared {
    pub(crate) fn on(part: &[&Line]) -> Cleared {
        Cleared {
            results: results_cleared_through(part),
            pictures: cleared_through(part),
        }
    }

    /// How many pictures of `path` these took out of the conversation. Those that a compaction took
    /// are not among them.
    pub(crate) fn pictures(self, path: &[&Line]) -> u64 {
        let covered = Covered::on(path);
        let out = path
            .iter()
            .filter(|line| !covered.covers(line.seq))
            .filter(|line| self.took_pictures(line));
        widen(out.map(|line| pictures_on(line).len()).sum())
    }

    fn took_pictures(self, line: &Line) -> bool {
        Some(line.seq) <= self.pictures || self.took_result(line)
    }

    fn took_result(self, line: &Line) -> bool {
        matches!(line.entry, Entry::ToolCallFinished { .. }) && Some(line.seq) <= self.results
    }

    /// How many of the `bytes` of `line` are still sent.
    fn left_of(self, line: &Line, bytes: u64) -> u64 {
        if self.took_result(line) {
            0
        } else if self.took_pictures(line) {
            bytes.saturating_sub(picture_bytes(widen(pictures_on(line).len())))
        } else {
            bytes
        }
    }
}

/// The tokens a call's request held and its reply added, when the provider reported them.
fn reported_tokens(line: &Line) -> Option<u64> {
    let (usage, output) = match &line.entry {
        Entry::AssistantMessage {
            stop,
            usage: Some(usage),
            ..
        } if is_complete(*stop) => (usage, usage.output_tokens),
        // A reply that was cut off is not sent again, so only its request counts.
        Entry::AssistantMessage {
            usage: Some(usage), ..
        }
        | Entry::ModelCallFailed {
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
pub(crate) fn picture_bytes(pictures: u64) -> u64 {
    pictures.saturating_mul(TOKENS_PER_PICTURE * BYTES_PER_TOKEN)
}

/// The bytes of text a line adds to the next request, with a picture counted as text of its size in
/// tokens.
fn text_bytes(entry: &Entry) -> u64 {
    match entry {
        Entry::SessionStarted(manifest) => byte_count(&manifest.prompt.text)
            .saturating_add(tool_bytes(&manifest.tools))
            .saturating_add(byte_count(&opening(manifest))),
        Entry::PromptStarted { text, attached, .. } | Entry::UserMessage { text, attached, .. } => {
            byte_count(text)
                .saturating_add(picture_bytes(widen(sent_as_pictures(attached).count())))
        }
        Entry::GuardMessage { text, .. } => byte_count(text),
        Entry::Rewound { message, .. } => message.as_deref().map_or(0, byte_count),
        Entry::AssistantMessage { stop, blocks, .. } if is_complete(*stop) => {
            serde_json::to_string(blocks).map_or(0, |json| widen(json.len()))
        }
        Entry::ToolCallFinished {
            output, pictures, ..
        } => byte_count(output).saturating_add(picture_bytes(widen(pictures.len()))),
        // A reply that was cut off is not sent again.
        Entry::AssistantMessage { .. }
        | Entry::TurnStarted { .. }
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
            more.map_or(0, |more| {
                let prompt_end = more.prompt_end.as_deref().map_or(0, byte_count);
                tool_bytes(&more.specs).saturating_add(prompt_end)
            })
        }
    }
}

/// The bytes that the texts of `tools` take in a request.
fn tool_bytes(tools: &[ToolSpec]) -> u64 {
    serde_json::to_string(tools).map_or(0, |json| widen(json.len()))
}

pub(crate) fn byte_count(text: &str) -> u64 {
    widen(text.len())
}

fn widen(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}
