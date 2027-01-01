//! Which marks the terminal can show: Halter's own, or plain ASCII stand-ins when its locale
//! isn't UTF-8.

use ratatui::buffer::Buffer;

/// The marks the screen may use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Glyphs {
    /// Halter's own marks, as a UTF-8 locale shows.
    #[default]
    Unicode,
    /// Plain ASCII stand-ins for the marks, for a locale that isn't UTF-8.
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

    /// `text` as these characters allow: unchanged, or with each of Halter's marks replaced by
    /// its plain stand-in. Other text, such as a path or a reply, is left as written, so a
    /// command printed for copying still names the same folder.
    pub(crate) fn text(self, text: String) -> String {
        match self {
            Glyphs::Unicode => text,
            Glyphs::Plain => text
                .chars()
                .map(|character| stand_in(character).unwrap_or(character))
                .collect(),
        }
    }

    /// Replaces each of Halter's marks in `buffer` with its plain stand-in, when these
    /// characters need it. Every mark and stand-in is one cell wide.
    pub(crate) fn cells(self, buffer: &mut Buffer) {
        match self {
            Glyphs::Unicode => {}
            Glyphs::Plain => {
                for cell in &mut buffer.content {
                    let mut characters = cell.symbol().chars();
                    if let (Some(mark), None) = (characters.next(), characters.next())
                        && let Some(plain) = stand_in(mark)
                    {
                        cell.set_char(plain);
                    }
                }
            }
        }
    }
}

/// The plain stand-in for one of Halter's marks, one column wide like the mark, or none for
/// any other character.
fn stand_in(character: char) -> Option<char> {
    let plain = match character {
        '┃' | '│' => '|',
        '┆' => ':',
        '●' | '◆' | '•' => '*',
        '◇' | '◈' | '◐' => 'o',
        '±' => '%',
        '↳' | '→' | '❯' | '›' | '▸' => '>',
        '←' | '↶' | '‹' => '<',
        '✓' | '↓' | '▾' => 'v',
        '✗' => 'x',
        '…' | '⋯' => '~',
        '−' | '─' | '╸' | '▪' => '-',
        '━' | '═' | '≡' => '=',
        '╰' => '`',
        '┬' | '┼' | '┴' | '├' | '┤' | '┌' | '┐' | '└' | '┘' => '+',
        '·' => '.',
        '⌃' | '↑' => '^',
        '⇧' => 'S',
        '⧉' | '◫' | '▤' => '#',
        _ => return None,
    };
    Some(plain)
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
            marks::PART,
            marks::PART_LIVE,
            marks::REPLY,
            marks::EDIT,
            marks::TOOL,
            marks::CHECK,
            marks::MESSAGE,
            marks::REWOUND,
            marks::PASSED,
            marks::FAILED,
            marks::FOLDED,
            marks::GAP,
            marks::REMOVED,
            marks::RULE,
            marks::END,
            marks::HALTER,
            marks::PICTURE,
            marks::PAGE,
            marks::METER,
            marks::METER_HALF,
            marks::CHOSEN,
        ] {
            let plain = Glyphs::Plain.text(mark.to_owned());
            assert!(plain.is_ascii(), "{mark} became {plain}");
            assert_eq!(plain.len(), mark.chars().count(), "{mark} became {plain}");
        }
        assert_eq!(
            Glyphs::Plain.text("\u{1b}[1m● done · 2 s\u{1b}[0m".to_owned()),
            "\u{1b}[1m* done . 2 s\u{1b}[0m"
        );
        // A list item's bullet, from a reply.
        assert_eq!(Glyphs::Plain.text("• one".to_owned()), "* one");
        // Words and paths are left as written.
        assert_eq!(
            Glyphs::Plain.text("--session-dir /Users/josé/日本".to_owned()),
            "--session-dir /Users/josé/日本"
        );
        // The start screen's table and the Mac's key names.
        assert_eq!(
            Glyphs::Plain.text("┌┬┐├┼┤└┴┘ ⌃↑↓⇧←→".to_owned()),
            "+++++++++ ^^vS<>"
        );
        assert_eq!(Glyphs::Unicode.text("● done".to_owned()), "● done");
    }

    #[test]
    fn a_plain_buffer_swaps_the_marks_and_keeps_other_characters() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 8, 1));
        buffer.set_string(0, 0, "│日●é", ratatui::style::Style::new());

        Glyphs::Plain.cells(&mut buffer);

        let symbols: String = buffer
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        assert_eq!(symbols, "|日 *é   ");
        let mut untouched = Buffer::empty(Rect::new(0, 0, 2, 1));
        untouched.set_string(0, 0, "●", ratatui::style::Style::new());
        Glyphs::Unicode.cells(&mut untouched);
        assert_eq!(untouched.content[0].symbol(), "●");
    }
}
