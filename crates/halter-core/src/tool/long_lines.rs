//! Shortens the very long lines of an output as it arrives, so that one of them can't push every
//! other line out of view.

use crate::tool::first_and_last::FirstAndLast;
use crate::tool::kept_ends::{Shown, whole_chars_end, whole_chars_start};

/// A line with more bytes than this is shortened. A lower limit would cut more ordinary text.
const MOST_LINE_BYTES: usize = 2000;

/// How much of the start of such a line is shown.
const START_BYTES: usize = 1000;

/// How much of its end is shown.
const END_BYTES: usize = 500;

/// What is shown of an output once its very long lines are shortened.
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
    shown: FirstAndLast,
}

impl LongLines {
    /// Takes the next bytes of the output.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        for piece in bytes.split_inclusive(|&byte| byte == b'\n') {
            self.has_several |= self.has_ended_a_line;
            let part = piece.strip_suffix(b"\n").unwrap_or(piece);
            self.take(part);
            if part.len() < piece.len() {
                self.end_line();
                self.shown.push(b"\n");
                self.has_ended_a_line = true;
            }
        }
    }

    /// What is kept, as text, or none when no line was shortened or the output has only one.
    pub(crate) fn shown(mut self) -> Option<Shown> {
        self.end_line();
        (self.has_several && self.has_shortened).then(|| self.shown.shown())
    }

    fn end_line(&mut self) {
        let line_bytes = std::mem::take(&mut self.line_bytes);
        let start = std::mem::take(&mut self.start);
        let rest = std::mem::take(&mut self.rest);
        if rest.is_empty() {
            self.shown.push(&start);
            return;
        }
        let first = &start[..whole_chars_end(&start[..START_BYTES])];
        let last = [&start[START_BYTES..], &rest].concat();
        let last = &last[last.len() - END_BYTES..];
        let last = &last[whole_chars_start(last)..];
        self.shown.push(first);
        self.shown
            .leave_out(line_bytes - (first.len() + last.len()) as u64);
        self.shown.push(last);
        self.has_shortened = true;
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

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::tool::first_and_last::{LONG_LINE_NOTE, MOST_SHOWN};
    use crate::tool::kept_ends::KEPT_BYTES;

    fn note(left_out: usize) -> String {
        LONG_LINE_NOTE.replace("{bytes}", &left_out.to_string())
    }

    /// `output` as it is shown when it arrives in pieces of `piece` bytes.
    fn shown_in_pieces(output: &str, piece: usize) -> Shown {
        let mut lines = LongLines::default();
        for bytes in output.as_bytes().chunks(piece) {
            lines.push(bytes);
        }
        lines.shown().expect("a line was shortened")
    }

    fn shown(output: &str) -> Shown {
        let whole = shown_in_pieces(output, output.len());
        for piece in [1, 7, 1000, 8192] {
            assert_eq!(shown_in_pieces(output, piece), whole, "pieces of {piece}");
        }
        whole
    }

    /// How many bytes of the output `text` shows, its notes not counted.
    fn without_notes(text: &str) -> usize {
        let (before_number, after_number) = LONG_LINE_NOTE.split_once("{bytes}").unwrap();
        let mut bytes = text.len();
        for (at, _) in text.match_indices(after_number) {
            let start = text[..at].rfind(before_number).unwrap();
            bytes -= at + after_number.len() - start;
        }
        bytes
    }

    #[test]
    fn a_line_past_the_limit_shows_its_start_and_end_with_a_note_between() {
        let line = format!("{}{}{}", "a".repeat(1000), "b".repeat(501), "c".repeat(500));
        let short = shown(&format!("one\n{line}\ntwo"));
        assert_eq!(
            short.text,
            format!(
                "one\n{}{}{}\ntwo",
                "a".repeat(1000),
                note(501),
                "c".repeat(500)
            )
        );
        assert_eq!((short.left_out, short.in_long_lines), (501, 0));
        assert_eq!(short.end, "");

        let mut at_the_limit = LongLines::default();
        at_the_limit.push(format!("one\n{}\ntwo\n", &line[1..]).as_bytes());
        assert_eq!(at_the_limit.shown(), None);
    }

    #[test]
    fn a_character_on_either_side_of_a_note_is_never_split() {
        // The first cut falls inside one euro sign and the second inside another.
        let line = format!(
            "{}€{}€{}",
            "a".repeat(999),
            "b".repeat(5000),
            "c".repeat(498)
        );
        let shown = shown(&format!("{line}\nend"));
        assert_eq!(
            shown.text,
            format!("{}{}{}\nend", "a".repeat(999), note(5006), "c".repeat(498))
        );
        assert_eq!(shown.left_out, 5006);
    }

    #[test]
    fn lines_that_fit_once_shortened_are_all_shown_up_to_the_last_byte() {
        let long = "x".repeat(20_000);
        let note_bytes = note(18_500).len();
        let room = MOST_SHOWN - 2 * (1500 + note_bytes + 1);
        let fill = "short\n".repeat(room / 6) + &"y".repeat(room % 6);
        let fits = shown(&format!("{long}\n{long}\n{fill}"));
        assert_eq!(fits.text.len(), MOST_SHOWN);
        assert!(fits.text.ends_with(&fill));
        assert_eq!((fits.left_out, fits.end.as_str()), (2 * 18_500, ""));

        let too_long = shown(&format!("{long}\n{long}\n{fill}y"));
        assert_eq!(too_long.text.len(), KEPT_BYTES);
        assert_eq!(too_long.end.len(), KEPT_BYTES);
        assert_eq!((too_long.left_out, too_long.in_long_lines), (1, 2 * 18_500));
    }

    #[test]
    fn a_note_at_a_cut_is_shown_whole_or_not_at_all() {
        // Each step moves every note by a few bytes, so a cut falls on each part of one.
        for step in 0..60 {
            let mut output = "-".repeat(step * 29) + "\n";
            for number in 0..30 {
                writeln!(output, "{number}€{}", "z".repeat(3000 + number)).unwrap();
            }
            let cut = shown_in_pieces(&output, 8192);
            for part in [&cut.text, &cut.end] {
                assert!(part.len() <= KEPT_BYTES);
                assert!(part.len() > KEPT_BYTES - 200, "{}", part.len());
                assert_eq!(part.matches('[').count(), part.matches(']').count());
            }
            let of_output = without_notes(&cut.text) + without_notes(&cut.end);
            assert_eq!(
                of_output as u64 + cut.left_out + cut.in_long_lines,
                output.len() as u64
            );
        }
    }

    #[test]
    fn text_goes_on_in_order_after_a_note_that_did_not_fit_in_the_start() {
        let before = "s".repeat(1999) + "\n";
        let output = before.repeat(3) + &"t".repeat(1100) + "\n" + &"u".repeat(5000) + "\n";
        let output = output + &"v\n".repeat(20_000);
        let cut = shown(&output);
        // The note would end past the first 8 KB, so nothing after the line's start is there.
        assert_eq!(
            cut.text,
            format!(
                "{}{}\n{}",
                before.repeat(3),
                "t".repeat(1100),
                "u".repeat(1000)
            )
        );
        assert_eq!(cut.end, "v\n".repeat(KEPT_BYTES / 2));
        assert_eq!(cut.in_long_lines, 0);
    }

    #[test]
    fn a_note_that_ends_where_the_start_does_is_in_it() {
        let before = KEPT_BYTES - START_BYTES - note(18_500).len();
        let line = "x".repeat(20_000) + "\n";
        for (more, in_long_lines) in [(0, 18_500), (1, 0)] {
            let short_lines = "\n".repeat(before + more);
            let cut = shown(&(short_lines + &line + &"v\n".repeat(20_000)));
            assert_eq!(cut.text.ends_with(']'), more == 0);
            assert_eq!(cut.in_long_lines, in_long_lines);
        }
    }

    #[test]
    fn a_note_that_starts_where_the_end_does_is_in_it() {
        let after = KEPT_BYTES - END_BYTES - note(18_500).len();
        let line = "x".repeat(20_000);
        for (more, in_long_lines) in [(0, 18_500), (1, 0)] {
            let short_lines = "\n".repeat(after + more);
            let cut = shown(&("v\n".repeat(20_000) + &line + &short_lines));
            assert_eq!(cut.end.starts_with('['), more == 0);
            assert_eq!(cut.in_long_lines, in_long_lines);
        }
    }

    #[test]
    fn error_lines_come_only_from_what_is_left_out() {
        let long = "x".repeat(20_000);
        let fits = shown(&format!("{long}\nerror: one\n"));
        assert_eq!(fits.error_lines, [] as [String; 0]);

        let filler = "fine\n".repeat(4000);
        let cut = shown(&format!(
            "{long}\n{filler}error: one {long}\n{filler}error: two\n"
        ));
        assert_eq!(cut.error_lines.len(), 1);
        assert!(cut.error_lines[0].starts_with("error: one xxx"));
        assert!(cut.end.ends_with("error: two\n"));
    }

    #[test]
    fn what_is_kept_of_a_very_large_output_stays_small() {
        let one_line = "x".repeat(50_000);
        let long_lines = ("y".repeat(2500) + "\n").repeat(20);
        // Lengths that never add up to a limit exactly.
        let bit_of_a_line = "x".repeat(333);
        let short_lines = "zzzzz\n".repeat(8_000);
        for piece in [one_line, bit_of_a_line, long_lines, short_lines] {
            let mut lines = LongLines::default();
            for _ in 0..200 {
                lines.push(piece.as_bytes());
                let kept = lines.start.len() + lines.rest.len() + lines.shown.kept_bytes();
                assert!(kept <= 3 * MOST_SHOWN, "{kept}");
            }
        }
    }
}
