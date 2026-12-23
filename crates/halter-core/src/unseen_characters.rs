//! The characters of a text that a screen does not show, which could hide words from a person.

use std::fmt::Write as _;

/// The first character of `text` that a screen shows nothing for where it stands.
pub(crate) fn first_unseen(text: &str) -> Option<char> {
    let mut characters = with_whether_unseen(text);
    characters.find_map(|(character, unseen)| unseen.then_some(character))
}

/// `text` with each character that a screen shows nothing for written out, such as `\u{200b}`, so
/// what a person reads is all there is. Line breaks and tabs stay as they are.
#[must_use]
pub fn with_unseen_written_out(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for (character, unseen) in with_whether_unseen(text) {
        if unseen && !matches!(character, '\n' | '\t') {
            // Writing to a String cannot fail.
            let _ = write!(shown, "\\u{{{:x}}}", u32::from(character));
        } else {
            shown.push(character);
        }
    }
    shown
}

/// Each character of `text`, and whether a screen shows nothing for it where it stands.
fn with_whether_unseen(text: &str) -> impl Iterator<Item = (char, bool)> {
    let before = std::iter::once(None).chain(text.chars().map(Some));
    text.chars().zip(before).map(|(character, before)| {
        let unseen = match character {
            // It asks for the coloured form of the sign before it, and shows nothing after
            // anything else.
            '\u{fe0f}' => !before.is_some_and(has_coloured_form),
            other => is_unseen(other),
        };
        (character, unseen)
    })
}

/// Whether `character` lies where the signs with a coloured form do.
fn has_coloured_form(character: char) -> bool {
    matches!(
        character,
        '©' | '®' | '\u{2010}'..='\u{2bff}' | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}'
            | '\u{1f000}'..='\u{1faff}'
    ) && !is_unseen(character)
}

/// Whether a screen shows nothing for `character`, wherever it stands: a control character, one
/// that sets the reading direction, one with no width that could carry a hidden text, or a space
/// that looks like the ordinary one.
pub fn is_unseen(character: char) -> bool {
    character.is_control()
        || (character.is_whitespace() && !matches!(character, ' ' | '\u{3000}'))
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
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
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
    fn what_a_screen_does_not_show_is_written_out_and_the_rest_stays() {
        assert_eq!(
            with_unseen_written_out("a\u{e0101}b\u{fe0f} \u{3164}\u{202e}c\u{1b}[2J\u{a0}\n\td"),
            "a\\u{e0101}b\\u{fe0f} \\u{3164}\\u{202e}c\\u{1b}[2J\\u{a0}\n\td"
        );
        let plain = "Café ❤\u{fe0f}, 日本\u{3000}語.";
        assert_eq!(with_unseen_written_out(plain), plain);
    }
}
