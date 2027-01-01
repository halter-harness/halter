//! How large the next request is, estimated from the record, and which part of it is the largest.

use crate::active_path::active_path;
use crate::changed_profile::RepliesNow;
use crate::compacted_view::{Covered, compacted_view, is_message};
use crate::context::{goes_back, opening};
use crate::event::{Entry, LargestPart, Line, RequestPart};
use crate::job_texts::ended_line;
use crate::message_file::sent_as_pictures;
use crate::model::{Provider, Usage};
use crate::more_tools::{last_added, offered_tools, system_prompt_now};
use crate::picture_clearing::{
    MissingPictures, cleared_through, pictures_on, results_cleared_through,
};
use crate::tool::ToolSpec;

/// The bytes Halter counts as one token when it estimates, since it carries no tokenizer.
pub(crate) const BYTES_PER_TOKEN: u64 = 4;

/// The tokens Halter counts for one picture when it estimates. Providers count more for a large one and
/// fewer for a small one.
const TOKENS_PER_PICTURE: u64 = 1600;

/// How many tokens the conversation that `lines` are on puts into the next request, estimated from
/// what the provider last reported and the text since, or none when no call on it has a count yet.
///
/// A count by the model before the last change of model is taken too. It can hold reasoning that the
/// one of now is not sent, so the answer is rather too large than too small.
#[must_use]
pub fn conversation_tokens(lines: &[Line]) -> Option<u64> {
    let path = active_path(lines);
    let has_report = path.iter().any(|line| reported_tokens(line).is_some());
    has_report.then(|| match last_report(&path) {
        Some(report) => tokens_since(report, lines, &path),
        None => tokens_of(&parts(lines, &path)),
    })
}

/// The next request's size in tokens, from the active `path` of the record `lines`.
///
/// It is the size the provider reported for the last call that reported one, its reply's output
/// included, plus a token for every 4 bytes of text and 1,600 for every picture the record gained
/// since, less what was cleared since and the reasoning that no longer goes back. With no reported
/// size since the last compaction, with none at all, or when another model than the one now reported
/// it, everything that the request holds is counted that way, the system prompt, the tool specs, the
/// project's instructions, the list of skills and the user's notes included.
pub(crate) fn estimated_tokens(lines: &[Line], path: &[&Line]) -> u64 {
    let of_other_models = RepliesNow::of(lines).of_other_models;
    match last_report(path) {
        Some(report) if !of_other_models.contains(&report.by) => tokens_since(report, lines, path),
        Some(_) | None => tokens_of(&parts(lines, path)),
    }
}

/// What the provider counted for a call.
#[derive(Clone, Copy)]
struct Report {
    /// The line that has it.
    by: u64,
    /// Where the lines after that one start on the path.
    start: usize,
    /// The tokens of the request, with those of the reply when it goes back.
    tokens: u64,
}

/// The last count on `path` since its last compaction.
fn last_report(path: &[&Line]) -> Option<Report> {
    path.iter()
        .enumerate()
        .rev()
        .take_while(|(_, line)| !matches!(line.entry, Entry::Compacted { .. }))
        .find_map(|(at, line)| {
            reported_tokens(line).map(|tokens| Report {
                by: line.seq,
                start: at + 1,
                tokens,
            })
        })
}

/// The tokens of `report` and an estimate of what `path` gained and lost since.
fn tokens_since(report: Report, lines: &[Line], path: &[&Line]) -> u64 {
    let Report { by, start, tokens } = report;
    // A rewind takes back no tools that the session was given, so they count from every branch.
    let since = lines.iter().filter(|line| line.seq > by);
    let mut added: u64 = since.map(bytes_of_more_tools).sum();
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
    let reported = &path[..start];
    let until = lines.partition_point(|line| line.seq <= by);
    let (then, now) = (
        LineSizes::on(&lines[..until], reported),
        LineSizes::on(lines, path),
    );
    let reasoning = reported
        .iter()
        .map(|line| then.reasoning(line).saturating_sub(now.reasoning(line)));
    cleared = cleared.saturating_add(reasoning.sum());
    tokens
        .saturating_add(added / BYTES_PER_TOKEN)
        .saturating_sub(cleared / BYTES_PER_TOKEN)
}

/// The part of the next request that takes the most room, each with its size counted from its text.
pub(crate) fn largest_part(lines: &[Line], path: &[&Line]) -> Option<LargestPart> {
    let parts = parts(lines, path);
    let largest = parts.into_iter().max_by_key(|part| part.bytes)?;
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

/// The next request's size in tokens without the turns that came after the last compaction, counted
/// from its text.
pub(crate) fn tokens_before_newest(lines: &[Line], path: &[&Line]) -> u64 {
    let through = compacted_view(path).map(|view| view.through_seq);
    let mut parts = parts(lines, path);
    parts.retain(|part| part.seq.is_none() || part.seq <= through);
    tokens_of(&parts)
}

fn tokens_of(parts: &[Part]) -> u64 {
    parts.iter().map(|part| part.bytes).sum::<u64>() / BYTES_PER_TOKEN
}

/// What the next request holds, part by part, without what was cleared or compacted.
fn parts(lines: &[Line], path: &[&Line]) -> Vec<Part> {
    let covered = Covered::on(path);
    let sizes = LineSizes::on(lines, path);
    let mut parts = Vec::new();
    for line in path {
        let kind = match &line.entry {
            Entry::PromptStarted { .. } | Entry::UserMessage { .. } => RequestPart::UserMessage,
            Entry::AssistantMessage { .. } => RequestPart::Reply,
            Entry::ToolCallFinished { .. } => RequestPart::ToolResult,
            Entry::GuardMessage { .. } | Entry::Rewound { .. } | Entry::JobEnded { .. } => {
                RequestPart::HalterMessage
            }
            _ => continue,
        };
        if !covered.covers(line.seq) {
            parts.push(Part {
                kind,
                seq: Some(line.seq),
                bytes: sizes.of_next_request(line),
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
        bytes: fixed_bytes(lines),
    });
    parts
}

/// How many bytes of text the lines after `after_seq` up to `through_seq` have in the next request,
/// but for the user's first message.
pub(crate) fn bytes_between(
    lines: &[Line],
    path: &[&Line],
    after_seq: u64,
    through_seq: u64,
) -> u64 {
    let sizes = LineSizes::on(lines, path);
    let first_message = path.iter().find(|line| is_message(line));
    path.iter()
        .filter(|line| line.seq > after_seq && line.seq <= through_seq)
        .filter(|line| first_message.is_none_or(|first| line.seq != first.seq))
        .map(|line| sizes.text(line))
        .sum()
}

/// What each line of a path adds to the next request.
#[derive(Debug)]
pub(crate) struct LineSizes<'a> {
    replies: RepliesNow,
    missing: MissingPictures<'a>,
    cleared: Cleared,
    /// The newest line that changed the tools or an earlier message of the request.
    changed_by: Option<u64>,
}

impl<'a> LineSizes<'a> {
    /// On the active `path` of the record `lines`.
    pub(crate) fn on(lines: &[Line], path: &[&'a Line]) -> LineSizes<'a> {
        let changes = path.iter().filter(|line| {
            matches!(
                line.entry,
                Entry::Compacted { .. }
                    | Entry::PicturesCleared { .. }
                    | Entry::PicturesMissing { .. }
            )
        });
        LineSizes {
            replies: RepliesNow::of(lines),
            missing: MissingPictures::on(path),
            cleared: Cleared::on(path),
            changed_by: changes.map(|line| line.seq).max().max(last_added(lines)),
        }
    }

    /// The bytes of the line's text and pictures, less what was cleared or is left out.
    fn text(&self, line: &Line) -> u64 {
        if self.cleared.took_result(line) {
            return 0;
        }
        let pictures = pictures_on(line);
        let gone = if self.replies.leaves_pictures_out || self.cleared.took_pictures(line) {
            pictures.len()
        } else {
            let missing = pictures.iter().filter(|one| self.missing.has(line, one));
            missing.count()
        };
        text_bytes(&line.entry).saturating_sub(picture_bytes(widen(gone)))
    }

    /// The same, with the reasoning that a reply goes back with in the next request.
    pub(crate) fn of_next_request(&self, line: &Line) -> u64 {
        // Anthropic takes its reasoning back only below the messages that it was given under.
        self.with_reasoning(line, self.changed_by.is_none_or(|by| line.seq > by))
    }

    /// The bytes of the reasoning alone that a reply goes back with in the next request.
    fn reasoning(&self, line: &Line) -> u64 {
        self.of_next_request(line).saturating_sub(self.text(line))
    }

    /// The bytes of the line, with the reasoning that a reply goes back with once older turns have
    /// left the view. What comes before every reply that stays is another then.
    pub(crate) fn once_compacted(&self, line: &Line) -> u64 {
        self.with_reasoning(line, false)
    }

    /// A reply with its reasoning counts by the tokens that the provider reported for it.
    fn with_reasoning(&self, line: &Line, is_below_the_same: bool) -> u64 {
        match &line.entry {
            Entry::AssistantMessage {
                stop,
                blocks,
                usage: Some(usage),
                provider_content,
                ..
            } if goes_back(*stop, blocks)
                && !self.replies.of_other_models.contains(&line.seq)
                && (is_below_the_same || provider_content.provider != Provider::Anthropic) =>
            {
                usage.output_tokens.saturating_mul(BYTES_PER_TOKEN)
            }
            _ => self.text(line),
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
}

/// The tokens a call's request held and its reply added, when the provider reported them.
fn reported_tokens(line: &Line) -> Option<u64> {
    let (usage, output) = match &line.entry {
        Entry::AssistantMessage {
            stop,
            blocks,
            usage: Some(usage),
            ..
        } if goes_back(*stop, blocks) => (usage, usage.output_tokens),
        // A reply that isn't sent again counts with its request alone.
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
        | Entry::GitChecked { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::PartTitled { .. }
        | Entry::Compacted { .. }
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
        Entry::PromptStarted { text, attached, .. } | Entry::UserMessage { text, attached, .. } => {
            byte_count(text)
                .saturating_add(picture_bytes(widen(sent_as_pictures(attached).count())))
        }
        Entry::GuardMessage { text, .. } => byte_count(text),
        Entry::Rewound { message, .. } => message.as_deref().map_or(0, byte_count),
        Entry::AssistantMessage { stop, blocks, .. } if goes_back(*stop, blocks) => {
            serde_json::to_string(blocks).map_or(0, |json| widen(json.len()))
        }
        Entry::ToolCallFinished {
            output, pictures, ..
        } => byte_count(output).saturating_add(picture_bytes(widen(pictures.len()))),
        // The line also names the job by the start of its command, which this one doesn't hold.
        Entry::JobEnded {
            job,
            ending,
            ran_ms,
            ..
        } => byte_count(&ended_line(*job, "", ending, *ran_ms)),
        // What came with the session's start and with its changes is counted as one part.
        Entry::SessionStarted(_)
        | Entry::SessionChanged(_)
        // A reply that is not sent again.
        | Entry::AssistantMessage { .. }
        | Entry::TurnStarted { .. }
        | Entry::ModelCallFailed { .. }
        | Entry::ModelCallStopped { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::HookFinished { .. }
        | Entry::GitChecked { .. }
        | Entry::RewindStarted { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::PartTitled { .. }
        | Entry::Compacted { .. }
        | Entry::CheckStarted { .. }
        | Entry::CheckFinished { .. }
        | Entry::JobStarted { .. }
        | Entry::HelperStarted { .. }
        | Entry::HelperEnded { .. }
        | Entry::Inspected { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => 0,
    }
}

/// The bytes that stand in every request of the session `lines`: the system prompt, the tool specs, the
/// project's instructions, the list of skills and the user's notes.
fn fixed_bytes(lines: &[Line]) -> u64 {
    let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) else {
        return 0;
    };
    byte_count(&system_prompt_now(manifest, lines))
        .saturating_add(tool_bytes(&offered_tools(manifest, lines)))
        .saturating_add(byte_count(&opening(manifest)))
}

/// The bytes of the tools that the session was given with this line.
fn bytes_of_more_tools(line: &Line) -> u64 {
    let Entry::SessionChanged(change) = &line.entry else {
        return 0;
    };
    change.more_tools.as_ref().map_or(0, |more| {
        let prompt_end = more.prompt_end.as_deref().map_or(0, byte_count);
        tool_bytes(&more.specs).saturating_add(prompt_end)
    })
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
