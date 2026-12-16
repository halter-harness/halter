//! Which characters the terminal can show: every one, or only plain ASCII when its locale isn't
//! UTF-8, where each mark has a plain stand-in.

use ratatui::buffer::Buffer;

/// The characters the screen may use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Glyphs {
    /// Any character, as a UTF-8 locale shows.
    #[default]
    Unicode,
    /// Plain ASCII only, for a locale that isn't UTF-8.
    Plain,
}

impl Glyphs {
    /// The characters the locale in `LC_ALL`, `LC_CTYPE` and `LANG` shows. The first of them
    /// that is set and not empty decides, as it does for other programs, and none at all is the
    /// C locale, which is ASCII.
    pub(crate) fn from_locale(
        lc_all: Option<&str>,
        lc_ctype: Option<&str>,
        lang: Option<&str>,
    ) -> Self {
        let locale = [lc_all, lc_ctype, lang]
            .into_iter()
            .flatten()
            .find(|value| !value.is_empty())
            .unwrap_or("C")
            .to_ascii_uppercase();
        if locale.contains("UTF-8") || locale.contains("UTF8") {
            Glyphs::Unicode
        } else {
            Glyphs::Plain
        }
    }

    /// `text` as these characters allow: unchanged, or with each character past ASCII
    /// replaced by its plain stand-in. Escape codes are ASCII, so they pass through.
    pub(crate) fn text(self, text: String) -> String {
        match self {
            Glyphs::Unicode => text,
            Glyphs::Plain => text
                .chars()
                .map(|character| {
                    if character.is_ascii() {
                        character
                    } else {
                        stand_in(character)
                    }
                })
                .collect(),
        }
    }

    /// Makes every cell of `buffer` one these characters allow. A character two cells wide
    /// becomes one stand-in, and the cell after it stays blank, as it already is.
    pub(crate) fn cells(self, buffer: &mut Buffer) {
        match self {
            Glyphs::Unicode => {}
            Glyphs::Plain => {
                for cell in &mut buffer.content {
                    let symbol = cell.symbol();
                    if !symbol.is_ascii() {
                        let first = symbol.chars().next().map_or('?', stand_in);
                        cell.set_char(first);
                    }
                }
            }
        }
    }
}

/// The plain stand-in for a character past ASCII, one column wide like the marks it stands for.
fn stand_in(character: char) -> char {
    match character {
        '┃' | '│' => '|',
        '┆' => ':',
        '●' | '◆' => '*',
        '±' => '%',
        '↳' | '→' => '>',
        '←' => '<',
        '✓' | '↓' => 'v',
        '✗' => 'x',
        '…' | '⋯' => '~',
        '−' | '─' | '╸' => '-',
        '━' | '═' => '=',
        '╰' => '`',
        '┬' | '┼' | '┴' | '├' | '┤' | '┌' | '┐' | '└' | '┘' => '+',
        '·' => '.',
        '⌃' | '↑' => '^',
        '⇧' => 'S',
        _ => '?',
    }
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;
    use crate::ui::theme::marks;

    #[test]
    fn the_first_locale_variable_that_is_set_decides() {
        let glyphs = Glyphs::from_locale;
        assert_eq!(glyphs(None, None, Some("en_GB.UTF-8")), Glyphs::Unicode);
        assert_eq!(glyphs(None, None, Some("en_US.utf8")), Glyphs::Unicode);
        assert_eq!(glyphs(Some("C"), None, Some("en_GB.UTF-8")), Glyphs::Plain);
        assert_eq!(
            glyphs(Some(""), Some("C.UTF-8"), Some("C")),
            Glyphs::Unicode
        );
        assert_eq!(glyphs(None, Some("POSIX"), None), Glyphs::Plain);
        assert_eq!(glyphs(None, None, Some("de_DE.ISO-8859-1")), Glyphs::Plain);
        assert_eq!(glyphs(None, None, None), Glyphs::Plain);
    }

    #[test]
    fn every_mark_has_a_plain_stand_in_and_text_keeps_its_ascii() {
        for mark in [
            marks::BAR,
            marks::RAIL,
            marks::RAIL_RUNNING,
            marks::REPLY,
            marks::EDIT,
            marks::MESSAGE,
            marks::PASSED,
            marks::FAILED,
            marks::FOLDED,
            marks::GAP,
            marks::REMOVED,
            marks::END,
            marks::HALTER,
            marks::METER,
            marks::METER_HALF,
        ] {
            let plain = Glyphs::Plain.text(mark.to_owned());
            assert!(
                plain.is_ascii() && !plain.contains('?'),
                "{mark} became {plain}"
            );
            assert_eq!(plain.len(), mark.chars().count(), "{mark} became {plain}");
        }
        assert_eq!(
            Glyphs::Plain.text("\u{1b}[1m● done · 2 s\u{1b}[0m".to_owned()),
            "\u{1b}[1m* done . 2 s\u{1b}[0m"
        );
        assert_eq!(Glyphs::Plain.text("日本".to_owned()), "??");
        // The start screen's table and the Mac's key names.
        assert_eq!(
            Glyphs::Plain.text("┌┬┐├┼┤└┴┘ ⌃↑↓⇧←→".to_owned()),
            "+++++++++ ^^vS<>"
        );
        assert_eq!(Glyphs::Unicode.text("● done".to_owned()), "● done");
    }

    #[test]
    fn a_plain_buffer_holds_only_ascii_with_a_wide_character_kept_one_cell() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 1));
        buffer.set_string(0, 0, "│日●x", ratatui::style::Style::new());

        Glyphs::Plain.cells(&mut buffer);

        let symbols: String = buffer
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert_eq!(symbols, "|? *x   ");
        let mut untouched = Buffer::empty(Rect::new(0, 0, 2, 1));
        untouched.set_string(0, 0, "●", ratatui::style::Style::new());
        Glyphs::Unicode.cells(&mut untouched);
        assert_eq!(untouched.content[0].symbol(), "●");
    }
}
