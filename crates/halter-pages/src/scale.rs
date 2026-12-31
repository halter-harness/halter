//! Divides the range of some numbers into round steps and writes the numbers beside them.

/// The fewest steps that a scale is divided into when its ends are round already.
const STEPS: f64 = 4.0;

/// A stretch of numbers with round ends and round steps between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scale {
    low: f64,
    high: f64,
    step: f64,
}

impl Scale {
    /// The scale that holds every number from `low` to `high`.
    pub(crate) fn over(low: f64, high: f64) -> Scale {
        // One number alone needs some room around it.
        let high = if high > low {
            high
        } else {
            low + (low.abs() / 1000.0).max(1.0)
        };
        let step = round_step((high - low) / STEPS);
        Scale {
            low: (low / step).floor() * step,
            high: (high / step).ceil() * step,
            step,
        }
    }

    /// How far `number` is along the scale, from 0 to 1.
    pub(crate) fn share(&self, number: f64) -> f64 {
        (number - self.low) / (self.high - self.low)
    }

    /// The round numbers on the scale, from its low end to its high one.
    pub(crate) fn marks(&self) -> Vec<f64> {
        let mut marks = Vec::new();
        // Counted, since a step can be too small to change a large number.
        let mut place = 0.0;
        while place <= ((self.high - self.low) / self.step).round() {
            marks.push(self.low + place * self.step);
            place += 1.0;
        }
        marks
    }

    /// The scale that holds every whole number from `low` to `high`, with no part of one between
    /// two of its marks.
    pub(crate) fn over_whole(low: f64, high: f64) -> Scale {
        let scale = Scale::over(low, high);
        if scale.step.fract() == 0.0 {
            return scale;
        }
        // Between 1 and 10 only a step of 2.5 has a part.
        let step = if scale.step > 1.0 { 5.0 } else { 1.0 };
        Scale {
            low: (low / step).floor() * step,
            high: (high.max(low + step) / step).ceil() * step,
            step,
        }
    }

    /// `mark` in short: `1,200`, `12.5K`, `3M` or `2e-15`, and in one form along the whole scale.
    pub(crate) fn words(&self, mark: f64) -> String {
        with_commas(&self.words_without_commas(mark))
    }

    /// `mark` as [`Scale::words`] writes it, but `2026` for a year.
    pub(crate) fn words_without_commas(&self, mark: f64) -> String {
        let largest = self.high.abs().max(self.low.abs());
        if largest > 1e15 || self.step < 1e-6 {
            return self.words_with_exponent(mark);
        }
        let (size, letter) = [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e4, "K")]
            .into_iter()
            .find(|(from, _)| largest >= *from)
            .map_or((1.0, ""), |(from, letter)| {
                (if letter == "K" { 1e3 } else { from }, letter)
            });
        // One more place than the step has, for one of 2.5. Zeros at the end go.
        let places = (1.0 - (self.step / size).log10().floor()).clamp(0.0, 16.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "it lies between 0 and 16"
        )]
        let number = format!("{:.*}", places as usize, mark / size);
        match without_last_zeros(&number) {
            "0" | "-0" => "0".to_owned(),
            number => format!("{number}{letter}"),
        }
    }

    /// `mark` as `2.5e-15`, for a scale whose numbers are too long or too small to write out.
    fn words_with_exponent(&self, mark: f64) -> String {
        if mark == 0.0 {
            return "0".to_owned();
        }
        let places =
            (1.0 + mark.abs().log10().floor() - self.step.log10().floor()).clamp(0.0, 16.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "it lies between 0 and 16"
        )]
        let number = format!("{mark:.*e}", places as usize);
        match number.split_once('e') {
            Some((digits, exponent)) => format!("{}e{exponent}", without_last_zeros(digits)),
            None => number,
        }
    }
}

/// The smallest of 1, 2, 2.5 and 5 with zeros around it that is no smaller than `least`.
fn round_step(least: f64) -> f64 {
    let least = least.max(f64::MIN_POSITIVE);
    let power = 10_f64.powf(least.log10().floor());
    [1.0, 2.0, 2.5, 5.0]
        .into_iter()
        .map(|digit| digit * power)
        .find(|step| *step >= least)
        .unwrap_or(10.0 * power)
}

/// `number` without the zeros at the end of the part after its point.
fn without_last_zeros(number: &str) -> &str {
    if number.contains('.') {
        number.trim_end_matches('0').trim_end_matches('.')
    } else {
        number
    }
}

/// `number` with a comma after every third digit of its whole part, counted from the end of that.
fn with_commas(number: &str) -> String {
    let digits_end = number
        .find(|character: char| !character.is_ascii_digit() && character != '-')
        .unwrap_or(number.len());
    let mut out = String::new();
    for (at, character) in number.char_indices() {
        let left = digits_end.saturating_sub(at);
        let follows_a_digit = out.ends_with(|before: char| before.is_ascii_digit());
        if at < digits_end && left.is_multiple_of(3) && follows_a_digit {
            out.push(',');
        }
        out.push(character);
    }
    out
}

/// `number` with its `unit`, as people write them: `$5`, `80%` or `12 ms`.
pub(crate) fn with_unit(number: &str, unit: &str) -> String {
    match (unit, number.strip_prefix('-')) {
        ("", _) => number.to_owned(),
        ("%", _) => format!("{number}%"),
        ("$" | "€" | "£" | "¥", Some(number)) => format!("-{unit}{number}"),
        ("$" | "€" | "£" | "¥", None) => format!("{unit}{number}"),
        _ => format!("{number} {unit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(low: f64, high: f64) -> String {
        let scale = Scale::over(low, high);
        let marks = scale.marks();
        marks
            .into_iter()
            .map(|mark| scale.words(mark))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn marks_are_round_and_hold_every_number() {
        for (low, high, marks) in [
            (0.0, 80.0, "0 20 40 60 80"),
            (0.0, 82.0, "0 25 50 75 100"),
            (0.0, 9.5, "0 2.5 5 7.5 10"),
            (0.0, 6200.0, "0 2,000 4,000 6,000 8,000"),
            (0.0, 41_000.0, "0 20K 40K 60K"),
            (0.0, 10_000.0, "0 2.5K 5K 7.5K 10K"),
            (0.0, 1_100_000.0, "0 0.5M 1M 1.5M"),
            (0.0, 3e9, "0 1B 2B 3B"),
            (0.0, 4e12, "0 1T 2T 3T 4T"),
            (-12.0, 30.0, "-20 0 20 40"),
            (-1500.0, 0.0, "-1,500 -1,000 -500 0"),
            (0.0, 0.031, "0 0.01 0.02 0.03 0.04"),
            (980.0, 1010.0, "980 990 1,000 1,010"),
            (5.0, 5.0, "5 5.25 5.5 5.75 6"),
            (0.0, 4e-15, "0 1e-15 2e-15 3e-15 4e-15"),
            (0.0, 9.5e-9, "0 2.5e-9 5e-9 7.5e-9 1e-8"),
            (0.0, 4e-6, "0 0.000001 0.000002 0.000003 0.000004"),
            (0.0, 9e14, "0 250T 500T 750T 1,000T"),
            (-4e100, 0.0, "-4e100 -3e100 -2e100 -1e100 0"),
            (2e15, 2.004e15, "2e15 2.001e15 2.002e15 2.003e15 2.004e15"),
        ] {
            assert_eq!(words(low, high), marks, "{low} to {high}");
        }
    }

    #[test]
    fn extreme_numbers_still_give_a_scale() {
        for (low, high) in [
            (-1e300, 1e300),
            (0.0, 5e-324),
            (1e16, 1e16),
            (1e300, 1e300),
            (0.0, 0.0),
        ] {
            let scale = Scale::over(low, high);
            assert!(scale.marks().len() <= 7, "{low} to {high}");
            for mark in scale.marks() {
                assert!(scale.words(mark).len() < 25);
            }
            assert!(scale.share(low).is_finite(), "{low} to {high}");
        }
    }

    #[test]
    fn a_number_is_placed_along_the_scale() {
        let scale = Scale::over(-12.0, 30.0);
        let shares = [-20.0, 10.0, 40.0].map(|number| scale.share(number));
        assert_eq!(shares, [0.0, 0.5, 1.0]);
    }

    #[test]
    fn a_unit_stands_where_people_write_it() {
        for (number, unit, words) in [
            ("5", "", "5"),
            ("5", "$", "$5"),
            ("-5", "€", "-€5"),
            ("80", "%", "80%"),
            ("1.5K", "ms", "1.5K ms"),
        ] {
            assert_eq!(with_unit(number, unit), words);
        }
    }
}
