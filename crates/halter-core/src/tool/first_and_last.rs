//! Keeps the first and the last bytes of what is shown of an output, with a note in place of each
//! part of a line that is left out.

use std::collections::VecDeque;

use crate::tool::error_lines::ErrorLines;
use crate::tool::kept_ends::{KEPT_BYTES, Shown, output_text, whole_chars_end, whole_chars_start};

/// The note in place of the middle of a very long line. `{bytes}` stands for how many bytes were
/// left out. It is fixed text the model sees, so the prompt changelog lists it.
pub(crate) const LONG_LINE_NOTE: &str = "[{bytes} bytes of this line left out. If a search \
    matched this line, the match may be in that part. grep -o shows only the match.]";

/// The most that is shown with nothing left out between the start and the end.
const MOST_SHOWN: usize = 2 * KEPT_BYTES;

/// What is shown of an output, as far as it may still be needed.
#[derive(Debug, Default)]
pub(crate) struct FirstAndLast {
    head: Part,
    head_is_full: bool,
    /// What came after the head, without what is too far from the end to be shown.
    tail: VecDeque<Piece>,
    /// How many bytes there are to show, the notes included.
    to_show: usize,
    /// How many bytes of the output came, those that the notes stand for included.
    total: u64,
    /// How many bytes of text came after the head.
    text_after_head: u64,
    /// The lines after the head that name an error.
    errors: ErrorLines,
}

#[derive(Debug)]
enum Piece {
    Text(Vec<u8>),
    /// `text` in place of `left_out` bytes of a line.
    Note {
        left_out: u64,
        text: String,
    },
}

/// Text to show, with the notes in it.
#[derive(Debug, Default)]
struct Part {
    text: Vec<u8>,
    /// How many bytes of the output its notes stand for.
    in_notes: u64,
    /// How many bytes its notes take.
    note_bytes: usize,
}

impl Part {
    fn add(&mut self, piece: &Piece) {
        match piece {
            Piece::Text(text) => self.text.extend_from_slice(text),
            Piece::Note { left_out, text } => {
                self.text.extend_from_slice(text.as_bytes());
                self.in_notes += left_out;
                self.note_bytes += text.len();
            }
        }
    }

    /// How many bytes of the output it shows.
    fn of_output(&self) -> u64 {
        (self.text.len() - self.note_bytes) as u64
    }
}

impl Piece {
    fn len(&self) -> usize {
        match self {
            Piece::Text(text) => text.len(),
            Piece::Note { text, .. } => text.len(),
        }
    }
}

impl FirstAndLast {
    /// Takes the next bytes to show.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.total += bytes.len() as u64;
        self.to_show = self.to_show.saturating_add(bytes.len());
        let room = if self.head_is_full {
            0
        } else {
            KEPT_BYTES - self.head.text.len()
        };
        let (to_head, rest) = bytes.split_at(room.min(bytes.len()));
        self.head.text.extend_from_slice(to_head);
        if rest.is_empty() {
            return;
        }
        self.head_is_full = true;
        self.text_after_head += rest.len() as u64;
        self.errors.push(rest);
        let newest = &rest[rest.len().saturating_sub(MOST_SHOWN)..];
        if let Some(Piece::Text(text)) = self.tail.back_mut() {
            text.extend_from_slice(newest);
            // Dropped in one go now and then, since each time moves what stays.
            if text.len() > 2 * MOST_SHOWN {
                text.drain(..text.len() - MOST_SHOWN);
            }
        } else {
            self.tail.push_back(Piece::Text(newest.to_vec()));
        }
        self.drop_what_is_too_far();
    }

    /// Shows a note in place of the next `bytes` bytes of the output, all of one line.
    pub(crate) fn leave_out(&mut self, bytes: u64) {
        let piece = Piece::Note {
            left_out: bytes,
            text: LONG_LINE_NOTE.replace("{bytes}", &bytes.to_string()),
        };
        self.total += bytes;
        self.to_show = self.to_show.saturating_add(piece.len());
        // A note is never cut in two.
        self.head_is_full |= self.head.text.len() + piece.len() > KEPT_BYTES;
        if self.head_is_full {
            self.tail.push_back(piece);
            self.drop_what_is_too_far();
        } else {
            self.head.add(&piece);
        }
    }

    /// Whether it all fits, so that no more than the notes say is left out.
    fn fits(&self) -> bool {
        self.to_show <= MOST_SHOWN
    }

    /// What is kept, as text. A cut splits no character.
    pub(crate) fn shown(mut self) -> Shown {
        if self.fits() {
            for piece in &self.tail {
                self.head.add(piece);
            }
            return Shown {
                text: output_text(&self.head.text),
                left_out: self.head.in_notes,
                in_long_lines: 0,
                error_lines: Vec::new(),
                end: String::new(),
            };
        }
        let whole = whole_chars_end(&self.head.text);
        self.head.text.truncate(whole);
        let tail = self.last_part();
        let in_notes = self.head.in_notes + tail.in_notes;
        Shown {
            text: output_text(&self.head.text),
            left_out: self.total - self.head.of_output() - tail.of_output() - in_notes,
            in_long_lines: in_notes,
            error_lines: self.errors.within(self.text_after_head - tail.of_output()),
            end: output_text(&tail.text),
        }
    }

    /// The last `KEPT_BYTES`, or fewer where a note or a character would be cut in two.
    fn last_part(&self) -> Part {
        let mut last = Part::default();
        let mut room = KEPT_BYTES;
        let mut whole_pieces = Vec::new();
        for piece in self.tail.iter().rev() {
            if piece.len() > room {
                if let Piece::Text(text) = piece {
                    let cut = &text[text.len() - room..];
                    last.text.extend_from_slice(&cut[whole_chars_start(cut)..]);
                }
                break;
            }
            room -= piece.len();
            whole_pieces.push(piece);
        }
        whole_pieces.iter().rev().for_each(|piece| last.add(piece));
        last
    }

    /// Drops the oldest pieces after the head that can't be shown any more.
    fn drop_what_is_too_far(&mut self) {
        let mut kept: usize = self.tail.iter().map(Piece::len).sum();
        while let Some(oldest) = self.tail.front()
            && kept - oldest.len() >= MOST_SHOWN
        {
            kept -= oldest.len();
            self.tail.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::tool::long_lines::LongLines;

    fn note(left_out: usize) -> String {
        LONG_LINE_NOTE.replace("{bytes}", &left_out.to_string())
    }

    /// `output` as it is shown when it arrives in pieces of `piece` bytes.
    fn shown_in_pieces(output: &str, piece: usize) -> Shown {
        let mut lines = LongLines::default();
        let mut shown = FirstAndLast::default();
        for bytes in output.as_bytes().chunks(piece) {
            lines.push(bytes, &mut shown);
        }
        lines.end(&mut shown);
        shown.shown()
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

        let at_the_limit = format!("one\n{}\ntwo\n", &line[1..]);
        let whole = shown(&at_the_limit);
        assert_eq!((whole.text, whole.left_out), (at_the_limit, 0));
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
        // Lines whose lengths never add up to a limit exactly.
        let short_lines = "zzzzz\n".repeat(8_000);
        for piece in [one_line, long_lines, short_lines] {
            let mut lines = LongLines::default();
            let mut shown = FirstAndLast::default();
            for _ in 0..100 {
                lines.push(piece.as_bytes(), &mut shown);
                let kept: usize = shown.tail.iter().map(Piece::len).sum();
                assert!(kept <= 3 * MOST_SHOWN, "{kept}");
                assert!(lines.held() <= 4 * 1024, "{}", lines.held());
            }
        }
    }
}
