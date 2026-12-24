//! A running command's output, passed on in pieces as it arrives, for a client to watch.
//!
//! The pieces are never recorded: the call's result line holds what the model reads. Passing
//! them on never waits, so a slow client can't slow a command down.

use tokio::sync::mpsc::{self, Receiver, Sender, error::TrySendError};

use crate::tool::kept_ends::whole_chars_end;

/// One piece of a running command's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// The output that arrived, ending on a whole character. Bytes that are not UTF-8 show as
    /// U+FFFD.
    pub text: String,
    /// How many bytes of output were dropped just before this piece because nobody took them
    /// in time.
    pub bytes_skipped: u64,
    /// How many bytes of output the piece holds, as the command wrote them.
    pub(crate) bytes: u64,
}

/// Where a running command's output goes as it arrives.
///
/// A piece that finds the channel full is dropped, and the next piece that gets through says
/// how many bytes were skipped. Bytes that end part way through a character wait for the rest
/// of it.
#[derive(Debug)]
pub struct LiveOutput {
    pieces: Sender<Piece>,
    partial: Vec<u8>,
    skipped: u64,
}

impl LiveOutput {
    /// A live output that holds up to `room` pieces nobody has taken yet, and the receiver
    /// that takes them.
    pub fn channel(room: usize) -> (LiveOutput, Receiver<Piece>) {
        let (pieces, receiver) = mpsc::channel(room);
        let live = LiveOutput {
            pieces,
            partial: Vec::new(),
            skipped: 0,
        };
        (live, receiver)
    }

    /// Passes on the whole characters in `partial` and `bytes`, keeping the bytes of a
    /// character that is not complete yet.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.partial.extend_from_slice(bytes);
        let end = whole_chars_end(&self.partial);
        let whole: Vec<u8> = self.partial.drain(..end).collect();
        self.send(&whole);
    }

    /// Passes on what is left once the output has ended, a character cut short included.
    pub(crate) fn finish(&mut self) {
        let rest = std::mem::take(&mut self.partial);
        self.send(&rest);
    }

    fn send(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let piece = Piece {
            text: String::from_utf8_lossy(bytes).into_owned(),
            bytes_skipped: self.skipped,
            bytes: bytes.len() as u64,
        };
        match self.pieces.try_send(piece) {
            Ok(()) => self.skipped = 0,
            // A client that stopped listening, or one that is behind, loses the piece. The
            // result line still holds the output.
            Err(TrySendError::Full(_) | TrySendError::Closed(_)) => {
                self.skipped += bytes.len() as u64;
            }
        }
    }
}

/// The bytes of pieces dropped on the way from the session to its client since the last piece
/// that got through.
#[derive(Debug, Default)]
pub(crate) struct Dropped(u64);

impl Dropped {
    /// `piece` with the bytes dropped before it counted in.
    pub(crate) fn counted_into(&self, piece: Piece) -> Piece {
        Piece {
            bytes_skipped: self.0 + piece.bytes_skipped,
            ..piece
        }
    }

    /// Counts `piece`, as `counted_into` gave it, as dropped too.
    pub(crate) fn add(&mut self, piece: &Piece) {
        self.0 = piece.bytes_skipped + piece.bytes;
    }

    /// Starts counting again after a piece got through.
    pub(crate) fn clear(&mut self) {
        self.0 = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken(receiver: &mut Receiver<Piece>) -> Vec<Piece> {
        let mut pieces = Vec::new();
        while let Ok(piece) = receiver.try_recv() {
            pieces.push(piece);
        }
        pieces
    }

    fn piece(text: &str, bytes_skipped: u64) -> Piece {
        Piece {
            text: text.to_owned(),
            bytes_skipped,
            bytes: text.len() as u64,
        }
    }

    #[test]
    fn a_character_split_between_reads_arrives_whole_in_the_later_piece() {
        let (mut live, mut receiver) = LiveOutput::channel(8);
        let snowman = "\u{2603}".as_bytes();
        live.push(&[b'a', snowman[0]]);
        live.push(&snowman[1..]);
        live.push(b"b");

        assert_eq!(
            taken(&mut receiver),
            [piece("a", 0), piece("\u{2603}", 0), piece("b", 0)]
        );
    }

    #[test]
    fn a_character_cut_short_at_the_end_still_arrives() {
        let (mut live, mut receiver) = LiveOutput::channel(8);
        live.push(&[b'a', 0xE2, 0x98]);
        live.finish();

        let cut_short = Piece {
            bytes: 2,
            ..piece("\u{fffd}", 0)
        };
        assert_eq!(taken(&mut receiver), [piece("a", 0), cut_short]);
    }

    #[test]
    fn pieces_that_find_no_room_are_dropped_and_the_next_says_how_many_bytes() {
        let (mut live, mut receiver) = LiveOutput::channel(1);
        live.push(b"first");
        live.push(b"dropped");
        live.push(b"also dropped");
        assert_eq!(taken(&mut receiver), [piece("first", 0)]);

        live.push(b"next");
        live.push(b"after");
        assert_eq!(taken(&mut receiver), [piece("next", 19)]);
        live.push(b"last");
        assert_eq!(taken(&mut receiver), [piece("last", 5)]);
    }

    #[test]
    fn nothing_is_sent_for_an_empty_read() {
        let (mut live, mut receiver) = LiveOutput::channel(8);
        live.push(b"");
        live.finish();

        assert_eq!(taken(&mut receiver), []);
    }

    #[test]
    fn bytes_dropped_on_the_way_to_the_client_are_counted_into_the_next_piece() {
        let mut dropped = Dropped::default();
        let first = dropped.counted_into(piece("abc", 2));
        assert_eq!(first, piece("abc", 2));
        dropped.add(&first);
        let second = dropped.counted_into(piece("de", 4));
        assert_eq!(second, piece("de", 9));
        dropped.add(&second);
        assert_eq!(dropped.counted_into(piece("f", 0)), piece("f", 11));
        dropped.clear();
        assert_eq!(dropped.counted_into(piece("g", 1)), piece("g", 1));
    }

    #[test]
    fn dropped_bytes_are_counted_as_the_command_wrote_them() {
        let (mut live, mut receiver) = LiveOutput::channel(1);
        live.push(b"first");
        live.push(&[0xFF, 0xFE, b'!']);
        assert_eq!(taken(&mut receiver), [piece("first", 0)]);
        live.push(b"x");
        assert_eq!(taken(&mut receiver), [piece("x", 3)]);

        let shown_wider = Piece {
            bytes: 3,
            ..piece("\u{fffd}\u{fffd}\u{fffd}", 0)
        };
        let mut dropped = Dropped::default();
        dropped.add(&shown_wider);
        assert_eq!(dropped.counted_into(piece("z", 0)), piece("z", 3));
    }
}
