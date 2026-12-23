//! How an extension stands to the user's earlier yes, for the page that asks for a new one.

use halter_core::pins::{Pin, PinChange, PinnedPart};
use jiff::Timestamp;
use jiff::tz::TimeZone;

/// How an extension stands to what the user said before.
#[derive(Debug)]
pub(crate) enum Standing {
    /// The user has not said yes to it.
    New,
    /// The user said yes to it on `day`, and `changes` were made to its settings and files since.
    Approved { day: String, changes: Vec<String> },
}

impl Standing {
    /// How an extension that is now as `now` stands to the yes to `approved` given `at` that moment.
    pub(crate) fn since(at: Timestamp, approved: &Pin, now: &Pin) -> Standing {
        let changes = now.changes_since(approved);
        Standing::Approved {
            day: day(at, &TimeZone::system()),
            changes: changes
                .iter()
                .map(|change| change_words(change, approved, now))
                .collect(),
        }
    }
}

/// A day such as `20 Dec 2026`, in the user's time zone.
pub(crate) fn day(at: Timestamp, time_zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(time_zone.clone());
    at.strftime("%-d %b %Y").to_string()
}

/// What changed, with both values when it is a setting.
fn change_words(change: &PinChange, before: &Pin, now: &Pin) -> String {
    let value = |pin: &Pin| match pin.settings.get(&change.name) {
        Some(value) => value.to_string(),
        None => "nothing".to_owned(),
    };
    match change.part {
        PinnedPart::Setting => {
            format!("{change} from {} to {}", value(before), value(now))
        }
        PinnedPart::File | PinnedPart::Tool => change.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_the_one_where_the_user_is() {
        let at: Timestamp = "2026-12-03T23:30:00Z".parse().unwrap();
        assert_eq!(day(at, &TimeZone::UTC), "3 Dec 2026");
        let further_east = TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(day(at, &further_east), "4 Dec 2026");
    }
}
