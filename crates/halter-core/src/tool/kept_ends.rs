//! Keeps the start and the end of an output as it arrives, so a long one never sits in memory.

use crate::tool::error_lines::ErrorLines;

/// How much of the start and of the end of an output is kept, unless more is asked for.
pub(crate) const KEPT_BYTES: usize = 8 * 1024;

/// How much is kept of each in a session with room for it.
const KEPT_BYTES_WITH_ROOM: usize = 16 * 1024;

/// The fewest tokens a conversation must be able to grow to for that. Ten outputs at their longest
/// take about 80,000 tokens, so a smaller one would be full after a few.
const ENOUGH_TOKENS: u64 = 128_000;

/// How much of the start and of the end of an output is kept in a conversation that can grow to
/// `most_tokens`, or to a size that nobody knows.
pub(crate) fn kept_bytes_for(most_tokens: Option<u64>) -> usize {
    if most_tokens.is_some_and(|tokens| tokens >= ENOUGH_TOKENS) {
        KEPT_BYTES_WITH_ROOM
    } else {
        KEPT_BYTES
    }
}

/// The first and the last bytes of a stream, as many of each as it was made to keep.
#[derive(Debug)]
pub(crate) struct KeptEnds {
    kept_bytes: usize,
    head: Vec<u8>,
    // The last bytes after the head, oldest first once rotated by `start`.
    tail: Vec<u8>,
    start: usize,
    total: u64,
    /// The lines after the head that name an error.
    errors: ErrorLines,
}

/// An output as it is shown, with its middle left out when it is long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    /// The whole output, or its start when some of it is left out.
    pub(crate) text: String,
    /// How many bytes are left out after `text`.
    pub(crate) left_out: u64,
    /// The first lines of what is left out that name an error.
    pub(crate) error_lines: Vec<String>,
    /// The end of the output, after what is left out. Empty when nothing is.
    pub(crate) end: String,
}

impl Shown {
    /// The lines of the start and the end that nothing was cut from.
    pub(crate) fn whole_lines(&self) -> String {
        if self.left_out == 0 {
            return self.text.clone();
        }
        let start = self.text.rsplit_once('\n').map_or("", |(lines, _)| lines);
        let end = self.end.split_once('\n').map_or("", |(_, lines)| lines);
        format!("{start}\n{end}")
    }
}

impl Default for KeptEnds {
    fn default() -> KeptEnds {
        KeptEnds::keeping(KEPT_BYTES)
    }
}

impl KeptEnds {
    /// Keeps the first and the last `kept_bytes` of a stream.
    pub(crate) fn keeping(kept_bytes: usize) -> KeptEnds {
        KeptEnds {
            kept_bytes,
            head: Vec::new(),
            tail: Vec::new(),
            start: 0,
            total: 0,
            errors: ErrorLines::default(),
        }
    }

    /// Takes the next bytes of the stream.
    pub(crate) fn push(&mut self, mut bytes: &[u8]) {
        self.total += bytes.len() as u64;
        let room = self.kept_bytes - self.head.len();
        let (to_head, rest) = bytes.split_at(room.min(bytes.len()));
        self.head.extend_from_slice(to_head);
        bytes = rest;
        self.errors.push(bytes);
        if bytes.len() >= self.kept_bytes {
            self.tail.clear();
            self.tail
                .extend_from_slice(&bytes[bytes.len() - self.kept_bytes..]);
            self.start = 0;
            return;
        }
        for &byte in bytes {
            if self.tail.len() < self.kept_bytes {
                self.tail.push(byte);
            } else {
                self.tail[self.start] = byte;
                self.start = (self.start + 1) % self.kept_bytes;
            }
        }
    }

    /// Whether nothing came yet.
    pub(crate) fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// What is kept, as text. A cut splits no character.
    pub(crate) fn shown(mut self) -> Shown {
        self.tail.rotate_left(self.start);
        let kept = (self.head.len() + self.tail.len()) as u64;
        if kept == self.total {
            self.head.extend_from_slice(&self.tail);
            return Shown {
                text: output_text(&self.head),
                left_out: 0,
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
fn whole_chars_start(bytes: &[u8]) -> usize {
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
    fn a_line_that_was_cut_is_not_a_whole_one() {
        let shown = |left_out| Shown {
            text: "one\ntwo\nthr".to_owned(),
            left_out,
            error_lines: vec!["an error".to_owned()],
            end: "ur\nfive\nsix".to_owned(),
        };
        assert_eq!(shown(9).whole_lines(), "one\ntwo\nfive\nsix");
        assert_eq!(shown(0).whole_lines(), "one\ntwo\nthr");
    }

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
}
