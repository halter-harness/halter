//! The list of keys that `?` and /help show in place of the conversation.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, wrap};
use crate::ui::key_names::KeyNames;
use crate::ui::theme::Theme;

/// The columns a key's name takes, its gap included.
const KEY_WIDTH: usize = 15;

/// The columns one of the two side-by-side lists takes.
const COLUMN_WIDTH: usize = 45;

/// The columns that stay empty at the end of a side-by-side list, so its words never touch the
/// keys of the next.
const COLUMN_GAP: usize = 3;

/// A heading and the keys under it.
struct Section {
    heading: &'static str,
    keys: Vec<(String, &'static str)>,
}

/// The sections of the left list: writing, and what works while Halter works.
fn writing_sections(keys: &KeyNames) -> Vec<Section> {
    vec![
        Section {
            heading: "Writing",
            keys: vec![
                (keys.send.to_owned(), "send your prompt"),
                (keys.new_line.to_owned(), "start a new line"),
                (
                    keys.shift_send.to_owned(),
                    "start a new line, if your terminal supports it",
                ),
                ("↑ ↓".to_owned(), "recall an earlier prompt"),
                (keys.editor.to_owned(), "write in your editor"),
                ("/".to_owned(), "list the commands"),
                ("@".to_owned(), "add a file, such as a picture or a PDF"),
                (
                    keys.paste_picture.to_owned(),
                    "add the picture on the clipboard",
                ),
                ("tab".to_owned(), "complete a command or a file's name"),
                (
                    keys.switch_mode.to_owned(),
                    "switch between ask and allow mode",
                ),
                (
                    format!("{} {}", keys.escape, keys.escape),
                    "rewind, if nothing is typed",
                ),
            ],
        },
        Section {
            heading: "While Halter works",
            keys: vec![
                (keys.send.to_owned(), "add a message"),
                (format!("{} {}", keys.escape, keys.escape), "stop the run"),
                (keys.stop.to_owned(), "stop the run with one press"),
            ],
        },
    ]
}

/// The sections of the right list: reading the conversation, and leaving.
fn reading_sections(keys: &KeyNames) -> Vec<Section> {
    vec![
        Section {
            heading: "Reading",
            keys: vec![
                (keys.view.to_owned(), "show more or less of the work"),
                ("tab".to_owned(), "choose a row, to open or copy it"),
                ("▸".to_owned(), "click to open that row"),
                (keys.wheel.to_owned(), "scroll"),
                (keys.page.to_owned(), "scroll by a page"),
                (keys.newest.to_owned(), "go to the newest line"),
                (keys.pager.to_owned(), "open the conversation in your pager"),
                (keys.send.to_owned(), "read the digest, if nothing is typed"),
                (keys.copy.to_owned(), "copy the latest reply"),
                (
                    keys.open_picture.to_owned(),
                    "open the newest picture or page",
                ),
                ("drag".to_owned(), "select and copy text"),
                ("⧉".to_owned(), "click it to copy the text beside it"),
                (keys.redraw.to_owned(), "redraw the screen"),
                ("?".to_owned(), "show this list"),
            ],
        },
        Section {
            heading: "Leaving",
            keys: vec![
                (keys.quit.to_owned(), "quit, if nothing is typed"),
                (
                    format!("{} {}", keys.stop, keys.stop),
                    "quit, if nothing runs or is typed",
                ),
                ("/quit".to_owned(), "quit"),
            ],
        },
    ]
}

/// The key list for a window `width` columns wide: two lists side by side where they fit,
/// and else one under the other.
pub(crate) fn key_list_lines(width: usize, keys: &KeyNames, theme: &Theme) -> Vec<Line<'static>> {
    let indent = Span::raw(" ".repeat(TEXT_START));
    let mut lines = vec![
        Line::from(vec![
            indent.clone(),
            Span::styled("Keys", Style::new().add_modifier(Modifier::BOLD)),
        ]),
        Line::default(),
    ];
    let side_by_side = TEXT_START + 2 * COLUMN_WIDTH + MARGIN <= width;
    if side_by_side {
        let words_width = COLUMN_WIDTH - KEY_WIDTH - COLUMN_GAP;
        let left = column(&writing_sections(keys), words_width, theme);
        let right = column(&reading_sections(keys), words_width, theme);
        let rows = left.len().max(right.len());
        for row in 0..rows {
            let mut spans = vec![indent.clone()];
            let left_spans = left.get(row).cloned().unwrap_or_default();
            let used: usize = left_spans.iter().map(Span::width).sum();
            spans.extend(left_spans);
            spans.push(Span::raw(" ".repeat(COLUMN_WIDTH.saturating_sub(used))));
            spans.extend(right.get(row).cloned().unwrap_or_default());
            lines.push(Line::from(spans));
        }
    } else {
        let words_width = width.saturating_sub(TEXT_START + KEY_WIDTH + MARGIN).max(1);
        let mut sections = writing_sections(keys);
        sections.extend(reading_sections(keys));
        for spans in column(&sections, words_width, theme) {
            let mut row = vec![indent.clone()];
            row.extend(spans);
            lines.push(Line::from(row));
        }
    }
    lines
}

/// One list as rows of spans: each heading, then each key with its words wrapped to
/// `words_width` columns, with two empty rows after each section but the last.
fn column(sections: &[Section], words_width: usize, theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let heading = Style::new().fg(theme.amber).add_modifier(Modifier::BOLD);
    let key = Style::new().add_modifier(Modifier::BOLD);
    let words = Style::new().fg(theme.quiet);
    let mut rows = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        if index > 0 {
            rows.extend([Vec::new(), Vec::new()]);
        }
        rows.push(vec![Span::styled(section.heading, heading)]);
        rows.push(Vec::new());
        for (name, what) in &section.keys {
            let gap = KEY_WIDTH.saturating_sub(display_width(name)).max(1);
            let mut wrapped = wrap(what, words_width).into_iter();
            let first = wrapped.next().unwrap_or_default();
            rows.push(vec![
                Span::styled(name.clone(), key),
                Span::raw(" ".repeat(gap)),
                Span::styled(first, words),
            ]);
            for more in wrapped {
                rows.push(vec![
                    Span::raw(" ".repeat(KEY_WIDTH)),
                    Span::styled(more, words),
                ]);
            }
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::key_names::{MAC, OTHER};
    use crate::ui::theme::DARK;

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|line| line.to_string().trim_end().to_owned())
            .collect()
    }

    #[test]
    fn a_wide_window_shows_the_two_lists_side_by_side() {
        let rows = text(&key_list_lines(100, &MAC, &DARK));

        assert_eq!(
            rows[2],
            format!("{}Writing{}Reading", " ".repeat(6), " ".repeat(38))
        );
        assert!(
            rows.iter().any(|row| row.contains("return         send")
                && row.contains("⌃O             show more")),
            "{rows:#?}"
        );
        assert!(rows.iter().all(|row| display_width(row) <= 100 - MARGIN));
        // The words of the left list never touch the keys of the right one.
        let before_the_right = TEXT_START + COLUMN_WIDTH - 1;
        assert!(
            rows.iter()
                .all(|row| row.chars().nth(before_the_right).is_none_or(|c| c == ' ')),
            "{rows:#?}"
        );
    }

    #[test]
    fn the_two_lists_go_side_by_side_from_99_columns() {
        let side_by_side = |width| {
            text(&key_list_lines(width, &MAC, &DARK))
                .iter()
                .any(|row| row.contains("Writing") && row.contains("Reading"))
        };

        assert!(side_by_side(99));
        assert!(!side_by_side(98));
    }

    #[test]
    fn a_narrow_window_shows_one_list_under_the_other() {
        let rows = text(&key_list_lines(60, &OTHER, &DARK));

        let writing = rows.iter().position(|row| row.trim() == "Writing");
        let reading = rows.iter().position(|row| row.trim() == "Reading");
        assert!(writing < reading, "{rows:#?}");
        assert!(
            rows.iter()
                .any(|row| row.trim() == "shift+enter    start a new line, if your terminal")
        );
        assert!(
            rows.iter().all(|row| display_width(row) <= 60 - MARGIN),
            "{rows:#?}"
        );
    }

    #[test]
    fn long_words_wrap_under_their_own_column() {
        let rows = text(&key_list_lines(100, &MAC, &DARK));

        let first = rows
            .iter()
            .position(|row| row.contains("start a new line, if your"))
            .expect("the shift key's row is listed");
        assert_eq!(
            &rows[first + 1][..TEXT_START + KEY_WIDTH],
            " ".repeat(TEXT_START + KEY_WIDTH)
        );
        assert!(
            rows[first + 1]
                .trim_start()
                .starts_with("terminal supports it")
        );
    }
}
