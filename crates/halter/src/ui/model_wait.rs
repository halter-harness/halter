//! The wait for a model that can't be reached, as the status line tells of it.

use halter_core::duration_words::duration;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::text_log::shown;
use crate::ui::item_lines::{display_width, plain};
use crate::ui::key_names::KeyNames;

/// A wait between two tries of a model call, once its first five have failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelWait {
    /// The provider or the server the model is reached at.
    pub(crate) server: String,
    /// When the first try failed.
    pub(crate) since: Timestamp,
    /// When Halter tries next.
    pub(crate) next_try_at: Timestamp,
}

impl ModelWait {
    /// What the status line says at `now`, as much of it as fits in `width` columns.
    pub(crate) fn words(
        &self,
        now: Timestamp,
        time_zone: &TimeZone,
        keys: &KeyNames,
        width: usize,
    ) -> String {
        let since = self.since.to_zoned_datetime(time_zone.clone());
        let is_today = since.date() == now.to_zoned_datetime(time_zone.clone()).date();
        let since = since.strftime(if is_today { "%H:%M" } else { "%-d %b %H:%M" });
        let left = self.next_try_at.duration_since(now).as_millis();
        // Rounded up, so the last second before the try is not told of as none.
        let seconds = u64::try_from(left).unwrap_or_default().div_ceil(1_000);
        let next = match seconds {
            0 => "trying again now".to_owned(),
            seconds => format!("next try in {}", duration(seconds)),
        };
        let server = plain(&shown(&self.server));
        let short = format!("Waiting since {since}, {next}");
        let whole = format!("Waiting for {server} since {since}, {next}");
        let with_the_way_out = format!("{whole}. {} {} stops it.", keys.escape, keys.escape);
        [with_the_way_out, whole]
            .into_iter()
            .find(|words| display_width(words) <= width)
            .unwrap_or(short)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::key_names::MAC;

    fn words(now: &str, width: usize) -> String {
        let wait = ModelWait {
            server: "DeepSeek".to_owned(),
            since: "2026-12-24T02:14:09Z".parse().unwrap(),
            next_try_at: "2026-12-24T02:31:00Z".parse().unwrap(),
        };
        wait.words(now.parse().unwrap(), &TimeZone::UTC, &MAC, width)
    }

    #[test]
    fn as_much_is_said_as_fits() {
        let now = "2026-12-24T02:28:00Z";
        for (width, said) in [
            (
                76,
                "Waiting for DeepSeek since 02:14, next try in 3m. esc esc stops it.",
            ),
            (66, "Waiting for DeepSeek since 02:14, next try in 3m"),
            (48, "Waiting for DeepSeek since 02:14, next try in 3m"),
            (47, "Waiting since 02:14, next try in 3m"),
        ] {
            assert_eq!(words(now, width), said, "in {width} columns");
        }
    }

    #[test]
    fn the_time_to_the_next_try_runs_out_and_is_never_told_as_none() {
        for (now, next) in [
            ("2026-12-24T02:30:59.500Z", "next try in 1s"),
            ("2026-12-24T02:31:00Z", "trying again now"),
            // After a night in which the machine slept.
            ("2026-12-24T09:00:00Z", "trying again now"),
        ] {
            assert!(words(now, 48).ends_with(next), "{}", words(now, 48));
        }
        assert_eq!(
            words("2026-12-25T00:10:00Z", 40),
            "Waiting since 24 Dec 02:14, trying again now"
        );
    }
}
