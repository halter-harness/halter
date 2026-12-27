//! Shortens the very long lines of an output as it arrives, so that one of them can't push every
//! other line out of view.

use crate::tool::first_and_last::FirstAndLast;
use crate::tool::kept_ends::{whole_chars_end, whole_chars_start};

/// A line with more bytes than this is shortened. A lower limit would cut more ordinary text.
const MOST_LINE_BYTES: usize = 2000;

/// How much of the start of such a line is shown.
const START_BYTES: usize = 1000;

/// How much of its end is shown.
const END_BYTES: usize = 500;

/// Splits an output into lines and passes them on, the long ones shortened.
#[derive(Debug, Default)]
pub(crate) struct LongLines {
    /// The first bytes of the line that has not ended yet, as many as a line may have.
    start: Vec<u8>,
    /// The last of the bytes that came after those.
    rest: Vec<u8>,
    line_bytes: u64,
    has_ended_a_line: bool,
    has_several: bool,
    has_shortened: bool,
}

impl LongLines {
    /// Takes the next bytes of the output and passes on the lines that end in them.
    pub(crate) fn push(&mut self, bytes: &[u8], shown: &mut FirstAndLast) {
        for piece in bytes.split_inclusive(|&byte| byte == b'\n') {
            self.has_several |= self.has_ended_a_line;
            let part = piece.strip_suffix(b"\n").unwrap_or(piece);
            self.take(part);
            if part.len() < piece.len() {
                self.end(shown);
                shown.push(b"\n");
                self.has_ended_a_line = true;
            }
        }
    }

    /// Passes on the line that has not ended, if there is one.
    pub(crate) fn end(&mut self, shown: &mut FirstAndLast) {
        let line_bytes = std::mem::take(&mut self.line_bytes);
        let start = std::mem::take(&mut self.start);
        let rest = std::mem::take(&mut self.rest);
        if rest.is_empty() {
            shown.push(&start);
            return;
        }
        let first = &start[..whole_chars_end(&start[..START_BYTES])];
        let last = [&start[START_BYTES..], &rest].concat();
        let last = &last[last.len() - END_BYTES..];
        let last = &last[whole_chars_start(last)..];
        shown.push(first);
        shown.leave_out(line_bytes - (first.len() + last.len()) as u64);
        shown.push(last);
        self.has_shortened = true;
    }

    /// Whether the lines passed on differ from the output, which has more than one line.
    pub(crate) fn make_a_difference(&self) -> bool {
        self.has_several && self.has_shortened
    }

    /// How many bytes it holds of the line that has not ended.
    #[cfg(test)]
    pub(crate) fn held(&self) -> usize {
        self.start.len() + self.rest.len()
    }

    fn take(&mut self, part: &[u8]) {
        self.line_bytes += part.len() as u64;
        let room = MOST_LINE_BYTES - self.start.len();
        let (to_start, more) = part.split_at(room.min(part.len()));
        self.start.extend_from_slice(to_start);
        self.rest
            .extend_from_slice(&more[more.len().saturating_sub(END_BYTES)..]);
        // Dropped in one go now and then, since each time moves what stays.
        if self.rest.len() > 2 * END_BYTES {
            self.rest.drain(..self.rest.len() - END_BYTES);
        }
    }
}
