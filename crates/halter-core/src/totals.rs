//! What replies cost, and what a prompt and its session have used, counted from the record.

use crate::event::{Entry, Line, Totals};
use crate::model::Usage;
use crate::profile::Prices;

/// What one call cost in US dollars, or none without prices.
pub(crate) fn cost_usd(usage: &Usage, prices: Option<&Prices>) -> Option<f64> {
    let prices = prices?;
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
/// included. The prices are the ones its first line names, and without them the cost is none.
pub fn session_totals(lines: &[Line]) -> Totals {
    let prices = match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) => {
            manifest.profile.price_usd_per_million_tokens.as_ref()
        }
        _ => None,
    };
    prompt_and_session_totals(lines, prices).1
}

/// What the latest prompt and the whole session have used, from every reply, every failed or
/// stopped attempt and every review in `lines`. A review adds tokens and cost but no turn.
///
/// `lines` are the whole record: a branch that a rewind left was paid for too.
///
/// With prices, a prompt with no reply cost 0, and a reply whose tokens were not reported makes
/// the cost unknown from then on. An attempt that failed or was stopped with no tokens reported
/// adds nothing: it may have cost nothing, such as a refused request. Without prices, every cost
/// is none.
pub(crate) fn prompt_and_session_totals(
    lines: &[Line],
    prices: Option<&Prices>,
) -> (Totals, Totals) {
    let empty = Totals {
        turns: 0,
        usage: Usage::default(),
        cost_usd: prices.map(|_| 0.0),
    };
    let mut prompt = empty;
    let mut session = empty;
    for line in lines {
        match &line.entry {
            Entry::PromptStarted { .. } => prompt = empty,
            Entry::AssistantMessage {
                usage, cost_usd, ..
            } => {
                for totals in [&mut prompt, &mut session] {
                    totals.turns = totals.turns.saturating_add(1);
                    match usage {
                        Some(usage) => add(totals, usage, *cost_usd),
                        None => totals.cost_usd = None,
                    }
                }
            }
            Entry::ModelCallFailed {
                usage, cost_usd, ..
            }
            | Entry::ModelCallStopped {
                usage, cost_usd, ..
            } => {
                if let Some(usage) = usage {
                    add(&mut prompt, usage, *cost_usd);
                    add(&mut session, usage, *cost_usd);
                }
            }
            // A review is a model call too, so it counts against the prompt's cost and the cap.
            // Without its cost the total is no longer known.
            Entry::ApprovalReviewed {
                usage, cost_usd, ..
            } => {
                for totals in [&mut prompt, &mut session] {
                    add(totals, usage, *cost_usd);
                    if cost_usd.is_none() {
                        totals.cost_usd = None;
                    }
                }
            }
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
            | Entry::ContextCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::SessionResumed { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::PromptEnded { .. } => {}
        }
    }
    (prompt, session)
}

/// Adds one attempt's tokens and cost.
fn add(totals: &mut Totals, usage: &Usage, cost_usd: Option<f64>) {
    // The counts come from a provider, so a wild one saturates rather than panics.
    let sum = &mut totals.usage;
    sum.input_tokens = sum.input_tokens.saturating_add(usage.input_tokens);
    sum.cache_read_tokens = sum
        .cache_read_tokens
        .saturating_add(usage.cache_read_tokens);
    sum.cache_write_tokens = sum
        .cache_write_tokens
        .saturating_add(usage.cache_write_tokens);
    sum.output_tokens = sum.output_tokens.saturating_add(usage.output_tokens);
    if let (Some(total), Some(cost)) = (&mut totals.cost_usd, cost_usd) {
        *total += cost;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Totals;

    const BOUNDARY_RECORD: &str = include_str!("../tests/fixtures/boundary_record.jsonl");

    fn lines() -> Vec<Line> {
        BOUNDARY_RECORD
            .lines()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    }

    fn prices() -> Prices {
        Prices {
            input: 0.4,
            output: 2.0,
            cache_read: 0.04,
            cache_write: 0.5,
        }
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
        let (prompt, session) = prompt_and_session_totals(&lines, None);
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
    fn a_review_counts_its_tokens_and_cost_but_no_turn() {
        let lines = lines();
        let (prompt, session) =
            prompt_and_session_totals(&lines[..lines.len() - 1], Some(&prices()));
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
        let (prompt, session) = prompt_and_session_totals(&lines, Some(&prices()));
        assert_eq!((prompt.cost_usd, session.cost_usd), (None, None));
        assert_eq!(prompt.usage.input_tokens, 8_800);
    }
}
