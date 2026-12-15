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

/// What the latest prompt and the whole session have used, from every reply in `lines`.
///
/// With prices, a prompt with no reply cost 0. Without them, every cost is none.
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
        if let Entry::PromptStarted { .. } = line.entry {
            prompt = empty;
        }
        if let Entry::AssistantMessage {
            usage, cost_usd, ..
        } = &line.entry
        {
            add(&mut prompt, usage, *cost_usd);
            add(&mut session, usage, *cost_usd);
        }
    }
    (prompt, session)
}

fn add(totals: &mut Totals, usage: &Usage, cost_usd: Option<f64>) {
    // The counts come from a provider, so a wild one saturates rather than panics.
    totals.turns = totals.turns.saturating_add(1);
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
