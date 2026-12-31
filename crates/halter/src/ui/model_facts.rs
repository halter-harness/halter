//! What the screen says about the model that a session goes by.

use halter_core::profile::{Prices, Profile};
use halter_models::{CacheLife, cache_life};

/// What the screen needs to know of a model, taken from its profile.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelFacts {
    /// The model's id.
    pub(crate) id: String,
    /// Whether the profile names the model's window, so the context share can be shown.
    pub(crate) window_known: bool,
    /// Whether the profile has prices, so the session's cost can be shown.
    pub(crate) prices_known: bool,
    /// Whether the model reads pictures, or none when nobody said.
    pub(crate) reads_pictures: Option<bool>,
    /// What a million tokens of the conversation cost more in US dollars when a call reads them
    /// without the cache, or none without prices.
    pub(crate) price_of_a_cache_miss: Option<f64>,
    /// How long the provider keeps a cache that no call uses, or none when it states no fixed time.
    pub(crate) cache_life: Option<CacheLife>,
}

impl ModelFacts {
    /// What `profile` says of its model.
    pub(crate) fn of(profile: &Profile) -> ModelFacts {
        let prices = profile.price_usd_per_million_tokens;
        ModelFacts {
            id: profile.model.id.clone(),
            window_known: profile.model.window_tokens.is_some(),
            prices_known: prices.is_some(),
            reads_pictures: profile.model.reads_pictures,
            price_of_a_cache_miss: prices.map(price_of_a_cache_miss),
            cache_life: cache_life(&profile.model),
        }
    }
}

/// What a million tokens cost more that are read anew and not from the cache.
fn price_of_a_cache_miss(prices: Prices) -> f64 {
    // A provider that has no price of its own for writing to the cache takes the input's.
    prices.input.max(prices.cache_write) - prices.cache_read
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use halter_core::changed_profile::profile_now;
    use halter_core::session::Event;

    use super::*;
    use crate::ui::sample::session_started;

    #[test]
    fn the_time_a_cache_lasts_comes_from_the_models_address() {
        let Event::Recorded(first) = session_started() else {
            unreachable!("the session starts with a line");
        };
        let mut profile = profile_now(&[first]).expect("line 0 has a profile").clone();
        assert_eq!(ModelFacts::of(&profile).cache_life, None);

        profile.model.base_url = Some("https://api.anthropic.com".to_owned());
        assert_eq!(
            ModelFacts::of(&profile).cache_life,
            Some(CacheLife::Exactly(Duration::from_secs(300)))
        );
    }

    #[test]
    fn a_cache_miss_costs_what_it_adds_to_a_read_from_the_cache() {
        let prices = |cache_write| Prices {
            input: 3.0,
            output: 15.0,
            cache_read: 0.5,
            cache_write,
        };
        for (cache_write, more) in [(3.75, 3.25), (0.0, 2.5)] {
            let missed = price_of_a_cache_miss(prices(cache_write));
            assert!((missed - more).abs() < 1e-9, "{missed}");
        }
    }
}
