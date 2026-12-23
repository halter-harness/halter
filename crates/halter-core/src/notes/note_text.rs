//! What a note may say: one line that looks on the screen as it is stored.

use serde::{Deserialize, Serialize};

/// The most characters a note may have.
pub const MAX_NOTE_CHARACTERS: usize = 300;

/// The text of a note.
///
/// It is one line of 1 to [`MAX_NOTE_CHARACTERS`] characters with no space around it. Every
/// character in it shows on a screen, in the order it is stored, so what the user says yes to is
/// what the model reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct NoteText(String);

/// Why a text can't be a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BadNoteText {
    /// There is nothing in it but space.
    #[error("the note is empty")]
    Empty,
    /// It is longer than a note may be.
    #[error("the note has {characters} characters and the most is {MAX_NOTE_CHARACTERS}")]
    TooLong {
        /// How many characters it has.
        characters: usize,
    },
    /// It is more than one line.
    #[error("a note is one line, and this has more")]
    ManyLines,
    /// It holds a character that a screen does not show or that changes the order of the others.
    #[error(
        "the note holds the character U+{:04X}, which does not show on a screen",
        u32::from(*character)
    )]
    Unseen {
        /// The first such character.
        character: char,
    },
}

impl NoteText {
    /// The note `text` makes, with the space around it taken off, or why it can't be one.
    pub fn new(text: &str) -> Result<NoteText, BadNoteText> {
        let text = text.trim();
        if text.is_empty() {
            return Err(BadNoteText::Empty);
        }
        if text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
            return Err(BadNoteText::ManyLines);
        }
        if let Some(character) = text.chars().find(|character| is_unseen(*character)) {
            return Err(BadNoteText::Unseen { character });
        }
        let characters = text.chars().count();
        if characters > MAX_NOTE_CHARACTERS {
            return Err(BadNoteText::TooLong { characters });
        }
        Ok(NoteText(text.to_owned()))
    }

    /// The text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for NoteText {
    type Error = BadNoteText;

    fn try_from(text: String) -> Result<NoteText, BadNoteText> {
        NoteText::new(&text)
    }
}

impl From<NoteText> for String {
    fn from(text: NoteText) -> String {
        text.0
    }
}

/// Whether a screen shows nothing for `character` where it stands: a control character, one that
/// sets the reading direction, or one with no width that could carry a hidden text.
fn is_unseen(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                // The last of these asks for the coloured form of a sign and is common in text.
                | '\u{fe00}'..='\u{fe0e}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_kept_as_it_is_but_for_the_space_around_it() {
        let text = "Tests need `docker compose up db` first, or they hang. Größe ⚠\u{fe0f} 日本";
        let note = NoteText::new(&format!("  {text}\n")).unwrap();
        assert_eq!(note.as_str(), text);
    }

    #[test]
    fn the_length_is_counted_in_characters() {
        assert!(NoteText::new(&"é".repeat(300)).is_ok());
        assert_eq!(
            NoteText::new(&"é".repeat(301)),
            Err(BadNoteText::TooLong { characters: 301 })
        );
    }

    #[test]
    fn an_empty_text_and_one_of_more_lines_are_refused() {
        assert_eq!(NoteText::new(" \t\n"), Err(BadNoteText::Empty));
        for text in ["a\nb", "a\rb", "a\u{2028}b", "a\u{2029}b"] {
            assert_eq!(NoteText::new(text), Err(BadNoteText::ManyLines), "{text:?}");
        }
    }

    #[test]
    fn a_character_that_does_not_show_is_refused_by_name() {
        // A tab, an escape, a C1 control, a reversed order, a mark, a zero width space, a byte
        // order mark, a variation and two letters of the hidden tag alphabet.
        for character in [
            '\t',
            '\u{1b}',
            '\u{9b}',
            '\u{202e}',
            '\u{2066}',
            '\u{200f}',
            '\u{200b}',
            '\u{feff}',
            '\u{fe01}',
            '\u{e0041}',
            '\u{e0100}',
        ] {
            let text = format!("drop{character}it");
            assert_eq!(
                NoteText::new(&text),
                Err(BadNoteText::Unseen { character }),
                "{character:?}"
            );
        }
        assert_eq!(
            NoteText::new("a\u{202e}b").unwrap_err().to_string(),
            "the note holds the character U+202E, which does not show on a screen"
        );
    }

    #[test]
    fn a_stored_text_is_checked_when_it_is_read() {
        let read = |json: &str| serde_json::from_str::<NoteText>(json);
        assert_eq!(read(r#""Use tabs.""#).unwrap().as_str(), "Use tabs.");
        assert!(read(r#""Use\ntabs.""#).is_err());
    }
}
