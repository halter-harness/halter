//! The meter: what each model call used and cost, and whether the prompt cache held, worked out
//! from the record.
//!
//! It keeps no state and writes nothing, so a live session, a resumed one and an old record all
//! give the same rows, and the rows can never disagree with the record.

use std::time::Duration;

use jiff::Timestamp;

use crate::changed_profile::{is_same_model, profile_now};
use crate::event::{Entry, Line};
use crate::model::Usage;
use crate::profile::Profile;
use crate::receipt::RewindKind;
use crate::totals::RunningCost;

/// The smallest previous request the cache check looks at. Below this a provider may not cache
/// at all, so a small cache read says nothing.
const COLD_CHECK_MIN_TOKENS: u64 = 4_096;

/// One model call, as the record tells it.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterRow {
    /// The `seq` of the line that ended the call: its reply, its failure or its stop.
    pub seq: u64,
    /// The prompt the call belongs to.
    pub prompt: u32,
    /// The turn the call belongs to, counted from 1 in its prompt.
    pub turn: u32,
    /// How the call ended.
    pub outcome: CallOutcome,
    /// The tokens the provider reported, or none when it reported none.
    pub usage: Option<Usage>,
    /// Input, cache read and cache write tokens added up, or none without usage.
    pub request_tokens: Option<u64>,
    /// Cache read tokens over request tokens, from 0 to 1, or none without usage or for an empty
    /// request.
    pub cache_read_share: Option<f64>,
    /// What the call cost in US dollars, as the record stored it.
    pub cost_usd: Option<f64>,
    /// What the session has cost up to and including this call, or none once it had a call to a
    /// model without prices or a reply whose tokens went unreported.
    pub session_cost_usd: Option<f64>,
    /// Request tokens over the `window_tokens` of the profile the call was made with, or none when
    /// either is missing.
    pub window_share: Option<f64>,
    /// Set when the cache read far less than the call before it, which a healthy cache never
    /// does.
    pub cold: Option<ColdCache>,
}

/// How a model call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallOutcome {
    /// The reply arrived in full.
    Reply,
    /// The call failed.
    Failed,
    /// The call was stopped part way, by a cancel or the prompt's time running out.
    Stopped,
    /// A call to the reviewer model about a gate question, which may be another model with its
    /// own prices and window.
    Review,
    /// A call for the model's notes, made before older turns left its view. It counts in the turn
    /// before it.
    Notes,
    /// A call for the title of a part of the work, made beside the work.
    Title,
    /// All calls of a helper, added up. It may be another model with its own prices and window.
    Helper,
}

/// A call whose cache read was under half the previous request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColdCache {
    /// The time from the start of the previous request to the start of this one. A provider
    /// drops a cache entry some time after its last use, so a long pause can explain a cold call.
    pub pause: Duration,
    /// Whether old tool output was cleared or older turns were compacted since the previous request.
    /// Either changes the request from its first changed line on, so the cache cannot match past
    /// it.
    pub after_clear: bool,
}

/// A request of the session, as far as the cache it left behind goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheUse {
    /// When the request started, which is when a provider starts to count how long the cache
    /// goes unused.
    pub started: Timestamp,
    /// The tokens the request held.
    pub request_tokens: u64,
}

/// What the lines read so far say of the session's cache.
#[derive(Default)]
struct CacheSoFar {
    /// None before the first call, and once the next request can't start with the last one.
    previous: Option<CacheUse>,
    /// What came since that request.
    since_previous: SincePrevious,
    /// Whether the model's provider has reported a cache read.
    read_seen: bool,
    /// Whether the last request's provider reported a cache write.
    written: bool,
}

/// What came since the previous request that matters to its cache. The later one here outweighs the
/// one before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum SincePrevious {
    #[default]
    Nothing,
    /// Something that leaves open what the next request finds in the cache, or for how long.
    Unsure,
    /// The conversation was shortened.
    Shortened,
}

impl CacheSoFar {
    /// Takes in what `entry` does to the cache, in a session that went by the profile `before`. The
    /// end of a call is not among it.
    fn take_in(&mut self, entry: &Entry, before: Option<&Profile>) {
        if let Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::Compacted { .. } = entry
        {
            self.since_previous = SincePrevious::Shortened;
        }
        // The next request holds a shorter conversation than the last one, so the provider's
        // cache can't serve what follows the rewind's target, and nothing is wrong with it.
        if let Entry::Rewound {
            kind: RewindKind::FilesAndConversation | RewindKind::Conversation,
            ..
        } = entry
        {
            self.previous = None;
        }
        if let Some(changed) = changed_to(entry) {
            // Another model has a cache of its own, which holds nothing of this session yet.
            if !before.is_some_and(|before| is_same_model(before, changed)) {
                self.previous = None;
                self.read_seen = false;
            }
        }
        if leaves_the_cache_unsure(entry, before) {
            self.since_previous = self.since_previous.max(SincePrevious::Unsure);
        }
    }

    /// Takes in a call that started at `started` and reported this `usage`.
    fn take_in_call(&mut self, usage: &Usage, started: Timestamp) {
        self.since_previous = SincePrevious::Nothing;
        self.read_seen |= usage.cache_read_tokens > 0;
        self.written = usage.cache_write_tokens > 0;
        self.previous = Some(CacheUse {
            request_tokens: tokens_in_request(usage),
            started,
        });
    }
}

/// Whether nobody can tell after `entry` what the next request finds in the cache, or for how long,
/// in a session that went by the profile `before`.
fn leaves_the_cache_unsure(entry: &Entry, before: Option<&Profile>) -> bool {
    // A call for notes used the cache, at a time that no line tells.
    let used_it = matches!(entry, Entry::NotesWritten { usage: Some(_), .. });
    // The tools come before the conversation in a request.
    let has_new_tools =
        matches!(entry, Entry::SessionChanged(change) if change.more_tools.is_some());
    // Another effort empties the cache at some providers.
    let has_another_effort = changed_to(entry)
        .zip(before)
        .is_some_and(|(changed, before)| changed.model.effort != before.model.effort);
    used_it || has_new_tools || has_another_effort
}

/// Works out one row for each model call in `lines`, in record order.
///
/// `lines` are the whole record, since a call on a branch that a rewind left was paid for too.
/// The first call after a rewind of the conversation, or to a model the session changed to, gets no
/// cache check.
///
/// They start with line 0, which holds the first profile's prices and window. Every reply, failed
/// call and stopped call gets a row, with or without token counts, and so does each review and each
/// call for notes, on a row of its own, and each helper with all its calls. They are left out of the
/// cache check: no line says when a call for notes began, and the requests of a review and of a
/// helper are not the session's, so they have no window share either.
pub fn meter_rows(lines: &[Line]) -> Vec<MeterRow> {
    rows_and_cache(lines).0
}

/// The last request of `lines`, the whole record, whose cache the next request can read.
///
/// It is none when no call has reported a cache, and once a rewind, a shortened conversation, new
/// tools or a change of model keeps the next request from starting with the last one. It is none too
/// after a change of effort, which empties the cache at some providers, and after a call for notes,
/// which used the cache at a time that no line tells. A call that reported no tokens is passed
/// over, since it may never have reached the model.
pub fn cache_in_use(lines: &[Line]) -> Option<CacheUse> {
    let cache = rows_and_cache(lines).1;
    let is_cached = cache.read_seen || cache.written;
    let is_as_it_was = cache.since_previous == SincePrevious::Nothing;
    cache.previous.filter(|_| is_cached && is_as_it_was)
}

/// The meter's rows for `lines`, and what they leave the cache at.
fn rows_and_cache(lines: &[Line]) -> (Vec<MeterRow>, CacheSoFar) {
    let mut profile = lines.first().and_then(|line| match &line.entry {
        Entry::SessionStarted(manifest) => Some(&manifest.profile),
        _ => None,
    });
    let mut rows = Vec::new();
    let mut prompt = 0;
    let mut latest_turn = 0;
    let mut call_started = lines.first().map_or(Timestamp::UNIX_EPOCH, |line| line.ts);
    let mut cache = CacheSoFar::default();
    let mut session_cost = RunningCost::default();
    for line in lines {
        if let Entry::PromptStarted { prompt: number, .. } = &line.entry {
            prompt = *number;
        }
        if let Entry::TurnStarted { turn, .. } = &line.entry {
            latest_turn = *turn;
            call_started = line.ts;
        }
        cache.take_in(&line.entry, profile);
        profile = changed_to(&line.entry).or(profile);
        session_cost.take_in(&line.entry);
        let session_cost_usd = session_cost
            .usd(profile.is_some_and(|profile| profile.price_usd_per_million_tokens.is_some()));
        if let Some(row) = apart_row(line, profile) {
            rows.push(MeterRow {
                prompt,
                turn: latest_turn,
                session_cost_usd,
                ..row
            });
        }
        let Some((turn, outcome, usage, cost_usd)) = call_ended(&line.entry) else {
            continue;
        };
        let request_tokens = usage.as_ref().map(tokens_in_request);
        let cold = usage
            .as_ref()
            .zip(cache.previous.filter(|_| cache.read_seen))
            .and_then(|(usage, previous)| {
                let after_clear = cache.since_previous == SincePrevious::Shortened;
                cold_cache(usage, previous, call_started, after_clear)
            });
        rows.push(MeterRow {
            seq: line.seq,
            prompt,
            turn,
            outcome,
            usage,
            request_tokens,
            cache_read_share: usage.as_ref().and_then(cache_read_share),
            cost_usd,
            session_cost_usd,
            window_share: window_share(request_tokens, profile),
            cold,
        });
        if let Some(usage) = usage {
            cache.take_in_call(&usage, call_started);
        }
        // The next attempt of a failed call starts once the wait the record names is over.
        if let Entry::ModelCallFailed {
            retry_in_ms: Some(wait),
            ..
        } = &line.entry
        {
            // A wait too long for a timestamp can only come from a damaged record, and then the
            // retry is taken to start when the failure was written.
            call_started = line
                .ts
                .checked_add(Duration::from_millis(*wait))
                .unwrap_or(line.ts);
        }
    }
    (rows, cache)
}

/// The latest call in `lines`, with its window share worked out for the model the session goes by
/// now, or none before the first call. A call for a title is passed over but for its cost, since it says
/// nothing of the conversation.
///
/// After a change of model it says nothing of the cache, which was the other model's.
pub fn meter_now(lines: &[Line]) -> Option<MeterRow> {
    let mut rows = meter_rows(lines);
    let session_cost_usd = rows.last()?.session_cost_usd;
    rows.retain(|row| row.outcome != CallOutcome::Title);
    let mut row = MeterRow {
        session_cost_usd,
        ..rows.pop()?
    };
    let now = profile_now(lines)?;
    let called = profile_now(&lines[..lines.partition_point(|line| line.seq < row.seq)])?;
    if !is_same_model(called, now) {
        row.cache_read_share = None;
        row.cold = None;
    }
    row.window_share = match row.outcome {
        CallOutcome::Review | CallOutcome::Helper | CallOutcome::Title => None,
        CallOutcome::Reply | CallOutcome::Failed | CallOutcome::Stopped | CallOutcome::Notes => {
            window_share(row.request_tokens, Some(now))
        }
    };
    Some(row)
}

/// The profile that `entry` changes the session to, if it does.
fn changed_to(entry: &Entry) -> Option<&Profile> {
    match entry {
        Entry::SessionChanged(change) => change.profile.as_deref().map(|change| &change.settings),
        _ => None,
    }
}

fn window_share(request_tokens: Option<u64>, profile: Option<&Profile>) -> Option<f64> {
    Some(share(request_tokens?, profile?.model.window_tokens?))
}

/// The turn, outcome, tokens and cost of a session model call that `entry` ends, or none for
/// any other line.
fn call_ended(entry: &Entry) -> Option<(u32, CallOutcome, Option<Usage>, Option<f64>)> {
    match entry {
        Entry::AssistantMessage {
            turn,
            usage,
            cost_usd,
            ..
        } => Some((*turn, CallOutcome::Reply, *usage, *cost_usd)),
        Entry::ModelCallFailed {
            turn,
            usage,
            cost_usd,
            ..
        } => Some((*turn, CallOutcome::Failed, *usage, *cost_usd)),
        Entry::ModelCallStopped {
            turn,
            usage,
            cost_usd,
            ..
        } => Some((*turn, CallOutcome::Stopped, *usage, *cost_usd)),
        Entry::SessionStarted(_)
        | Entry::PromptStarted { .. }
        | Entry::UserMessage { .. }
        | Entry::GuardMessage { .. }
        | Entry::TurnStarted { .. }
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
        | Entry::ToolCallStarted { .. }
        | Entry::ToolCallFinished { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::SessionChanged(_)
        | Entry::HookFinished { .. }
        | Entry::GitChecked { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => None,
    }
}

/// The row of what is not one of the conversation's own turns, or none for any other line: a review,
/// a call for notes or a title, or a helper with all its calls. Where it stands and what the session has cost are for the caller
/// to fill in.
///
/// It has no cache check. The requests of a review and of a helper are not the session's, so they
/// have no window share either.
fn apart_row(line: &Line, profile: Option<&Profile>) -> Option<MeterRow> {
    let (outcome, usage, cost_usd, profile) = match &line.entry {
        Entry::ApprovalReviewed {
            usage, cost_usd, ..
        } => (CallOutcome::Review, Some(*usage), *cost_usd, None),
        Entry::NotesWritten {
            usage, cost_usd, ..
        } => (CallOutcome::Notes, *usage, *cost_usd, profile),
        // Its request is not the conversation's, so it has no share of the window.
        Entry::PartTitled {
            usage, cost_usd, ..
        } => (CallOutcome::Title, *usage, *cost_usd, None),
        Entry::HelperEnded { used, .. } => {
            (CallOutcome::Helper, Some(used.usage), used.cost_usd, None)
        }
        _ => return None,
    };
    let request_tokens = usage.as_ref().map(tokens_in_request);
    Some(MeterRow {
        seq: line.seq,
        prompt: 0,
        turn: 0,
        outcome,
        usage,
        request_tokens,
        cache_read_share: usage.as_ref().and_then(cache_read_share),
        cost_usd,
        session_cost_usd: None,
        window_share: window_share(request_tokens, profile),
        cold: None,
    })
}

/// Every input token of a request: those sent fresh, read from the cache and written to it.
pub fn tokens_in_request(usage: &Usage) -> u64 {
    // The counts come from a provider, so a wild one saturates rather than panics.
    usage
        .input_tokens
        .saturating_add(usage.cache_read_tokens)
        .saturating_add(usage.cache_write_tokens)
}

fn cache_read_share(usage: &Usage) -> Option<f64> {
    let total = tokens_in_request(usage);
    (total > 0).then(|| share(usage.cache_read_tokens, total))
}

/// Whether a call's cache read is under half the previous request, when that request was big
/// enough to have been cached.
///
/// Providers cache in blocks and report the split their own way, so an exact match would flag
/// healthy calls. Half leaves room for that and still catches a cache that broke.
fn cold_cache(
    usage: &Usage,
    previous: CacheUse,
    started: Timestamp,
    after_clear: bool,
) -> Option<ColdCache> {
    let is_cold = previous.request_tokens >= COLD_CHECK_MIN_TOKENS
        && usage.cache_read_tokens.saturating_mul(2) < previous.request_tokens;
    // A clock stepped back between the two calls counts as no pause.
    let pause = Duration::try_from(started.duration_since(previous.started)).unwrap_or_default();
    is_cold.then_some(ColdCache { pause, after_clear })
}

fn share(part: u64, whole: u64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "token counts are far below 2^53, so the conversion is exact"
    )]
    let (part, whole) = (part as f64, whole as f64);
    part / whole
}
