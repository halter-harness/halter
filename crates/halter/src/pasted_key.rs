//! An API key while the user types or pastes it.

use std::fmt;

/// A key that no store has yet. Its `Debug` output does not show it.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct PastedKey(String);

impl PastedKey {
    /// `text` as it was pasted, without the space around it.
    pub(crate) fn pasted(text: &str) -> PastedKey {
        PastedKey(text.trim().to_owned())
    }

    /// The key itself, to be sent to its owner and to be stored, and for nothing else.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    pub(crate) fn push(&mut self, letter: char) {
        self.0.push(letter);
    }

    pub(crate) fn pop(&mut self) {
        self.0.pop();
    }

    /// How many characters it has.
    pub(crate) fn length(&self) -> usize {
        self.0.chars().count()
    }

    /// Whether it can be a key: some visible ASCII and nothing else.
    pub(crate) fn can_be_a_key(&self) -> bool {
        !self.0.is_empty() && self.0.chars().all(|letter| letter.is_ascii_graphic())
    }
}

impl fmt::Debug for PastedKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PastedKey(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_hides_the_key() {
        let key = PastedKey::pasted(" made-up-key\n");
        assert_eq!(key.expose(), "made-up-key");
        assert_eq!(format!("{key:?}"), "PastedKey(hidden)");
    }

    #[test]
    fn only_one_word_of_visible_ascii_can_be_a_key() {
        assert!(PastedKey::pasted("sk-made_up/1").can_be_a_key());
        for wrong in ["", "  ", "two words", "one\ntwo", "clé", "bell\u{7}"] {
            assert!(!PastedKey::pasted(wrong).can_be_a_key(), "{wrong:?}");
        }
    }
}
