//! Places the rows of a chart from left to right and names some of the places.

use std::borrow::Cow;

use jiff::civil::{DateTime, Time};
use jiff::fmt::temporal::Pieces;
use jiff::tz::Offset;
use jiff::{SignedDuration, ToSpan};

use crate::csv_table::number;
use crate::scale::Scale;

/// The most places that have a name under them.
const MOST_NAMES: usize = 8;

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// Where the rows of a chart stand from left to right.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct XAxis {
    /// The rows in the order they are drawn, each with its place from 0 to 1.
    pub(crate) rows: Vec<(usize, f64)>,
    /// The names under the chart, each with its place from 0 to 1.
    pub(crate) names: Vec<(f64, String)>,
}

impl XAxis {
    /// The axis for lines over `cells`, which has at least one. Times and numbers stand where they
    /// belong, whatever their order, and anything else one after the other.
    pub(crate) fn for_lines(cells: &[Cow<'_, str>]) -> XAxis {
        if let Some(times) = times_in(cells) {
            return XAxis::over_times(&times);
        }
        if let Some(numbers) = all_of(cells, number) {
            return XAxis::over_numbers(&numbers);
        }
        XAxis::in_slots(cells)
    }

    /// The axis for bars over `cells`: one slot for each, in their order.
    pub(crate) fn in_slots(cells: &[Cow<'_, str>]) -> XAxis {
        let place = |row: usize| (as_float(row) + 0.5) / as_float(cells.len());
        let every = cells.len().div_ceil(MOST_NAMES).max(1);
        let times = times_in(cells);
        let form = times.as_deref().and_then(short_form);
        let name = |row: usize| match (&times, form) {
            (Some(times), Some(form)) => times[row].strftime(form).to_string(),
            _ => cells[row].to_string(),
        };
        XAxis {
            rows: (0..cells.len()).map(|row| (row, place(row))).collect(),
            names: (0..cells.len())
                .step_by(every)
                .map(|row| (place(row), name(row)))
                .collect(),
        }
    }

    fn over_numbers(numbers: &[f64]) -> XAxis {
        let low = numbers.iter().copied().fold(f64::INFINITY, f64::min);
        let high = numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let scale = if numbers.iter().all(|number| number.fract() == 0.0) {
            Scale::over_whole(low, high)
        } else {
            Scale::over(low, high)
        };
        XAxis {
            rows: in_order(numbers.iter().map(|number| scale.share(*number))),
            names: scale
                .marks()
                .into_iter()
                .map(|mark| (scale.share(mark), scale.words_without_commas(mark)))
                .collect(),
        }
    }

    fn over_times(times: &[DateTime]) -> XAxis {
        let first = times.iter().min().copied().unwrap_or_default();
        let last = times.iter().max().copied().unwrap_or_default();
        let whole = last.duration_since(first).as_secs_f64();
        let share = |time: DateTime| {
            if whole > 0.0 {
                time.duration_since(first).as_secs_f64() / whole
            } else {
                0.5
            }
        };
        XAxis {
            rows: in_order(times.iter().map(|time| share(*time))),
            names: named_times(first, last)
                .into_iter()
                .map(|(time, name)| (share(time), name))
                .collect(),
        }
    }
}

/// The value of each of `cells`, when all of them have one.
fn all_of<T>(cells: &[Cow<'_, str>], read: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    cells.iter().map(|cell| read(cell)).collect()
}

/// Each place with the row it is of, from left to right.
fn in_order(places: impl Iterator<Item = f64>) -> Vec<(usize, f64)> {
    let mut rows: Vec<(usize, f64)> = places.enumerate().collect();
    rows.sort_by(|(_, one), (_, other)| one.total_cmp(other));
    rows
}

/// The time in each of `cells`, when all of them have one, by the clock that the first one with an
/// offset such as `+02:00` was read from.
fn times_in(cells: &[Cow<'_, str>]) -> Option<Vec<DateTime>> {
    let times = all_of(cells, time)?;
    let home = times.iter().find_map(|(_, offset)| *offset);
    let on_one_clock = |(time, offset): (DateTime, Option<Offset>)| match (offset, home) {
        (Some(offset), Some(home)) => Some(home.to_datetime(offset.to_timestamp(time).ok()?)),
        _ => Some(time),
    };
    times.into_iter().map(on_one_clock).collect()
}

/// The time in `cell`, when it is a date such as `2026-12-06` with or without a time after it, and
/// the offset that comes last.
fn time(cell: &str) -> Option<(DateTime, Option<Offset>)> {
    if cell.get(4..5) != Some("-") || cell.get(7..8) != Some("-") {
        return None;
    }
    let pieces = Pieces::parse(cell).ok()?;
    let time = pieces.time().unwrap_or(Time::midnight());
    Some((pieces.date().to_datetime(time), pieces.to_numeric_offset()))
}

/// A short way to write `times` that still tells them apart, when there is one.
fn short_form(times: &[DateTime]) -> Option<&'static str> {
    let first = times.first()?;
    let all = |holds: &dyn Fn(&DateTime) -> bool| times.iter().all(holds);
    if all(&|time| time.time() == Time::midnight()) {
        if times.len() > 1 && all(&|time| time.day() == 1) {
            return Some("%b %Y");
        }
        return all(&|time| time.year() == first.year()).then_some("%b %-d");
    }
    if all(&|time| {
        time.date() == first.date() && (time.second(), time.subsec_nanosecond()) == (0, 0)
    }) {
        return Some("%H:%M");
    }
    None
}

/// Some round times from `first` to `last`, with how each is written.
fn named_times(first: DateTime, last: DateTime) -> Vec<(DateTime, String)> {
    if first == last {
        let is_a_day = first.time() == Time::midnight();
        let form = if is_a_day { "%b %-d" } else { "%b %-d %H:%M" };
        return vec![(first, first.strftime(form).to_string())];
    }
    let seconds = last.duration_since(first).as_secs();
    let fits = |step: i64| seconds / step < i64::try_from(MOST_NAMES).unwrap_or(i64::MAX);
    let short_steps = [
        1,
        5,
        15,
        30,
        MINUTE,
        5 * MINUTE,
        15 * MINUTE,
        30 * MINUTE,
        HOUR,
        3 * HOUR,
        6 * HOUR,
    ];
    let midnight = first.date().to_datetime(Time::midnight());
    let (start, step, form) = if let Some(step) = short_steps.into_iter().find(|step| fits(*step)) {
        let form = if step < MINUTE { "%H:%M:%S" } else { "%H:%M" };
        (midnight, step, form)
    } else {
        let days = [1, 2, 7, 14, 30].into_iter().find(|days| fits(days * DAY));
        match days {
            Some(days) => (midnight, days * DAY, "%b %-d"),
            None => return named_months(first, last),
        }
    };
    // Counted from midnight, so that the times are round.
    let passed = first.duration_since(start).as_secs();
    let mut at = passed.div_euclid(step) * step;
    let mut times = Vec::new();
    while let Ok(time) = start.checked_add(SignedDuration::from_secs(at))
        && time <= last
    {
        if time >= first {
            times.push((time, time.strftime(form).to_string()));
        }
        at += step;
    }
    times
}

/// The starts of some months or years from `first` to `last`, with how each is written.
fn named_months(first: DateTime, last: DateTime) -> Vec<(DateTime, String)> {
    let months_of = |time: DateTime| i32::from(time.year()) * 12 + i32::from(time.month());
    let whole = months_of(last) - months_of(first);
    let step = [1, 3, 6, 12, 24, 60, 120, 240, 600, 1200, 2400, 6000, 12000]
        .into_iter()
        .find(|step| whole / step < i32::try_from(MOST_NAMES).unwrap_or(i32::MAX))
        .unwrap_or(24000);
    let form = if step < 12 { "%b %Y" } else { "%Y" };
    let january = first.date().first_of_year().to_datetime(Time::midnight());
    let mut times = Vec::new();
    let mut months = 0;
    while let Ok(time) = january.checked_add(months.months())
        && time <= last
    {
        if time >= first {
            times.push((time, time.strftime(form).to_string()));
        }
        months += step;
    }
    times
}

/// `count` as a number of pixels or of places.
pub(crate) fn as_float(count: usize) -> f64 {
    // A page has far fewer rows than the 4 billion that fit.
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(cells: &[&str]) -> XAxis {
        let cells: Vec<Cow<'_, str>> = cells.iter().map(|cell| Cow::Borrowed(*cell)).collect();
        XAxis::for_lines(&cells)
    }

    fn names(cells: &[&str]) -> String {
        let axis = axis(cells);
        let names: Vec<_> = axis.names.into_iter().map(|(_, name)| name).collect();
        names.join(", ")
    }

    #[test]
    fn times_stand_where_they_belong_whatever_their_order() {
        let axis = axis(&["2026-12-05", "2026-12-01", "2026-12-02T12:00:00Z"]);
        assert_eq!(axis.rows, [(1, 0.0), (2, 0.375), (0, 1.0)]);
        assert_eq!(axis.names[1], (0.25, "Dec 2".to_owned()));
        assert_eq!(axis.names.len(), 5);
    }

    #[test]
    fn times_are_named_in_round_steps() {
        for (first, last, wanted) in [
            (
                "2026-12-01 10:00:03",
                "2026-12-01 10:00:20",
                "10:00:05, 10:00:10, 10:00:15, 10:00:20",
            ),
            (
                "2026-12-01 10:00:03",
                "2026-12-01 10:01:30",
                "10:00:15, 10:00:30, 10:00:45, 10:01:00, 10:01:15, 10:01:30",
            ),
            (
                "2026-12-01 10:00",
                "2026-12-01 10:04",
                "10:00, 10:01, 10:02, 10:03, 10:04",
            ),
            (
                "2026-12-01 10:02",
                "2026-12-01 10:21",
                "10:05, 10:10, 10:15, 10:20",
            ),
            (
                "2026-12-01 02:00",
                "2026-12-02 13:00",
                "06:00, 12:00, 18:00, 00:00, 06:00, 12:00",
            ),
            (
                "2026-12-01 09:50",
                "2026-12-01 11:10",
                "10:00, 10:15, 10:30, 10:45, 11:00",
            ),
            (
                "2026-11-30 20:00",
                "2026-12-01 10:00",
                "21:00, 00:00, 03:00, 06:00, 09:00",
            ),
            (
                "2026-11-28",
                "2026-12-10",
                "Nov 28, Nov 30, Dec 2, Dec 4, Dec 6, Dec 8, Dec 10",
            ),
            (
                "2026-12-01",
                "2026-12-09",
                "Dec 1, Dec 3, Dec 5, Dec 7, Dec 9",
            ),
            ("2026-01-01", "2026-09-01", "Jan 2026, Apr 2026, Jul 2026"),
            ("2026-01-01", "2034-01-01", "2026, 2028, 2030, 2032, 2034"),
            (
                "2026-01-10 08:00",
                "2026-02-20",
                "Jan 17, Jan 24, Jan 31, Feb 7, Feb 14",
            ),
            (
                "2025-11-15",
                "2026-10-02",
                "Jan 2026, Apr 2026, Jul 2026, Oct 2026",
            ),
            (
                "2019-05-01",
                "2026-10-02",
                "2020, 2021, 2022, 2023, 2024, 2025, 2026",
            ),
            ("2026-12-01", "2026-12-01", "Dec 1"),
            ("2026-12-01 09:30", "2026-12-01 09:30", "Dec 1 09:30"),
        ] {
            assert_eq!(names(&[first, last]), wanted, "{first} to {last}");
        }
        assert!(names(&["-9999-01-01", "9999-12-31"]).starts_with("-9999-01-01"));
        assert!(axis(&["0001-01-01", "9999-12-31"]).names.len() <= MOST_NAMES);
    }

    #[test]
    fn numbers_stand_where_they_belong() {
        let axis = axis(&["8", "1", "4"]);
        assert_eq!(axis.rows, [(1, 0.125), (2, 0.5), (0, 1.0)]);
        assert_eq!(names(&["8", "1", "4"]), "0, 2, 4, 6, 8");
    }

    #[test]
    fn whole_numbers_have_whole_names_without_commas() {
        for (cells, wanted) in [
            (["2020", "2025"], "2020, 2022, 2024, 2026"),
            (["2020", "2022"], "2020, 2021, 2022"),
            (["2020", "2020"], "2020, 2021, 2022, 2023"),
            (["1", "8"], "0, 2, 4, 6, 8"),
            (["1", "10"], "0, 5, 10"),
            (["7", "16"], "5, 10, 15, 20"),
            (["5", "5"], "5, 6"),
            (["0.5", "2"], "0.5, 1, 1.5, 2"),
        ] {
            assert_eq!(names(&cells), wanted, "{cells:?}");
        }
    }

    #[test]
    fn times_with_offsets_stand_on_one_clock() {
        let axis = axis(&[
            "2026-10-25T02:30:00+02:00",
            "2026-10-25T02:10:00+01:00",
            "2026-10-25T02:30:00Z",
        ]);
        assert_eq!(axis.rows, [(0, 0.0), (1, 1.0 / 3.0), (2, 1.0)]);
        // By the clock of the first, two hours before the last one's.
        assert_eq!(axis.names[0].1, "02:30");
        assert_eq!(axis.names.last().unwrap().1, "04:30");
    }

    #[test]
    fn bars_have_the_shortest_names_that_tell_their_times_apart() {
        let names = |cells: &[&str]| {
            let cells: Vec<Cow<'_, str>> = cells.iter().map(|cell| Cow::Borrowed(*cell)).collect();
            let names = XAxis::in_slots(&cells).names;
            names
                .into_iter()
                .map(|(_, name)| name)
                .collect::<Vec<_>>()
                .join(", ")
        };
        for (cells, wanted) in [
            (["2026-12-01", "2026-12-02"], "Dec 1, Dec 2"),
            (["2026-12-01T00:00:00Z", "2026-12-02"], "Dec 1, Dec 2"),
            (["2026-12-01", "2027-01-01"], "Dec 2026, Jan 2027"),
            (["2026-12-31", "2027-01-01"], "2026-12-31, 2027-01-01"),
            (["2026-12-01 09:00", "2026-12-01 10:30"], "09:00, 10:30"),
            (
                ["2026-12-01 09:00:00", "2026-12-01 09:00:30"],
                "2026-12-01 09:00:00, 2026-12-01 09:00:30",
            ),
            (
                ["2026-12-01 09:00", "2026-12-02 09:00"],
                "2026-12-01 09:00, 2026-12-02 09:00",
            ),
            (["2026-12-01", "all"], "2026-12-01, all"),
        ] {
            assert_eq!(names(&cells), wanted);
        }
        assert_eq!(names(&["2026-12-01"]), "Dec 1");
    }

    #[test]
    fn other_cells_stand_one_after_the_other() {
        let mixed = axis(&["2026-12-05", "Dec 1"]);
        assert_eq!(mixed.rows, [(0, 0.25), (1, 0.75)]);
        assert_eq!(names(&["2026-12-05", "Dec 1"]), "2026-12-05, Dec 1");
        let many: Vec<String> = (0..17).map(|row| format!("r{row}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(names(&many), "r0, r3, r6, r9, r12, r15");
    }
}
