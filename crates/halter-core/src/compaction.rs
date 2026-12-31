//! The compaction rule: when older turns leave the model's view, and which.
//!
//! It is worked out from the record before each turn and keeps no state, so a resumed session decides
//! the same as the process that stopped.

use crate::active_path::active_path;
use crate::changed_profile::{ChangedProfile, profile_now};
use crate::clearing::{batch_before_turn, can_clear_after_too_long, retry_promised};
use crate::compacted_view::compacted_view;
use crate::context::goes_back;
use crate::event::{CompactionCause, Entry, LargestPart, Line, SessionChange};
use crate::model::ModelFailure;
use crate::profile::Profile;
use crate::request_estimate::{
    BYTES_PER_TOKEN, LineSizes, bytes_between, estimated_tokens, largest_part, tokens_before_newest,
};

/// The lowest limit. Under it the digests and the turns that stay would leave too little room to
/// work in, so nothing is compacted and a full window ends the prompt.
pub const LEAST_LIMIT: u64 = 40_000;

/// The highest limit that Halter works out. Larger requests cost more than a compaction saves.
const HIGHEST_LIMIT: u64 = 400_000;

/// The share of the window, in percent, that Halter's own limit is.
const LIMIT_PERCENT: u64 = 80;

/// The newest turns stay in view up to one part in this many of the limit.
const NEWEST_TURNS_PART: u64 = 4;

/// The most tokens of the newest turns that stay in view.
const MOST_NEWEST_TOKENS: u64 = 20_000;

/// A message of the user's stands whole up to one part in this many of the limit.
const MESSAGE_PART: u64 = 10;

/// What the session has to do about the size of the next request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// The older turns leave the model's view first.
    Compact(Compaction),
    /// A compaction has just been made and the request still doesn't fit, so the prompt can't go on.
    /// It holds the part that takes the most room.
    TooLarge(Option<LargestPart>),
}

/// The turns that leave the model's view, and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compaction {
    /// What made it due.
    pub because: CompactionCause,
    /// The limit in tokens that the session is kept under.
    pub limit: u64,
    /// The newest line that already left before, or 0.
    pub after_seq: u64,
    /// The newest line that leaves now.
    pub through_seq: u64,
    /// The size in tokens that the next request was estimated at.
    pub tokens_before: u64,
    /// How many bytes of text the leaving lines still had in it.
    pub bytes_removed: u64,
}

impl Compaction {
    /// The most characters of one message that the block of the user's words holds.
    pub(crate) fn most_message_characters(&self) -> usize {
        let characters = self.limit / MESSAGE_PART * BYTES_PER_TOKEN;
        usize::try_from(characters).unwrap_or(usize::MAX)
    }
}

/// What is due before the next turn, or none when the request can go as it is.
///
/// A compaction is due when the next request is estimated at the limit or more, and right after one
/// that the provider refused as too long and the loop said it would try again. The newest turns stay:
/// as many whole ones as fit in a quarter of the limit and 20,000 tokens, and the last one always.
/// With no older turn to take out, the request goes as it is and the provider decides.
///
/// The limit is the `limit_tokens` of the profile's `[compaction]` table, or else 80% of the window
/// and at most 400,000 tokens. Both leave room for the longest reply, as long as that keeps the limit
/// at 40,000 tokens or more. A request that the model refused as too long shows how large its window
/// is at most, so the limit is then at most 80% of that size, and never under 40,000 tokens for it when
/// the profile gives one. With a limit below 40,000 tokens otherwise, with the table's `on` set to
/// false, or with neither a limit, a window nor a refusal to go by, nothing is ever due.
///
/// No two compactions follow each other without a reply of the model's in between. After one, a
/// request over the limit still goes when only the newest turns put it there, since they leave next.
/// It is too large when the rest of it reaches the limit by itself, or all of it reaches the window
/// or the size of one that was refused.
pub fn due_before_turn(lines: &[Line]) -> Option<Due> {
    let path = active_path(lines);
    let profile = profile_now(lines)?;
    let refused = smallest_refused(lines, &path);
    let limit = limit(profile, refused)?;
    let tokens_before = estimated_tokens(lines, &path);
    if compacted_since_reply(&path) {
        let most = profile.model.window_tokens.into_iter().chain(refused).min();
        let is_too_large = tokens_before_newest(lines, &path) >= limit
            || most.is_some_and(|most| tokens_before >= most);
        return is_too_large.then(|| Due::TooLarge(largest_part(lines, &path)));
    }
    let because = if retry_promised(&path) {
        CompactionCause::TooLong
    } else if tokens_before >= limit {
        CompactionCause::Limit
    } else {
        return None;
    };
    compaction(lines, &path, because, limit).map(Due::Compact)
}

/// What a compaction takes out that the user asks for now, however far under the limit the session
/// is. None when the newest turns, which stay, are all there is.
///
/// It goes by the same limit as `due_before_turn`. Where nothing is ever due, since the table has it
/// off or the window is small or not known, the sizes of a limit of 40,000 tokens hold. Right after a
/// request that was refused as too long, that stays the reason.
pub fn due_when_asked(lines: &[Line]) -> Option<Compaction> {
    let path = active_path(lines);
    let limit = own_limit(profile_now(lines)?, smallest_refused(lines, &path));
    let limit = limit.unwrap_or(LEAST_LIMIT).max(LEAST_LIMIT);
    // What a refusal says of the request holds for one with a question about it too.
    let because = if retry_promised(&path) {
        CompactionCause::TooLong
    } else {
        CompactionCause::Asked
    };
    compaction(lines, &path, because, limit)
}

/// What a compaction takes out before the next turn once the session of `lines` has changed to the
/// profile `to`, when nothing else comes first. None when nothing is due then.
pub fn due_after_change(lines: &[Line], to: &ChangedProfile) -> Option<Compaction> {
    let to = to.applied_over(profile_now(lines)?);
    let clearing = to.settings.context.zip(to.settings.model.window_tokens);
    let mut lines = lines.to_vec();
    follow(
        &mut lines,
        Entry::SessionChanged(Box::new(SessionChange {
            profile: Some(Box::new(to)),
            ..SessionChange::default()
        })),
    );
    if let Some((settings, window)) = clearing
        && let Some(batch) = batch_before_turn(&lines, &settings, window)
    {
        follow(&mut lines, batch.line());
    }
    match due_before_turn(&lines)? {
        Due::Compact(compaction) => Some(compaction),
        Due::TooLarge(_) => None,
    }
}

/// The most tokens that the session of `lines` is kept under, by the same limit as `due_before_turn`,
/// also where nothing is compacted on its own. None when neither the profile nor a refusal tells.
pub(crate) fn most_conversation_tokens(lines: &[Line]) -> Option<u64> {
    own_limit(
        profile_now(lines)?,
        smallest_refused(lines, &active_path(lines)),
    )
}

/// Puts `entry` at the end of `lines`, as if it had just been written.
fn follow(lines: &mut Vec<Line>, entry: Entry) {
    let Some(last) = lines.last() else {
        return;
    };
    let next = Line {
        seq: last.seq + 1,
        parent: Some(last.seq),
        ts: last.ts,
        entry,
    };
    lines.push(next);
}

/// The compaction of a session that is kept under `limit` tokens, or none when no older turn is left
/// to take out.
fn compaction(
    lines: &[Line],
    path: &[&Line],
    because: CompactionCause,
    limit: u64,
) -> Option<Compaction> {
    let after_seq = compacted_view(path).map_or(0, |view| view.through_seq);
    let through_seq = through_seq(lines, path, after_seq, limit)?;
    Some(Compaction {
        because,
        limit,
        after_seq,
        through_seq,
        tokens_before: estimated_tokens(lines, path),
        bytes_removed: bytes_between(lines, path, after_seq, through_seq),
    })
}

/// Whether a request that the provider just refused as too long can be tried again shorter, with old
/// output cleared or older turns compacted.
pub(crate) fn can_shorten(lines: &[Line]) -> bool {
    can_clear_after_too_long(lines) || can_compact_after_too_long(lines)
}

/// Whether older turns are left to compact after a refusal. Right after a compaction none are, so a
/// second refusal ends the prompt.
fn can_compact_after_too_long(lines: &[Line]) -> bool {
    let path = active_path(lines);
    let refused = smallest_refused(lines, &path)
        .into_iter()
        .chain([estimated_tokens(lines, &path)])
        .min();
    let Some(limit) = profile_now(lines).and_then(|profile| limit(profile, refused)) else {
        return false;
    };
    let after_seq = compacted_view(&path).map_or(0, |view| view.through_seq);
    !compacted_since_reply(&path) && through_seq(lines, &path, after_seq, limit).is_some()
}

/// The limit under `profile`, once a request of `refused` tokens was too long for its model. None when
/// nothing is to be compacted on its own.
fn limit(profile: &Profile, refused: Option<u64>) -> Option<u64> {
    let is_off = profile.compaction.is_some_and(|settings| !settings.on);
    own_limit(profile, refused).filter(|limit| !is_off && *limit >= LEAST_LIMIT)
}

/// The limit that `profile` and what its model refused lead to, or none when neither tells of one.
fn own_limit(profile: &Profile, refused: Option<u64>) -> Option<u64> {
    let settings = profile.compaction;
    let window = profile.model.window_tokens;
    let own = |window: u64| (window.saturating_mul(LIMIT_PERCENT) / 100).min(HIGHEST_LIMIT);
    // A server can refuse a request that leaves no room for the longest reply.
    let room = window.map(|window| {
        let room = window.saturating_sub(profile.model.max_output_tokens.into());
        room.max(LEAST_LIMIT).min(window)
    });
    let given = settings.and_then(|settings| settings.limit_tokens);
    let of_profile = given.or(window.map(own)).into_iter().chain(room).min();
    let refused = refused.map(own);
    match of_profile {
        // The size that was refused is an estimate, and text that is dense in tokens has more.
        Some(limit) => Some(refused.map_or(limit, |refused| limit.min(refused.max(LEAST_LIMIT)))),
        None => refused,
    }
}

/// The size of the smallest request on `path` that the model in force refused as too long.
fn smallest_refused(lines: &[Line], path: &[&Line]) -> Option<u64> {
    let since = lines
        .iter()
        .rfind(
            |line| matches!(&line.entry, Entry::SessionChanged(change) if change.profile.is_some()),
        )
        .map_or(0, |line| line.seq);
    path.iter()
        .enumerate()
        .filter(|(_, line)| line.seq > since)
        .filter(|(_, line)| {
            matches!(
                &line.entry,
                Entry::ModelCallFailed {
                    failure: ModelFailure::ContextTooLong,
                    ..
                }
            )
        })
        .map(|(at, line)| {
            let before = lines.partition_point(|earlier| earlier.seq < line.seq);
            estimated_tokens(&lines[..before], &path[..at])
        })
        .min()
}

/// The part that takes the most room in a request that was refused as too long although a compaction
/// had just been made, or none when none had.
pub(crate) fn largest_after_compaction(lines: &[Line]) -> Option<LargestPart> {
    let path = active_path(lines);
    compacted_since_reply(&path)
        .then(|| largest_part(lines, &path))
        .flatten()
}

/// Whether the model has not replied since the last compaction.
fn compacted_since_reply(path: &[&Line]) -> bool {
    path.iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::AssistantMessage { .. }))
        .any(|line| matches!(line.entry, Entry::Compacted { .. }))
}

/// The newest line that leaves, or none when no turn after the line `after_seq` can.
///
/// The newest turns stay as far as they fit. A compaction also drops the reasoning that Anthropic takes
/// back only below unchanged messages. So where all turns fit without it but not with it, the oldest
/// one leaves alone.
fn through_seq(lines: &[Line], path: &[&Line], after_seq: u64, limit: u64) -> Option<u64> {
    let most = (limit / NEWEST_TURNS_PART).min(MOST_NEWEST_TOKENS);
    let mut kept_from = Vec::new();
    let mut kept_bytes = 0_u64;
    let sizes = LineSizes::on(lines, path);
    // A reply that isn't sent again is no turn that the model could go on from.
    let replies = path.iter().enumerate().rev().filter(|(_, line)| {
        line.seq > after_seq
            && matches!(&line.entry, Entry::AssistantMessage { stop, blocks, .. } if goes_back(*stop, blocks))
    });
    for (reply_at, _) in replies {
        let start = path[..reply_at]
            .iter()
            .rposition(|line| matches!(line.entry, Entry::TurnStarted { .. }))?;
        let end = kept_from.last().copied().unwrap_or(path.len());
        let turn = path[start..end].iter();
        let bytes = turn.map(|line| sizes.once_compacted(line)).sum::<u64>();
        if !kept_from.is_empty() && (kept_bytes + bytes) / BYTES_PER_TOKEN > most {
            break;
        }
        kept_bytes += bytes;
        kept_from.push(start);
    }
    let first_kept = kept_from.pop()?;
    newest_leaving(path, after_seq, first_kept).or_else(|| {
        let kept = path[first_kept..].iter();
        let sent_now = kept.map(|line| sizes.of_next_request(line)).sum::<u64>();
        let second = kept_from.pop()?;
        (sent_now / BYTES_PER_TOKEN > most)
            .then(|| newest_leaving(path, after_seq, second))
            .flatten()
    })
}

/// The last line of a turn or of a prompt before the place `first_kept` on `path`, or none when no turn
/// between the line `after_seq` and that place is there to leave.
///
/// What was written to the model between that line and the first turn that stays has not been answered
/// in a turn that leaves, so it stays in its place.
fn newest_leaving(path: &[&Line], after_seq: u64, first_kept: usize) -> Option<u64> {
    let last_leaving = path[..first_kept].iter().rfind(|line| {
        matches!(
            line.entry,
            Entry::AssistantMessage { .. }
                | Entry::ToolCallFinished { .. }
                | Entry::PromptEnded { .. }
                | Entry::CheckFinished { .. }
        )
    })?;
    let through = last_leaving.seq;
    path[..first_kept]
        .iter()
        .any(|line| {
            line.seq > after_seq
                && line.seq <= through
                && matches!(line.entry, Entry::AssistantMessage { .. })
        })
        .then_some(through)
}
