//! Keys and what each of them does, as the screen's rows show them.

use ratatui::style::Style;
use ratatui::text::Span;

use crate::ui::item_lines::display_width;
use crate::ui::theme::Theme;

/// The columns between a key's words and the next key in the same row, and between a key and its
/// words where each key has a row of its own.
pub(crate) const KEY_GAP: usize = 3;

/// A key and what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyHint {
    /// The key, as the keyboard labels it.
    pub(crate) key: String,
    /// What it does, in words that follow the key, such as `scroll`.
    pub(crate) does: String,
}

impl KeyHint {
    /// The hint that `key` does this.
    pub(crate) fn new(key: impl Into<String>, does: impl Into<String>) -> KeyHint {
        KeyHint {
            key: key.into(),
            does: does.into(),
        }
    }

    fn width(&self) -> usize {
        display_width(&self.key) + 1 + display_width(&self.does)
    }

    /// The key and its words with `gap` columns between.
    fn spans(&self, gap: usize, theme: &Theme) -> [Span<'static>; 3] {
        [
            Span::styled(self.key.clone(), Style::new().fg(theme.text)),
            Span::raw(" ".repeat(gap)),
            Span::styled(self.does.clone(), Style::new().fg(theme.quiet)),
        ]
    }
}

/// One row for each of `hints`, with their words starting in the same column.
pub(crate) fn one_to_a_row(hints: &[KeyHint], theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let widest = hints.iter().map(|hint| display_width(&hint.key)).max();
    let widest = widest.unwrap_or(0);
    hints
        .iter()
        .map(|hint| {
            let gap = widest - display_width(&hint.key) + KEY_GAP;
            hint.spans(gap, theme).to_vec()
        })
        .collect()
}

/// `hints` side by side, in as few rows of `room` columns as they take. A hint wider than that
/// has a row of its own.
pub(crate) fn side_by_side(
    hints: &[KeyHint],
    room: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut used = 0;
    for hint in hints {
        match rows.last_mut() {
            Some(row) if used + KEY_GAP + hint.width() <= room => {
                used += KEY_GAP + hint.width();
                row.push(Span::raw(" ".repeat(KEY_GAP)));
                row.extend(hint.spans(1, theme));
            }
            _ => {
                used = hint.width();
                rows.push(hint.spans(1, theme).to_vec());
            }
        }
    }
    rows
}

/// The first of `hints` that fit side by side in `room` columns, which can be none.
pub(crate) fn first_that_fit(hints: &[KeyHint], room: usize, theme: &Theme) -> Vec<Span<'static>> {
    side_by_side(hints, room, theme)
        .into_iter()
        .next()
        .filter(|row| row.iter().map(Span::width).sum::<usize>() <= room)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    fn hints() -> [KeyHint; 3] {
        [
            KeyHint::new("return", "send"),
            KeyHint::new("?", "all keys"),
            KeyHint::new("⌃J", "new line"),
        ]
    }

    fn text(rows: &[Vec<Span>]) -> Vec<String> {
        rows.iter()
            .map(|row| row.iter().map(|span| span.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn keys_with_a_row_each_line_their_words_up() {
        assert_eq!(
            text(&one_to_a_row(&hints(), &DARK)),
            ["return   send", "?        all keys", "⌃J       new line"]
        );
    }

    #[test]
    fn a_key_goes_to_the_next_row_when_the_last_has_no_room_for_it() {
        let rows = |room| text(&side_by_side(&hints(), room, &DARK));
        assert_eq!(rows(38), ["return send   ? all keys   ⌃J new line"]);
        assert_eq!(rows(37), ["return send   ? all keys", "⌃J new line"]);
        assert_eq!(rows(1), ["return send", "? all keys", "⌃J new line"]);
    }

    #[test]
    fn the_last_keys_go_first_when_not_all_fit() {
        let row = |room| text(&[first_that_fit(&hints(), room, &DARK)]).join("");
        assert_eq!(row(24), "return send   ? all keys");
        assert_eq!(row(23), "return send");
        assert_eq!(row(11), "return send");
        assert_eq!(row(10), "");
    }

    #[test]
    fn a_key_stands_out_from_its_words() {
        let row = &one_to_a_row(&hints(), &DARK)[0];
        assert_eq!(row[0].style.fg, Some(DARK.text));
        assert_eq!(row[2].style.fg, Some(DARK.quiet));
    }
}
