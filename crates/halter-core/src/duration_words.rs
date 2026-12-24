//! How long something ran, in words short enough for a line of the screen or of the model's text.

/// A count of seconds as Halter writes it, such as `42s`, `3m 5s` or `2h 10m`.
pub fn duration(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds}s"),
        (0, minutes, 0) => format!("{minutes}m"),
        (0, minutes, seconds) => format!("{minutes}m {seconds}s"),
        (hours, 0, _) => format!("{hours}h"),
        (hours, minutes, _) => format!("{hours}h {minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_are_left_out_from_an_hour_on() {
        for (seconds, words) in [
            (0, "0s"),
            (59, "59s"),
            (60, "1m"),
            (185, "3m 5s"),
            (3599, "59m 59s"),
            (3600, "1h"),
            (3659, "1h"),
            (7805, "2h 10m"),
            (90_000, "25h"),
        ] {
            assert_eq!(duration(seconds), words);
        }
    }
}
