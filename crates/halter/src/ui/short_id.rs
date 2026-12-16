//! The short form of a session id that the screen and the exit print show.

/// How many characters of a session id are shown, enough to tell sessions apart by eye.
const SHOWN: usize = 8;

/// The last characters of the session id `id`. A session id starts with the time it was made,
/// so sessions started within a minute of each other share their first characters, and the
/// random end is what tells them apart.
pub(crate) fn short_id(id: &str) -> String {
    let skipped = id.chars().count().saturating_sub(SHOWN);
    id.chars().skip(skipped).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_started_in_the_same_minute_get_different_short_ids() {
        let first = short_id("019b2a6e-5c1d-7a3f-8e21-4b6c9d0e1f2a");
        let second = short_id("019b2a6e-71f0-7c84-9a5b-0d3e6f7a8b9c");

        assert_eq!(first, "9d0e1f2a");
        assert_eq!(second, "6f7a8b9c");
        assert_ne!(first, second);
    }

    #[test]
    fn a_short_id_is_left_whole() {
        assert_eq!(short_id("abc"), "abc");
    }
}
