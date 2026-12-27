//! Keeps the start and the end of an output as it arrives, so a long one never sits in memory.

use crate::tool::error_lines::ErrorLines;
use crate::tool::first_and_last::FirstAndLast;
use crate::tool::long_lines::LongLines;

/// How much of the start and of the end of an output is kept.
pub(crate) const KEPT_BYTES: usize = 8 * 1024;

/// The first and the last `KEPT_BYTES` of a stream, as it is and with its very long lines shortened.
#[derive(Debug, Default)]
pub(crate) struct KeptEnds {
    head: Vec<u8>,
    // The last bytes after the head, oldest first once rotated by `start`.
    tail: Vec<u8>,
    start: usize,
    total: u64,
    /// The lines after the head that name an error.
    errors: ErrorLines,
    long_lines: LongLines,
    /// The same stream once its very long lines are shortened.
    shortened: FirstAndLast,
}

/// An output as it is shown, with its middle left out when it is long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    /// The whole output, or its start when some of it is left out.
    pub(crate) text: String,
    /// How many bytes the line about what is left out names: those left out after `text`, or
    /// those missing from the long lines in `text` when nothing else is.
    pub(crate) left_out: u64,
    /// How many more bytes are missing from long lines that are shown, each with a note there.
    pub(crate) in_long_lines: u64,
    /// The first lines of what is left out that name an error.
    pub(crate) error_lines: Vec<String>,
    /// The end of the output, after what is left out. Empty when that is only in
    /// long lines, or nothing.
    pub(crate) end: String,
}

impl KeptEnds {
    /// Takes the next bytes of the stream.
    pub(crate) fn push(&mut self, mut bytes: &[u8]) {
        self.total += bytes.len() as u64;
        self.long_lines.push(bytes, &mut self.shortened);
        let room = KEPT_BYTES - self.head.len();
        let (to_head, rest) = bytes.split_at(room.min(bytes.len()));
        self.head.extend_from_slice(to_head);
        bytes = rest;
        self.errors.push(bytes);
        if bytes.len() >= KEPT_BYTES {
            self.tail.clear();
            self.tail
                .extend_from_slice(&bytes[bytes.len() - KEPT_BYTES..]);
            self.start = 0;
            return;
        }
        for &byte in bytes {
            if self.tail.len() < KEPT_BYTES {
                self.tail.push(byte);
            } else {
                self.tail[self.start] = byte;
                self.start = (self.start + 1) % KEPT_BYTES;
            }
        }
    }

    /// Whether nothing came yet.
    pub(crate) fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// What is kept of a command's output, as text. A cut splits no character.
    ///
    /// The very long lines of an output that is too long to show are shortened before its middle is
    /// cut. An output of a single line has no other line to make room for, so only its middle goes.
    pub(crate) fn shown_as_lines(mut self) -> Shown {
        self.long_lines.end(&mut self.shortened);
        if self.total > 2 * KEPT_BYTES as u64 && self.long_lines.make_a_difference() {
            self.shortened.shown()
        } else {
            self.shown()
        }
    }

    /// What is kept, as text, with nothing but its middle left out. A cut splits no character.
    pub(crate) fn shown(mut self) -> Shown {
        self.tail.rotate_left(self.start);
        let kept = (self.head.len() + self.tail.len()) as u64;
        if kept == self.total {
            self.head.extend_from_slice(&self.tail);
            return Shown {
                text: output_text(&self.head),
                left_out: 0,
                in_long_lines: 0,
                error_lines: Vec::new(),
                end: String::new(),
            };
        }
        let head = &self.head[..whole_chars_end(&self.head)];
        let tail = &self.tail[whole_chars_start(&self.tail)..];
        let after_head = self.total - self.head.len() as u64;
        Shown {
            text: output_text(head),
            left_out: self.total - (head.len() + tail.len()) as u64,
            in_long_lines: 0,
            error_lines: self.errors.within(after_head - tail.len() as u64),
            end: output_text(tail),
        }
    }
}

/// Where the last whole character of `bytes` ends, so a cut there splits no character.
pub(crate) fn whole_chars_end(bytes: &[u8]) -> usize {
    let lead = bytes
        .iter()
        .rposition(|&byte| !is_continuation(byte))
        .unwrap_or(0);
    let needed = match bytes.get(lead) {
        Some(&byte) if byte >= 0xF0 => 4,
        Some(&byte) if byte >= 0xE0 => 3,
        Some(&byte) if byte >= 0xC0 => 2,
        _ => 1,
    };
    // Only the last three bytes can belong to a character the cut would split.
    if bytes.len() - lead < needed && bytes.len() - lead <= 3 {
        lead
    } else {
        bytes.len()
    }
}

/// Where the first whole character of `bytes` starts, skipping the end of one cut in two.
pub(crate) fn whole_chars_start(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take(3)
        .take_while(|&&byte| is_continuation(byte))
        .count()
}

/// The text the model reads for output bytes. Bytes that are not UTF-8 show as U+FFFD, and so
/// does a NUL byte, since some providers refuse a request that holds one.
pub(crate) fn output_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\0', "\u{FFFD}")
}

fn is_continuation(byte: u8) -> bool {
    byte & 0b1100_0000 == 0b1000_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_characters_at_the_cut_are_kept() {
        assert_eq!(whole_chars_end("abé".as_bytes()), 4);
        assert_eq!(whole_chars_end(&"ab€".as_bytes()[..4]), 2);
        assert_eq!(whole_chars_end(&"a😀".as_bytes()[..4]), 1);
        assert_eq!(whole_chars_end("a😀".as_bytes()), 5);
        assert_eq!(whole_chars_end(&[b'a', 0x80, 0x80, 0x80, 0x80]), 5);
        assert_eq!(whole_chars_end(b""), 0);
        assert_eq!(whole_chars_start(&"€x".as_bytes()[1..]), 2);
        assert_eq!(whole_chars_start(&"😀x".as_bytes()[1..]), 3);
        assert_eq!(whole_chars_start(&[0x80, 0x80, 0x80, 0x80, b'x']), 3);
        assert_eq!(whole_chars_start(b"x"), 0);
    }

    fn shown(output: &str) -> Shown {
        let mut ends = KeptEnds::default();
        ends.push(output.as_bytes());
        ends.shown_as_lines()
    }

    #[test]
    fn an_output_that_is_one_line_is_cut_in_the_middle_and_nowhere_else() {
        let line = "a".repeat(KEPT_BYTES) + &"b".repeat(5000) + &"c".repeat(KEPT_BYTES - 1);
        for (output, end) in [
            (format!("{line}c"), "c".repeat(KEPT_BYTES)),
            (format!("{line}\n"), "c".repeat(KEPT_BYTES - 1) + "\n"),
        ] {
            let shown = shown(&output);
            assert_eq!((shown.text, shown.end), ("a".repeat(KEPT_BYTES), end));
            assert_eq!((shown.left_out, shown.in_long_lines), (5000, 0));
        }
    }

    #[test]
    fn a_long_line_is_shortened_only_when_the_output_is_too_long_to_show() {
        let short_enough = "x".repeat(2 * KEPT_BYTES - 4) + "\nend";
        let whole = shown(&short_enough);
        assert_eq!((whole.text, whole.left_out), (short_enough, 0));

        let too_long = "x".repeat(2 * KEPT_BYTES - 3) + "\nend";
        let shortened = shown(&too_long);
        assert!(shortened.text.ends_with("x\nend"));
        assert_eq!(shortened.end, "");
        assert_eq!(shortened.left_out, 2 * KEPT_BYTES as u64 - 3 - 1500);
    }

    #[test]
    fn an_output_without_a_long_line_is_cut_in_the_middle_as_it_is() {
        let output = "0123456\n".repeat(3000);
        let shown = shown(&output);
        assert_eq!(shown.text, output[..KEPT_BYTES]);
        assert_eq!(shown.end, output[output.len() - KEPT_BYTES..]);
        assert_eq!((shown.left_out, shown.in_long_lines), (24_000 - 16_384, 0));
    }
}
