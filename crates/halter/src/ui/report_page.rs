//! The page /report shows in place of the conversation: what happened in the session, one fact to a
//! row, each of which opens the conversation where it happened.

use std::ops::Range;

use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::report_text::{ReportRow, ReportText};
use crate::ui::file_differences::said;
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, plain, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::notes_page::marked;
use crate::ui::step_lines::cut;
use crate::ui::theme::Theme;

/// The columns that the number of a row's line takes, with the empty ones after it.
const NUMBER_WIDTH: usize = 9;

/// The empty columns between what a row quotes and what Halter says of it.
const GAP: usize = 3;

/// The most rows of the screen that a quoted text takes. Enter shows it whole, in the conversation or in
/// the pager.
const MOST_QUOTED_ROWS: usize = 6;

/// The report and the row the user is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportPage {
    report: ReportText,
    /// Which row the keys act on, counted through all blocks.
    chosen: usize,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To open the conversation at this line of the record.
    Open(u64),
    /// To read this text, which the conversation doesn't show.
    Read(String),
    /// To open a row that comes from no one line.
    NoOneLine,
}

impl ReportPage {
    /// The page on its first row.
    pub(crate) fn new(report: ReportText) -> ReportPage {
        ReportPage { report, chosen: 0 }
    }

    /// Takes in the report with what the snapshots say. The user stays on the row they are on.
    pub(crate) fn told(&mut self, report: ReportText) {
        let row = self.rows().nth(self.chosen).cloned();
        self.report = report;
        // Files can have joined above it.
        let same = self.rows().position(|other| Some(other) == row.as_ref());
        self.chosen = same.unwrap_or(self.chosen).min(self.last_row());
    }

    fn rows(&self) -> impl Iterator<Item = &ReportRow> {
        self.report.blocks.iter().flat_map(|block| &block.rows)
    }

    fn last_row(&self) -> usize {
        self.rows().count().saturating_sub(1)
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(self.last_row()),
            KeyCode::Enter => {
                let row = self.rows().nth(self.chosen);
                return match row {
                    Some(row) if row.is_only_here => Asked::Read(row.quoted.clone()),
                    row => row
                        .and_then(|row| row.seq)
                        .map_or(Asked::NoOneLine, Asked::Open),
                };
            }
            _ => {}
        }
        Asked::Nothing
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(&self, keys: &KeyNames) -> [KeyHint; 3] {
        let is_only_here = self
            .rows()
            .nth(self.chosen)
            .is_some_and(|row| row.is_only_here);
        let send = if is_only_here {
            "read all of it"
        } else {
            "open the conversation there"
        };
        [
            KeyHint::new("↑ ↓", "choose"),
            KeyHint::new(keys.send, send),
            KeyHint::new(keys.escape, "go back"),
        ]
    }

    /// The page's lines for a window `width` columns wide, which of them are the chosen row's and how
    /// many stand above the first row.
    pub(crate) fn lines(
        &self,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let quiet = Style::new().fg(theme.quiet);
        let mut lines = said("Report on this session", width, bold);
        lines.extend(said(&self.report.summary, width, quiet));
        let mut chosen_lines = 0..0;
        let mut above_the_first = 0;
        let mut index = 0;
        for (number, block) in self.report.blocks.iter().enumerate() {
            // Two empty lines part the blocks.
            let before = if number == 0 { 1 } else { 2 };
            lines.resize(lines.len() + before, Line::default());
            lines.extend(said(block.heading, width, bold));
            lines.push(Line::default());
            if number == 0 {
                above_the_first = lines.len();
            }
            for row in &block.rows {
                let start = lines.len();
                let is_chosen = index == self.chosen;
                lines.extend(marked(
                    row_lines(row, width, theme),
                    is_chosen,
                    width,
                    theme,
                ));
                if is_chosen {
                    chosen_lines = start..lines.len();
                }
                index += 1;
            }
        }
        (lines, chosen_lines, above_the_first)
    }
}

/// The rows of the screen for one row of the report: the number of its line, what it quotes, and what
/// Halter says of it, beside that where both fit and else below.
fn row_lines(row: &ReportRow, width: usize, theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let text = Style::new().fg(theme.text);
    let quiet = Style::new().fg(theme.quiet);
    let room = width
        .saturating_sub(TEXT_START + NUMBER_WIDTH + MARGIN)
        .max(1);
    let mut quoted = quoted_rows(&row.quoted, room);
    let words = if row.words.is_empty() {
        Vec::new()
    } else {
        wrap(&plain(&row.words), room)
    };
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    if let ([one], [said]) = (&quoted[..], &words[..])
        && display_width(one) + GAP + display_width(said) <= room
    {
        rows.push(vec![
            Span::styled(quoted.remove(0), text),
            Span::raw(" ".repeat(GAP)),
            Span::styled(said.clone(), quiet),
        ]);
    } else {
        rows.extend(quoted.into_iter().map(|row| vec![Span::styled(row, text)]));
        rows.extend(words.into_iter().map(|row| vec![Span::styled(row, quiet)]));
    }
    let number = row.seq.map_or_else(String::new, |seq| format!("#{seq}"));
    let numbers = std::iter::once(number).chain(std::iter::repeat(String::new()));
    let numbered = rows.into_iter().zip(numbers).map(|(mut spans, number)| {
        let number = format!("{number:<width$}", width = NUMBER_WIDTH - 1);
        spans.insert(0, Span::styled(format!("{number} "), quiet));
        spans
    });
    numbered.collect()
}

/// The first rows of a quoted text, `room` columns wide.
fn quoted_rows(quoted: &str, room: usize) -> Vec<String> {
    if quoted.is_empty() {
        return Vec::new();
    }
    let mut rows = wrap(&plain(quoted), room);
    if rows.len() > MOST_QUOTED_ROWS {
        rows.truncate(MOST_QUOTED_ROWS);
        if let Some(last) = rows.last_mut() {
            // The mark of a text that goes on needs a column.
            last.push_str(&" ".repeat(room));
            *last = cut(last, room);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report_text::ReportBlock;
    use crate::ui::theme::DARK;

    #[test]
    fn the_user_stays_on_their_row_when_files_join_above_it() {
        let row = |words: &&str| ReportRow {
            words: (*words).to_owned(),
            ..ReportRow::default()
        };
        let report = |rows: &[&str]| ReportText {
            session_id: "0193f2a1".to_owned(),
            summary: String::new(),
            blocks: vec![ReportBlock {
                heading: "Changed",
                rows: rows.iter().map(row).collect(),
            }],
        };
        let mut page = ReportPage::new(report(&["one", "two", "three"]));
        page.take_key(KeyCode::Down);
        let (lines, chosen, above) = page.lines(60, &DARK);
        assert!(lines[above].to_string().contains("one"));
        assert!(lines[chosen.start].to_string().contains("two"));

        page.told(report(&["one", "a.rs", "b.rs", "two", "three"]));
        assert_eq!(page.chosen, 3);

        // The row is gone, so the page stays as far down as it was, or on its last row.
        page.told(report(&["one", "a.rs"]));
        assert_eq!(page.chosen, 1);
    }

    #[test]
    fn what_halter_says_goes_beside_the_quote_only_where_both_fit() {
        let row = ReportRow {
            quoted: "make test".to_owned(),
            words: "Exit 2.".to_owned(),
            ..ReportRow::default()
        };
        let both = "make test".len() + GAP + "Exit 2.".len();
        let width = TEXT_START + NUMBER_WIDTH + MARGIN + both;
        assert_eq!(row_lines(&row, width, &DARK).len(), 1);
        assert_eq!(row_lines(&row, width - 1, &DARK).len(), 2);
    }

    #[test]
    fn a_long_quote_is_cut_after_its_last_shown_row() {
        let shown = |rows: usize| quoted_rows(&vec!["word"; rows].join("\n"), 20);
        assert_eq!(shown(MOST_QUOTED_ROWS), vec!["word"; MOST_QUOTED_ROWS]);
        for more in [1, 2] {
            let rows = shown(MOST_QUOTED_ROWS + more);
            assert_eq!(rows.len(), MOST_QUOTED_ROWS);
            assert!(rows.last().unwrap().ends_with('…'), "{rows:?}");
        }
    }
}
