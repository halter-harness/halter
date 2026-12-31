//! The parts of a message that the user pasted, which count as nobody's words.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What stands for a pasted part where the user's own words are read. It is one word, which counts as
/// none of a quote's.
const PLACEHOLDER: &str = "[pasted-text]";

/// Whether `word`, folded, stands for a pasted part, with its brackets or without.
pub(crate) fn is_for_a_paste(word: &str) -> bool {
    word.contains(PLACEHOLDER.trim_matches(['[', ']']))
}

/// Where a long paste stands in the text of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PastedPart {
    /// The byte of the text that it starts at.
    pub start: usize,
    /// The byte of the text after its last.
    pub end: usize,
}

/// `text` with a placeholder for each of its `pasted` parts, which are in their order and don't
/// overlap. Whoever wrote a long paste, the user can't be held to have asked for what it says.
///
/// Parts that don't fit the text leave none of it, since what is the user's own is then unknown.
pub(crate) fn without_pasted(text: &str, pasted: &[PastedPart]) -> String {
    let mut own = String::new();
    let mut from = 0;
    for part in pasted {
        let Some(before) = text.get(from..part.start) else {
            return PLACEHOLDER.to_owned();
        };
        if text.get(part.start..part.end).is_none() {
            return PLACEHOLDER.to_owned();
        }
        own.push_str(before);
        own.push_str(PLACEHOLDER);
        from = part.end;
    }
    own.push_str(&text[from..]);
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(start: usize, end: usize) -> PastedPart {
        PastedPart { start, end }
    }

    #[test]
    fn each_pasted_part_leaves_only_its_placeholder() {
        let text = "Fix é: AAAA and BB.";
        assert_eq!(without_pasted(text, &[]), text);
        assert_eq!(
            without_pasted(text, &[part(8, 12), part(17, 19)]),
            "Fix é: [pasted-text] and [pasted-text]."
        );
        assert_eq!(without_pasted("AAAA", &[part(0, 4)]), PLACEHOLDER);
    }

    #[test]
    fn parts_that_do_not_fit_leave_none_of_the_text() {
        let text = "Fix é: AAAA";
        for wrong in [
            vec![part(8, 99)],
            vec![part(5, 8)],
            vec![part(0, 5)],
            vec![part(8, 12), part(9, 12)],
            vec![part(9, 8)],
        ] {
            assert_eq!(without_pasted(text, &wrong), PLACEHOLDER, "{wrong:?}");
        }
    }
}
