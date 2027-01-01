//! What replies cost, and what a prompt and its session have used, counted from the record.

use std::ops::RangeInclusive;

use jiff::Timestamp;

use crate::changed_profile::profile_now;
use crate::event::{Entry, Line, NotesFailure, Totals};
use crate::meter::tokens_in_request;
use crate::model::Usage;
use crate::profile::Prices;

/// What one call that lasted `during` cost in US dollars, at the prices for then and for the length
/// of its prompt, or none without prices.
pub(crate) fn cost_usd(
    usage: &Usage,
    prices: Option<&Prices>,
    during: &RangeInclusive<Timestamp>,
) -> Option<f64> {
    let prices = prices?.for_a_call(tokens_in_request(usage), during);
    #[expect(
        clippy::cast_precision_loss,
        reason = "token counts are far below 2^53, so the conversion is exact"
    )]
    let dollars = |tokens: u64, per_million: f64| tokens as f64 * per_million / 1_000_000.0;
    Some(
        dollars(usage.input_tokens, prices.input)
            + dollars(usage.output_tokens, prices.output)
            + dollars(usage.cache_read_tokens, prices.cache_read)
            + dollars(usage.cache_write_tokens, prices.cache_write),
    )
}

/// What the whole session has used, counted from its whole record, a prompt that never ended
/// included. See [`RunningCost`] for when the cost is none.
pub fn session_totals(lines: &[Line]) -> Totals {
    prompt_and_session_totals(lines).1
}

/// What the latest prompt and the whole session have used, from every reply, every failed or
/// stopped attempt, every review, every call for notes or a title and every helper in `lines`. Only
/// the conversation's own replies count as turns.
///
/// `lines` are the whole record: a branch that a rewind left was paid for too. Each call counts at
/// the cost its line names, which is the price of the model that answered it.
pub(crate) fn prompt_and_session_totals(lines: &[Line]) -> (Totals, Totals) {
    let has_prices =
        profile_now(lines).is_some_and(|profile| profile.price_usd_per_million_tokens.is_some());
    let mut prompt = Counted::default();
    let mut session = Counted::default();
    for line in lines {
        if let Entry::PromptStarted { .. } = line.entry {
            prompt = Counted::default();
        }
        for counted in [&mut prompt, &mut session] {
            counted.take_in(&line.entry);
        }
    }
    (prompt.totals(has_prices), session.totals(has_prices))
}

/// What the helpers of the latest prompt in `lines` used, their own turns included, or none when it
/// had none.
pub(crate) fn helper_totals(lines: &[Line]) -> Option<Totals> {
    let start = lines
        .iter()
        .rposition(|line| matches!(line.entry, Entry::PromptStarted { .. }))?;
    let mut helpers = Counted::default();
    let mut had_one = false;
    for line in &lines[start..] {
        if let Entry::HelperEnded { used, .. } = &line.entry {
            had_one = true;
            helpers.take_in(&line.entry);
            helpers.turns = helpers.turns.saturating_add(used.turns);
        }
    }
    had_one.then(|| helpers.totals(false))
}

/// The cost of a session's calls up to some point.
///
/// It is unknown from the first call on whose cost is: one to a model without prices, or one that
/// was answered and whose tokens went unreported. A failed or stopped call with no tokens adds
/// nothing: it may have cost nothing, such as a refused request.
#[derive(Clone, Copy, Default)]
pub(crate) struct RunningCost {
    known_usd: f64,
    has_calls: bool,
    is_unknown: bool,
}

impl RunningCost {
    /// Counts the call that `entry` ends, if it ends one.
    pub(crate) fn take_in(&mut self, entry: &Entry) {
        let Some(call) = call_ended_by(entry) else {
            return;
        };
        match (call.usage, call.cost_usd) {
            (Some(_), Some(cost)) => {
                self.known_usd += cost;
                self.has_calls = true;
            }
            (Some(_), None) => self.is_unknown = true,
            (None, _) => self.is_unknown |= call.was_answered,
        }
    }

    /// The cost in US dollars, or none when it is unknown. Before the first call that cost
    /// something it is 0 for a model that `has_prices`, and none for one without.
    pub(crate) fn usd(self, has_prices: bool) -> Option<f64> {
        (!self.is_unknown && (self.has_calls || has_prices)).then_some(self.known_usd)
    }
}

/// What the calls of a prompt or a session used.
#[derive(Default)]
struct Counted {
    turns: u32,
    usage: Usage,
    cost: RunningCost,
}

impl Counted {
    fn take_in(&mut self, entry: &Entry) {
        self.cost.take_in(entry);
        let Some(call) = call_ended_by(entry) else {
            return;
        };
        self.turns = self.turns.saturating_add(u32::from(call.is_turn));
        if let Some(usage) = call.usage {
            add(&mut self.usage, usage);
        }
    }

    fn totals(&self, has_prices: bool) -> Totals {
        Totals {
            turns: self.turns,
            usage: self.usage,
            cost_usd: self.cost.usd(has_prices),
        }
    }
}

/// What a line says about the model call that it ends, or about all calls of the helper that it ends.
struct EndedCall<'a> {
    /// Whether it is one of the conversation's own turns.
    is_turn: bool,
    /// Whether the model answered, so that the call cost something.
    was_answered: bool,
    usage: Option<&'a Usage>,
    cost_usd: Option<f64>,
}

fn call_ended_by(entry: &Entry) -> Option<EndedCall<'_>> {
    let (is_turn, was_answered, usage, cost_usd) = match entry {
        Entry::AssistantMessage {
            usage, cost_usd, ..
        } => (true, true, usage.as_ref(), cost_usd),
        // A title without token counts is left out of the cost like a failed call. An unknown cost ends
        // the work under a cost cap, and a title is no reason for that.
        Entry::ModelCallFailed {
            usage, cost_usd, ..
        }
        | Entry::ModelCallStopped {
            usage, cost_usd, ..
        }
        | Entry::PartTitled {
            usage, cost_usd, ..
        } => (false, false, usage.as_ref(), cost_usd),
        Entry::NotesWritten {
            usage,
            cost_usd,
            failure,
            ..
        } => {
            let was_answered = match failure {
                None | Some(NotesFailure::NoText) => true,
                Some(NotesFailure::ModelError { .. } | NotesFailure::Stopped) => false,
            };
            (false, was_answered, usage.as_ref(), cost_usd)
        }
        // A helper's calls are lines of its own record, and this one adds them up.
        Entry::HelperEnded { used, .. } => {
            let was_reported = used.usage != Usage::default() || used.cost_usd.is_some();
            let usage = was_reported.then_some(&used.usage);
            (false, used.turns > 0, usage, &used.cost_usd)
        }
        // A review is a model call too, so it counts against the prompt's cost and the cap.
        Entry::ApprovalReviewed {
            usage, cost_usd, ..
        } => (false, true, Some(usage), cost_usd),
        Entry::SessionStarted(_)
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
        | Entry::Compacted { .. }
        | Entry::CheckStarted { .. }
        | Entry::CheckFinished { .. }
        | Entry::JobStarted { .. }
        | Entry::JobEnded { .. }
        | Entry::HelperStarted { .. }
        | Entry::Inspected { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => return None,
    };
    Some(EndedCall {
        is_turn,
        was_answered,
        usage,
        cost_usd: *cost_usd,
    })
}

/// Adds one attempt's tokens.
fn add(sum: &mut Usage, usage: &Usage) {
    // The counts come from a provider, so a wild one saturates rather than panics.
    sum.input_tokens = sum.input_tokens.saturating_add(usage.input_tokens);
    sum.cache_read_tokens = sum
        .cache_read_tokens
        .saturating_add(usage.cache_read_tokens);
    sum.cache_write_tokens = sum
        .cache_write_tokens
        .saturating_add(usage.cache_write_tokens);
    sum.output_tokens = sum.output_tokens.saturating_add(usage.output_tokens);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Totals;
    use crate::model::ModelFailure;
    use crate::profile::LongPromptPrices;

    #[test]
    fn a_call_is_priced_by_the_length_of_its_own_prompt() {
        let prices = Prices {
            input: 2.0,
            output: 10.0,
            cache_read: 0.1,
            cache_write: 2.5,
            long_prompts: vec![LongPromptPrices {
                over_tokens: 272_000,
                input: 4.0,
                output: 15.0,
                cache_read: 0.2,
                cache_write: 5.0,
            }],
            peak_hours: Vec::new(),
        };
        // Tokens read from the cache and written to it count for the length too, and past it
        // every token of the call has the higher price.
        for (cache_read_tokens, expected) in [
            (268_000, 0.002 + 0.0268 + 0.0075 + 0.01),
            (268_001, 0.004 + 0.053_600_2 + 0.015 + 0.015),
        ] {
            let usage = Usage {
                input_tokens: 1_000,
                cache_read_tokens,
                cache_write_tokens: 3_000,
                output_tokens: 1_000,
            };
            let during = Timestamp::UNIX_EPOCH..=Timestamp::UNIX_EPOCH;
            let cost = cost_usd(&usage, Some(&prices), &during).unwrap();
            assert!((cost - expected).abs() < 1e-12, "{cost} for {usage:?}");
        }
    }

    const BOUNDARY_RECORD: &str = include_str!("../tests/fixtures/boundary_record.jsonl");

    fn lines() -> Vec<Line> {
        BOUNDARY_RECORD
            .lines()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    }

    fn written_totals(lines: &[Line]) -> Totals {
        let Some(Entry::PromptEnded { prompt_totals, .. }) = lines.last().map(|line| &line.entry)
        else {
            panic!("the record ends with its prompt");
        };
        *prompt_totals
    }

    #[test]
    fn a_session_pays_for_a_branch_that_a_rewind_left() {
        let lines: Vec<Line> = include_str!("../tests/fixtures/rewound_record.jsonl")
            .lines()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect();
        // Two replies each for prompts 1 and 2, one for prompt 3 on the branch that was left,
        // and two for prompt 4.
        let (prompt, session) = prompt_and_session_totals(&lines);
        assert_eq!((prompt.turns, session.turns), (2, 7));
        let input_of_every_reply: u64 = lines
            .iter()
            .filter_map(|line| match &line.entry {
                Entry::AssistantMessage { usage, .. } => usage.map(|usage| usage.input_tokens),
                _ => None,
            })
            .sum();
        assert_eq!(session.usage.input_tokens, input_of_every_reply);
    }

    #[test]
    fn a_call_for_notes_counts_its_tokens_and_cost_but_no_turn() {
        let lines: Vec<Line> = include_str!("../tests/fixtures/long_run_record.jsonl")
            .lines()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect();
        let end = lines
            .iter()
            .position(|line| matches!(line.entry, Entry::PromptEnded { .. }))
            .unwrap();
        let (prompt, session) = prompt_and_session_totals(&lines[..end]);
        let written = written_totals(&lines[..=end]);
        assert_eq!((prompt.turns, prompt.usage), (5, written.usage));
        let difference = prompt.cost_usd.unwrap() - written.cost_usd.unwrap();
        assert!(difference.abs() < 1e-12, "{prompt:?}");
        assert_eq!(session.usage, prompt.usage);
    }

    fn helper_record() -> Vec<Line> {
        include_str!("../tests/fixtures/helper_record.jsonl")
            .lines()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    }

    /// Whether two totals are the same, but for how their costs were rounded when written.
    fn assert_same(counted: Totals, written: Totals) {
        assert_eq!(
            (counted.turns, counted.usage),
            (written.turns, written.usage)
        );
        let difference = counted.cost_usd.unwrap() - written.cost_usd.unwrap();
        assert!(difference.abs() < 1e-12, "{counted:?}");
    }

    #[test]
    fn a_helper_counts_its_tokens_and_cost_and_its_turns_only_in_its_own_share() {
        let lines = helper_record();
        for (at, line) in lines.iter().enumerate() {
            let Entry::PromptEnded {
                prompt_totals,
                session_totals,
                helper_totals: Some(share),
                ..
            } = &line.entry
            else {
                continue;
            };
            let (prompt, session) = prompt_and_session_totals(&lines[..at]);
            assert_same(prompt, *prompt_totals);
            assert_same(session, *session_totals);
            assert_same(helper_totals(&lines[..at]).unwrap(), **share);
        }
        assert_eq!(helper_totals(&lines[..5]), None, "no helper has ended");
        assert_eq!(helper_totals(&lines[..30]), None, "the last one was before");
    }

    #[test]
    fn a_helper_with_an_unknown_cost_makes_the_cost_unknown_only_when_a_model_answered_it() {
        let input_tokens = 5;
        for (turns, input_tokens, cost_usd, is_known) in [
            (0, 0, None, true),
            (1, 0, None, false),
            (0, input_tokens, None, false),
            (1, input_tokens, Some(0.25), true),
        ] {
            let usage = Usage {
                input_tokens,
                ..Usage::default()
            };
            let mut cost = RunningCost::default();
            cost.take_in(&Entry::HelperEnded {
                helper: 1,
                outcome: crate::helper_run::HelperOutcome::CutOff,
                used: Totals {
                    turns,
                    usage,
                    cost_usd,
                },
                outside_text: false,
                network: None,
            });
            let expected = is_known.then_some(cost_usd.unwrap_or(0.0));
            assert_eq!(cost.usd(true), expected, "{turns} turns, {usage:?}");
        }
    }

    #[test]
    fn an_answered_call_for_notes_with_no_token_counts_makes_the_cost_unknown() {
        for (failure, is_known) in [
            (None, false),
            (Some(NotesFailure::NoText), false),
            (Some(NotesFailure::Stopped), true),
            (
                Some(NotesFailure::ModelError {
                    failure: ModelFailure::Overloaded,
                }),
                true,
            ),
        ] {
            let mut cost = RunningCost::default();
            cost.take_in(&Entry::NotesWritten {
                model: "example-model-1".to_owned(),
                text: String::new(),
                usage: None,
                cost_usd: None,
                failure: failure.clone(),
                asked_to_keep: None,
            });
            assert_eq!(cost.usd(true).is_some(), is_known, "{failure:?}");
        }
    }

    #[test]
    fn a_title_with_no_token_counts_leaves_the_cost_known() {
        let mut cost = RunningCost::default();
        cost.take_in(&Entry::PartTitled {
            model: "example-model-1".to_owned(),
            through_seq: 9,
            new_part_from: None,
            title: "Mend the dates".to_owned(),
            so_far: String::new(),
            usage: None,
            cost_usd: None,
            failure: None,
        });
        assert_eq!(cost.usd(true), Some(0.0));
    }

    #[test]
    fn a_review_counts_its_tokens_and_cost_but_no_turn() {
        let lines = lines();
        let (prompt, session) = prompt_and_session_totals(&lines[..lines.len() - 1]);
        let written = written_totals(&lines);
        assert_eq!((prompt.turns, prompt.usage), (written.turns, written.usage));
        let difference = prompt.cost_usd.unwrap() - written.cost_usd.unwrap();
        assert!(difference.abs() < 1e-12, "{prompt:?}");
        assert_eq!(session.usage, prompt.usage);
    }

    #[test]
    fn a_review_with_no_cost_makes_the_cost_unknown() {
        let mut lines = lines();
        for line in &mut lines {
            if let Entry::ApprovalReviewed { cost_usd, .. } = &mut line.entry {
                *cost_usd = None;
            }
        }
        let (prompt, session) = prompt_and_session_totals(&lines);
        assert_eq!((prompt.cost_usd, session.cost_usd), (None, None));
        assert_eq!(prompt.usage.input_tokens, 8_800);
    }
}
