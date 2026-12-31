//! The hours of the week in which a provider charges more for its models.

use std::ops::RangeInclusive;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most days of a call that are looked at. By then every day of the week had its turn.
const DAYS_LOOKED_AT: usize = 8;

/// A stretch of some days of the week in which every price is a number of times higher.
///
/// Days and times are in UTC, whatever the clock of the machine shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PeakHours {
    /// The days that have it.
    pub days: Vec<Day>,
    /// When it starts.
    pub from: TimeOfDay,
    /// When it is over. The usual prices count again from this minute on.
    pub to: TimeOfDay,
    /// What each price is multiplied by, 1 or more.
    pub factor: f64,
}

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Day {
    /// Monday.
    Mon,
    /// Tuesday.
    Tue,
    /// Wednesday.
    Wed,
    /// Thursday.
    Thu,
    /// Friday.
    Fri,
    /// Saturday.
    Sat,
    /// Sunday.
    Sun,
}

impl Day {
    /// Every day, in the order of the week.
    pub const ALL: [Day; 7] = [
        Day::Mon,
        Day::Tue,
        Day::Wed,
        Day::Thu,
        Day::Fri,
        Day::Sat,
        Day::Sun,
    ];
}

impl From<jiff::civil::Weekday> for Day {
    fn from(day: jiff::civil::Weekday) -> Day {
        match day {
            jiff::civil::Weekday::Monday => Day::Mon,
            jiff::civil::Weekday::Tuesday => Day::Tue,
            jiff::civil::Weekday::Wednesday => Day::Wed,
            jiff::civil::Weekday::Thursday => Day::Thu,
            jiff::civil::Weekday::Friday => Day::Fri,
            jiff::civil::Weekday::Saturday => Day::Sat,
            jiff::civil::Weekday::Sunday => Day::Sun,
        }
    }
}

/// A time of the day to the minute, written as `HH:MM`, from `00:00` to `24:00`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(try_from = "String", into = "String")]
#[schemars(with = "String")]
pub struct TimeOfDay {
    minutes: u16,
}

impl TimeOfDay {
    /// The start of a day.
    pub const START: TimeOfDay = TimeOfDay { minutes: 0 };
    /// The end of a day.
    pub const END: TimeOfDay = TimeOfDay { minutes: 24 * 60 };

    fn since_midnight(self) -> SignedDuration {
        SignedDuration::from_mins(self.minutes.into())
    }
}

impl TryFrom<String> for TimeOfDay {
    type Error = &'static str;

    fn try_from(text: String) -> Result<TimeOfDay, &'static str> {
        const WRONG: &str = "a time of the day is written as HH:MM, from 00:00 to 24:00";
        let two_digits = |part: &str| {
            let is_number = part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit());
            is_number.then(|| part.parse::<u16>().ok()).flatten()
        };
        let (hours, minutes) = text.split_once(':').ok_or(WRONG)?;
        let hours = two_digits(hours).ok_or(WRONG)?;
        let minutes = two_digits(minutes).filter(|it| *it < 60).ok_or(WRONG)?;
        let time = TimeOfDay {
            minutes: hours * 60 + minutes,
        };
        (time <= TimeOfDay::END).then_some(time).ok_or(WRONG)
    }
}

impl From<TimeOfDay> for String {
    fn from(time: TimeOfDay) -> String {
        time.to_string()
    }
}

impl std::fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}:{:02}", self.minutes / 60, self.minutes % 60)
    }
}

impl PeakHours {
    /// Whether any moment of a call that lasted `during` lies in these hours.
    fn touch(&self, during: &RangeInclusive<Timestamp>) -> bool {
        // A clock can be set back during a call.
        let (start, end) = (*during.start(), *during.end());
        let (start, end) = (start.min(end), start.max(end));
        let first = start.to_zoned_datetime(TimeZone::UTC).date();
        first
            .series(jiff::Span::new().days(1))
            .take(DAYS_LOOKED_AT)
            .any(|date| {
                let Ok(midnight) = date.to_zoned_datetime(TimeZone::UTC) else {
                    return false;
                };
                let at =
                    |time: TimeOfDay| midnight.timestamp().saturating_add(time.since_midnight());
                self.days.contains(&date.weekday().into())
                    && at(self.from).is_ok_and(|from| from <= end)
                    && at(self.to).is_ok_and(|to| start < to)
            })
    }
}

/// What the usual prices are multiplied by for a call that lasted `during`, given all peak hours of
/// its model.
///
/// A provider may go by when a request comes in or by when it is answered, and doesn't say which. So
/// a call that is only partly in peak hours counts as in them, at the highest factor of those it was
/// in, and its cost is never too low.
pub(crate) fn factor_during(peaks: &[PeakHours], during: &RangeInclusive<Timestamp>) -> f64 {
    let touched = peaks.iter().filter(|peak| peak.touch(during));
    touched.map(|peak| peak.factor).fold(1.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> TimeOfDay {
        text.to_owned().try_into().unwrap()
    }

    fn peak(days: &[Day], from: &str, to: &str, factor: f64) -> PeakHours {
        PeakHours {
            days: days.to_vec(),
            from: time(from),
            to: time(to),
            factor,
        }
    }

    #[test]
    fn a_call_that_is_partly_in_peak_hours_counts_as_in_them() {
        let peaks = [
            peak(&[Day::Mon, Day::Tue], "01:00", "04:00", 2.0),
            peak(&[Day::Mon], "06:00", "10:00", 2.0),
            peak(&[Day::Mon], "08:00", "09:00", 3.0),
            peak(&[Day::Sun], "23:00", "24:00", 5.0),
        ];
        // 11 January 2027 is a Monday.
        for (start, end, factor) in [
            ("2027-01-11T00:30:00Z", "2027-01-11T00:59:59.999Z", 1.0),
            ("2027-01-11T00:59:00Z", "2027-01-11T01:00:00Z", 2.0),
            ("2027-01-11T02:00:00Z", "2027-01-11T02:01:00Z", 2.0),
            ("2027-01-11T03:59:59Z", "2027-01-11T04:01:00Z", 2.0),
            ("2027-01-11T04:00:00Z", "2027-01-11T05:59:00Z", 1.0),
            ("2027-01-11T05:00:00Z", "2027-01-11T11:00:00Z", 3.0),
            ("2027-01-11T23:00:00Z", "2027-01-12T01:30:00Z", 2.0),
            ("2027-01-12T07:00:00Z", "2027-01-12T07:01:00Z", 1.0),
            ("2027-01-13T02:00:00Z", "2027-01-13T02:01:00Z", 1.0),
            ("2027-01-10T23:59:59Z", "2027-01-10T23:59:59Z", 5.0),
            ("2027-01-11T00:00:00Z", "2027-01-11T00:00:00Z", 1.0),
            // The clock was set back during the call.
            ("2027-01-11T04:00:01Z", "2027-01-11T03:59:59Z", 2.0),
            // A machine that slept for days.
            ("2027-01-12T05:00:00Z", "2027-01-17T23:30:00Z", 5.0),
        ] {
            let during = start.parse().unwrap()..=end.parse().unwrap();
            let found = factor_during(&peaks, &during);
            assert!(
                (found - factor).abs() < 1e-12,
                "{found} for {start} to {end}"
            );
        }
    }

    #[test]
    fn a_time_of_the_day_is_two_digits_each_up_to_the_end_of_the_day() {
        for text in ["00:00", "01:30", "23:59", "24:00"] {
            assert_eq!(time(text).to_string(), text);
        }
        for text in [
            "24:01", "1:00", "01:60", "01:0", "+1:00", "01", "", "01:00:00",
        ] {
            assert!(TimeOfDay::try_from(text.to_owned()).is_err(), "{text}");
        }
    }
}
