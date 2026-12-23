//! The meter: what each model call used and cost, and whether the prompt cache held, worked out
//! from the record.
//!
//! It keeps no state and writes nothing, so a live session, a resumed one and an old record all
//! give the same rows, and the rows can never disagree with the record.

use std::time::Duration;

use jiff::Timestamp;

use crate::event::{Entry, Line};
use crate::model::Usage;
use crate::receipt::RewindKind;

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
    /// What the session has cost up to and including this call, or none without prices or once a
    /// reply's tokens went unreported.
    pub session_cost_usd: Option<f64>,
    /// Request tokens over the profile's `window_tokens`, or none when either is missing.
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
}

/// A call whose cache read was under half the previous request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColdCache {
    /// The time from the start of the previous request to the start of this one. A provider
    /// drops a cache entry some time after its last use, so a long pause can explain a cold call.
    pub pause: Duration,
    /// Whether old tool output was cleared since the previous request. A clear changes the
    /// request from its first cleared result on, so the cache cannot match past it.
    pub after_clear: bool,
}

/// The previous request the cache check compares a call with.
#[derive(Clone, Copy)]
struct Previous {
    request_tokens: u64,
    started: Timestamp,
}

/// Works out one row for each model call in `lines`, in record order.
///
/// `lines` are the whole record, since a call on a branch that a rewind left was paid for too.
/// The first call after a rewind of the conversation gets no cache check.
///
/// They start with line 0, which holds the profile's prices and window. Every reply, failed
/// call and stopped call gets a row, with or without token counts, and so does each review, on a
/// row of its own. A review is left out of the cache check and has no window share, since the
/// reviewer's request is not the session's.
pub fn meter_rows(lines: &[Line]) -> Vec<MeterRow> {
    let (has_prices, window_tokens) = match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) => (
            manifest.profile.price_usd_per_million_tokens.is_some(),
            manifest.profile.model.window_tokens,
        ),
        _ => (false, None),
    };
    let mut rows = Vec::new();
    let mut prompt = 0;
    let mut latest_turn = 0;
    let mut call_started = lines.first().map_or(Timestamp::UNIX_EPOCH, |line| line.ts);
    let mut previous: Option<Previous> = None;
    let mut cache_seen = false;
    let mut cleared_since_previous = false;
    let mut session_cost_usd = has_prices.then_some(0.0);
    for line in lines {
        if let Entry::PromptStarted { prompt: number, .. } = &line.entry {
            prompt = *number;
        }
        if let Entry::TurnStarted { turn, .. } = &line.entry {
            latest_turn = *turn;
            call_started = line.ts;
        }
        if let Entry::ContextCleared { .. } | Entry::PicturesMissing { .. } = &line.entry {
            cleared_since_previous = true;
        }
        // The next request holds a shorter conversation than the last one, so the provider's
        // cache can't serve what follows the rewind's target, and nothing is wrong with it.
        if let Entry::Rewound {
            kind: RewindKind::FilesAndConversation | RewindKind::Conversation,
            ..
        } = &line.entry
        {
            previous = None;
        }
        if let Entry::ApprovalReviewed {
            usage, cost_usd, ..
        } = &line.entry
        {
            // A review with no cost makes the session's cost unknown, as in its totals.
            session_cost_usd = session_cost_usd
                .zip(*cost_usd)
                .map(|(total, cost)| total + cost);
            let at = (prompt, latest_turn);
            rows.push(review_row(line.seq, at, usage, *cost_usd, session_cost_usd));
        }
        let Some((turn, outcome, usage, cost_usd)) = call_ended(&line.entry) else {
            continue;
        };
        session_cost_usd = add_cost(session_cost_usd, outcome, usage.as_ref(), cost_usd);
        let request_tokens = usage.as_ref().map(tokens_in_request);
        let cold = usage
            .as_ref()
            .zip(previous.filter(|_| cache_seen))
            .and_then(|(usage, previous)| {
                cold_cache(usage, previous, call_started, cleared_since_previous)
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
            window_share: request_tokens.zip(window_tokens).map(|(n, w)| share(n, w)),
            cold,
        });
        if let Some(usage) = usage {
            cleared_since_previous = false;
            cache_seen |= usage.cache_read_tokens > 0;
            previous = Some(Previous {
                request_tokens: tokens_in_request(&usage),
                started: call_started,
            });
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
    rows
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
        | Entry::PicturesMissing { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::ToolCallFinished { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::SessionChanged(_)
        | Entry::HookFinished { .. }
        | Entry::RewindStarted { .. }
        | Entry::Rewound { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => None,
    }
}

/// The row of one review, in the turn whose call it answered about. It has no window share and
/// no cache check, since its request is not the session's.
fn review_row(
    seq: u64,
    (prompt, turn): (u32, u32),
    usage: &Usage,
    cost_usd: Option<f64>,
    session_cost_usd: Option<f64>,
) -> MeterRow {
    MeterRow {
        seq,
        prompt,
        turn,
        outcome: CallOutcome::Review,
        usage: Some(*usage),
        request_tokens: Some(tokens_in_request(usage)),
        cache_read_share: cache_read_share(usage),
        cost_usd,
        session_cost_usd,
        window_share: None,
        cold: None,
    }
}

/// Adds one call to the session's cost, the same way the prompt's totals count it: a reply with
/// no token counts makes the cost unknown from then on, and a failed or stopped call with none
/// adds nothing, since it may have cost nothing.
fn add_cost(
    total: Option<f64>,
    outcome: CallOutcome,
    usage: Option<&Usage>,
    cost_usd: Option<f64>,
) -> Option<f64> {
    match (outcome, usage) {
        (CallOutcome::Reply, None) => None,
        (CallOutcome::Failed | CallOutcome::Stopped | CallOutcome::Review, None) => total,
        (_, Some(_)) => total.map(|total| total + cost_usd.unwrap_or_default()),
    }
}

/// Every input token of a request: those sent fresh, read from the cache and written to it.
fn tokens_in_request(usage: &Usage) -> u64 {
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
    previous: Previous,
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
