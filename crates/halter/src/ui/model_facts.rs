//! What the screen says about the model that a session goes by.

use halter_core::profile::{Prices, Profile};

/// What the screen needs to know of a model, taken from its profile.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelFacts {
    /// The model's id.
    pub(crate) id: String,
    /// Whether the profile names the model's window, so the context share can be shown.
    pub(crate) window_known: bool,
    /// What the profile says the model costs, without which the session's cost can't be shown.
    pub(crate) prices: Option<Prices>,
    /// Whether the model reads pictures, or none when nobody said.
    pub(crate) reads_pictures: Option<bool>,
}

impl ModelFacts {
    /// What `profile` says of its model.
    pub(crate) fn of(profile: &Profile) -> ModelFacts {
        ModelFacts {
            id: profile.model.id.clone(),
            window_known: profile.model.window_tokens.is_some(),
            prices: profile.price_usd_per_million_tokens.clone(),
            reads_pictures: profile.model.reads_pictures,
        }
    }
}

/// What a million tokens cost more in US dollars when a call reads a conversation of `tokens`
/// without the cache.
pub(crate) fn price_of_a_cache_miss(prices: &Prices, tokens: u64) -> f64 {
    let prices = prices.for_a_prompt_of(tokens);
    // A provider that has no price of its own for writing to the cache takes the input's.
    prices.input.max(prices.cache_write) - prices.cache_read
}

#[cfg(test)]
mod tests {
    use halter_core::profile::LongPromptPrices;

    use super::*;

    #[test]
    fn a_cache_miss_costs_what_it_adds_to_a_read_from_the_cache() {
        let prices = |cache_write| Prices {
            input: 3.0,
            output: 15.0,
            cache_read: 0.5,
            cache_write,
            long_prompts: Vec::new(),
        };
        for (cache_write, more) in [(3.75, 3.25), (0.0, 2.5)] {
            let missed = price_of_a_cache_miss(&prices(cache_write), 1_000);
            assert!((missed - more).abs() < 1e-9, "{missed}");
        }
        let mut prices = prices(3.75);
        prices.long_prompts.push(LongPromptPrices {
            over_tokens: 1_000,
            input: 6.0,
            output: 22.5,
            cache_read: 1.0,
            cache_write: 7.5,
        });
        for (tokens, more) in [(1_000, 3.25), (1_001, 6.5)] {
            let missed = price_of_a_cache_miss(&prices, tokens);
            assert!((missed - more).abs() < 1e-9, "{missed} for {tokens}");
        }
    }
}
