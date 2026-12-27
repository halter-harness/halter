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
pub(crate) const MOST_SHOWN: usize = 2 * KEPT_BYTES;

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

    /// How many bytes it holds.
    #[cfg(test)]
    pub(crate) fn kept_bytes(&self) -> usize {
        self.head.text.len() + self.tail.iter().map(Piece::len).sum::<usize>()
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
