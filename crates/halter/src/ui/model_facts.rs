//! What the screen says about the model that a session goes by.

use halter_core::profile::{Prices, Profile};
use halter_models::{CacheLife, cache_life};
use jiff::Timestamp;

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
    /// How long the provider keeps a cache that no call uses, or none when it states no fixed time.
    pub(crate) cache_life: Option<CacheLife>,
}

impl ModelFacts {
    /// What `profile` says of its model.
    pub(crate) fn of(profile: &Profile) -> ModelFacts {
        ModelFacts {
            id: profile.model.id.clone(),
            window_known: profile.model.window_tokens.is_some(),
            prices: profile.price_usd_per_million_tokens.clone(),
            reads_pictures: profile.model.reads_pictures,
            cache_life: cache_life(&profile.model),
        }
    }
}

/// What a million tokens cost more in US dollars when a call made `now` reads a conversation of
/// `tokens` without the cache.
pub(crate) fn price_of_a_cache_miss(prices: &Prices, tokens: u64, now: Timestamp) -> f64 {
    let prices = prices.for_a_call(tokens, &(now..=now));
    // A provider that has no price of its own for writing to the cache takes the input's.
    prices.input.max(prices.cache_write) - prices.cache_read
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use halter_core::changed_profile::profile_now;
    use halter_core::peak_hours::{Day, PeakHours, TimeOfDay};
    use halter_core::profile::LongPromptPrices;
    use halter_core::session::Event;
    use jiff::SignedDuration;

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
            Some(CacheLife::Exactly(Duration::from_mins(5)))
        );
    }

    /// A Thursday.
    const OFF_PEAK: Timestamp = Timestamp::UNIX_EPOCH;

    #[test]
    fn a_cache_miss_costs_what_it_adds_to_a_read_from_the_cache() {
        let prices = |cache_write| Prices {
            input: 3.0,
            output: 15.0,
            cache_read: 0.5,
            cache_write,
            long_prompts: Vec::new(),
            peak_hours: Vec::new(),
        };
        for (cache_write, more) in [(3.75, 3.25), (0.0, 2.5)] {
            let missed = price_of_a_cache_miss(&prices(cache_write), 1_000, OFF_PEAK);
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
        prices.peak_hours.push(PeakHours {
            days: vec![Day::Fri],
            from: TimeOfDay::START,
            to: TimeOfDay::END,
            factor: 2.0,
        });
        let a_day_later = OFF_PEAK + SignedDuration::from_hours(24);
        for (tokens, now, more) in [
            (1_000, OFF_PEAK, 3.25),
            (1_001, OFF_PEAK, 6.5),
            (1_001, a_day_later, 13.0),
        ] {
            let missed = price_of_a_cache_miss(&prices, tokens, now);
            assert!((missed - more).abs() < 1e-9, "{missed} for {tokens}");
        }
    }
}
