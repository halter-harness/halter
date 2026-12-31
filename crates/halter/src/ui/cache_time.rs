//! How long the model's prompt cache still lasts, as the status line and the status page say it.

use std::time::Duration;

use halter_core::duration_words::duration;
use halter_core::meter::CacheUse;
use halter_models::CacheLife;
use jiff::Timestamp;

use crate::ui::item_lines::{cost_of, dollars, token_count};

/// The last stretch of a cache's time, which is told in seconds and stands out.
const LAST_STRETCH_SECONDS: u64 = 60;

/// What is known of a cache that no model call is using.
///
/// Two moments with the same words on the screen are equal, so the screen can tell from it when to
/// draw again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CacheTime {
    /// The cache lasts this many seconds more. They are whole minutes until the last one, so that
    /// the screen changes once a minute and never promises too much.
    Left { seconds: u64, may_last_longer: bool },
    /// The provider has dropped the cache.
    Expired,
    /// The time the provider promises is over, and it may keep the cache longer.
    MayHaveExpired,
}

impl CacheTime {
    /// What is left at `now` of a cache with this `life` that a request `used` last.
    pub(crate) fn at(now: Timestamp, used: CacheUse, life: CacheLife) -> CacheTime {
        let (lasts, may_last_longer) = match life {
            CacheLife::Exactly(lasts) => (lasts, false),
            CacheLife::AtLeast(lasts) => (lasts, true),
        };
        // A clock set back since the request counts as no time gone by.
        let unused = Duration::try_from(now.duration_since(used.started)).unwrap_or_default();
        let left = lasts.saturating_sub(unused);
        if left.is_zero() {
            return if may_last_longer {
                CacheTime::MayHaveExpired
            } else {
                CacheTime::Expired
            };
        }
        // Rounded up, so the last second shows as one and not as none.
        let seconds = left.as_secs() + u64::from(left.subsec_nanos() > 0);
        CacheTime::Left {
            seconds: if seconds > LAST_STRETCH_SECONDS {
                left.as_secs() / 60 * 60
            } else {
                seconds
            },
            may_last_longer,
        }
    }

    /// The words that follow `cache` in the status line, such as `4m left`.
    pub(crate) fn words(self) -> String {
        match self {
            CacheTime::Left { seconds, .. } => format!("{} left", duration(seconds)),
            CacheTime::Expired => "expired".to_owned(),
            CacheTime::MayHaveExpired => "may be gone".to_owned(),
        }
    }

    /// Whether there is still time, but little.
    pub(crate) fn is_running_out(self) -> bool {
        matches!(self, CacheTime::Left { seconds, .. } if seconds < LAST_STRETCH_SECONDS)
    }

    /// What the status page says of the cache's time, and of what a model call costs once the
    /// `tokens` of the last request are out of the cache. Each million of them costs
    /// `price_of_a_miss` more then, when that is known. It is told as a limit, because a profile holds
    /// the highest price of a model whose prices depend on the size of the request.
    pub(crate) fn sentences(self, tokens: u64, price_of_a_miss: Option<f64>) -> String {
        let count = token_count(tokens);
        // A list without a price for cache reads gives the input's, which is no saving to tell of.
        let without_it = match price_of_a_miss.filter(|price| *price > 0.0) {
            Some(price) => format!(
                "costs up to {} more, because it reads {count} input tokens without the cache",
                dollars(cost_of(tokens, price))
            ),
            None => format!("reads {count} input tokens without the cache"),
        };
        match self {
            CacheTime::Left {
                seconds,
                may_last_longer,
            } => {
                let left = duration(seconds);
                let (expires, late) = if may_last_longer {
                    (
                        format!("The cache lasts at least {left} more."),
                        "One after it has expired",
                    )
                } else {
                    (format!("The cache expires in {left}."), "One after that")
                };
                format!("{expires} A model call before then renews it. {late} {without_it}.")
            }
            CacheTime::Expired => {
                format!("The cache has expired. The next model call {without_it}.")
            }
            CacheTime::MayHaveExpired => {
                format!("The cache may have expired. If it has, the next model call {without_it}.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIVE_MINUTES: CacheLife = CacheLife::Exactly(Duration::from_secs(300));
    const AT_LEAST_HALF_AN_HOUR: CacheLife = CacheLife::AtLeast(Duration::from_secs(1_800));

    /// What is left `millis` after the request began.
    fn after(millis: i64, life: CacheLife) -> CacheTime {
        let used = CacheUse {
            started: Timestamp::UNIX_EPOCH,
            request_tokens: 84_200,
        };
        let now = Timestamp::from_millisecond(millis).expect("the time is valid");
        CacheTime::at(now, used, life)
    }

    #[test]
    fn the_time_left_counts_down_by_minutes_and_then_by_seconds() {
        for (millis, words, is_running_out) in [
            (0, "5m left", false),
            (1, "4m left", false),
            (60_000, "4m left", false),
            (60_001, "3m left", false),
            (239_000, "1m left", false),
            (240_000, "1m left", false),
            (240_999, "1m left", false),
            (241_000, "59s left", true),
            (299_999, "1s left", true),
            (300_000, "expired", false),
        ] {
            let time = after(millis, FIVE_MINUTES);
            assert_eq!(time.words(), words, "{millis}");
            assert_eq!(time.is_running_out(), is_running_out, "{millis}");
        }
    }

    #[test]
    fn a_cache_that_can_outlast_its_time_only_may_have_expired() {
        let time = |millis| after(millis, AT_LEAST_HALF_AN_HOUR).words();
        assert_eq!(time(1_799_000), "1s left");
        assert_eq!(time(1_800_000), "may be gone");
    }

    #[test]
    fn a_clock_set_back_leaves_the_whole_time() {
        assert_eq!(after(-90_000, FIVE_MINUTES).words(), "5m left");
    }

    #[test]
    fn the_page_says_what_a_call_costs_without_the_cache() {
        let says = |millis, life, price| after(millis, life).sentences(84_200, price);
        assert_eq!(
            says(30_000, FIVE_MINUTES, Some(2.5)),
            "The cache expires in 4m. A model call before then renews it. One after that costs \
             up to $0.2105 more, because it reads 84.2K input tokens without the cache."
        );
        assert_eq!(
            says(30_000, AT_LEAST_HALF_AN_HOUR, None),
            "The cache lasts at least 29m more. A model call before then renews it. One after it \
             has expired reads 84.2K input tokens without the cache."
        );
        assert_eq!(
            says(300_000, FIVE_MINUTES, Some(0.0)),
            "The cache has expired. The next model call reads 84.2K input tokens without the \
             cache."
        );
        assert_eq!(
            says(1_800_000, AT_LEAST_HALF_AN_HOUR, None),
            "The cache may have expired. If it has, the next model call reads 84.2K input tokens \
             without the cache."
        );
    }
}
