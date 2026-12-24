//! The newest part of a job's output, kept to look for a text in.

/// How much of the newest output is kept.
pub(crate) const RECENT_BYTES: usize = 1024 * 1024;

/// The last `RECENT_BYTES` of a stream, or a little more.
#[derive(Debug, Default)]
pub(crate) struct RecentOutput {
    bytes: Vec<u8>,
    /// How many bytes of the stream came before `bytes`.
    dropped: u64,
}

impl RecentOutput {
    /// Takes the next bytes of the stream.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        // Cutting only now and then keeps the moving of bytes cheap.
        if self.bytes.len() > 2 * RECENT_BYTES {
            let cut = self.bytes.len() - RECENT_BYTES;
            self.bytes.drain(..cut);
            self.dropped += cut as u64;
        }
    }

    /// Whether `text` is in what is kept and ends after the first `before` bytes of the stream.
    pub(crate) fn holds_after(&self, text: &str, before: u64) -> bool {
        let overlap = text.len().saturating_sub(1) as u64;
        let from = before.saturating_sub(overlap).saturating_sub(self.dropped);
        let from = usize::try_from(from).unwrap_or(usize::MAX);
        self.bytes.get(from..).is_some_and(|bytes| {
            bytes
                .windows(text.len().max(1))
                .any(|window| window == text.as_bytes())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_counts_when_it_ends_after_what_was_seen() {
        let mut recent = RecentOutput::default();
        recent.push(b"server rea");
        assert!(!recent.holds_after("ready", 0));
        recent.push(b"dy\n");
        assert!(recent.holds_after("ready", 0));
        assert!(recent.holds_after("ready", 11), "half of it is new");
        assert!(!recent.holds_after("ready", 12), "all of it was seen");
        assert!(recent.holds_after("\n", 12));
        assert!(!recent.holds_after("\n", 13));
    }

    #[test]
    fn a_long_output_keeps_its_newest_part_and_its_place() {
        let mut recent = RecentOutput::default();
        recent.push(b"first");
        let filler = vec![b'.'; RECENT_BYTES];
        recent.push(&filler);
        assert!(recent.holds_after("first", 0));
        recent.push(&filler);
        assert!(!recent.holds_after("first", 0));
        assert!(recent.bytes.len() <= 2 * RECENT_BYTES);
        recent.push(b"middle");
        recent.push(&vec![b'.'; 1_000_000]);
        assert!(recent.holds_after("middle", 0), "a megabyte is kept");

        recent.push(b"last");
        let before = 1_000_011 + 2 * RECENT_BYTES as u64;
        assert!(recent.holds_after("last", before + 3));
        assert!(!recent.holds_after("last", before + 4));
    }
}
