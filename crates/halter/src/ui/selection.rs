//! Text the user selects on the screen with the mouse, and the text that selection holds.

use std::cmp::{max, min};

use ratatui::buffer::Buffer;

use crate::ui::item_lines::display_width;
use crate::ui::reply_text::COPY_ICON;

/// One cell of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Spot {
    /// The row, counted from the top.
    pub(crate) row: u16,
    /// The column, counted from the left.
    pub(crate) column: u16,
}

/// The cells from where a drag started to where it is now, in reading order either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    /// Where the drag started.
    pub(crate) anchor: Spot,
    /// Where the pointer is now.
    pub(crate) head: Spot,
}

impl Selection {
    /// The first and the last cell selected, in reading order.
    pub(crate) fn ends(self) -> (Spot, Spot) {
        (min(self.anchor, self.head), max(self.anchor, self.head))
    }

    /// Whether the cell at `spot` is selected.
    pub(crate) fn holds(self, spot: Spot) -> bool {
        let (first, last) = self.ends();
        first <= spot && spot <= last
    }
}

/// The screen's text as just drawn, a row of cells at a time, with where each row's own text
/// starts after the marks drawn beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScreenText {
    /// Each row's cells, each holding what the cell shows. The cells a wide character covers
    /// after its own hold nothing.
    rows: Vec<Vec<String>>,
    /// Each row's first column of text: past the rail and the step marks in the conversation,
    /// 0 elsewhere.
    starts: Vec<usize>,
}

impl ScreenText {
    /// The text of `buffer`, whose rows in `marked` carry marks in their first `text_start`
    /// columns. The copy icon is left out, since it is not part of any text.
    pub(crate) fn read(
        buffer: &Buffer,
        marked: std::ops::Range<u16>,
        text_start: usize,
    ) -> ScreenText {
        let area = buffer.area;
        let rows = (area.top()..area.bottom())
            .map(|row| {
                let mut cells = Vec::with_capacity(usize::from(area.width));
                let mut covered = 0;
                for column in area.left()..area.right() {
                    if covered > 0 {
                        covered -= 1;
                        cells.push(String::new());
                        continue;
                    }
                    let symbol = buffer[(column, row)].symbol();
                    covered = display_width(symbol).saturating_sub(1);
                    cells.push(if symbol == COPY_ICON { " " } else { symbol }.to_owned());
                }
                cells
            })
            .collect();
        let starts = (area.top()..area.bottom())
            .map(|row| if marked.contains(&row) { text_start } else { 0 })
            .collect();
        ScreenText { rows, starts }
    }

    /// The screen's width and height.
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.rows.first().map_or(0, Vec::len), self.rows.len())
    }

    /// The selected text: each row's selected cells with the spaces at its end dropped, a row
    /// to a line. Marks beside the text are left out of every row.
    pub(crate) fn selected(&self, selection: Selection) -> String {
        let (first, last) = selection.ends();
        (first.row..=last.row)
            .filter_map(|row| {
                let cells = self.rows.get(usize::from(row))?;
                let start = self.starts.get(usize::from(row)).copied().unwrap_or(0);
                let from = usize::from(if row == first.row { first.column } else { 0 }).max(start);
                let to = if row == last.row {
                    usize::from(last.column) + 1
                } else {
                    cells.len()
                };
                let text: String = cells
                    .get(from.min(cells.len())..to.min(cells.len()).max(from.min(cells.len())))
                    .unwrap_or_default()
                    .concat();
                Some(text.trim_end().to_owned())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The word at `spot`, as the cells from the space before it to the space after it, or
    /// none when `spot` is on a space.
    pub(crate) fn word_at(&self, spot: Spot) -> Option<Selection> {
        let cells = self.rows.get(usize::from(spot.row))?;
        let start = self.starts.get(usize::from(spot.row)).copied().unwrap_or(0);
        let at = usize::from(spot.column);
        let in_word = |column: usize| {
            column >= start
                && cells
                    .get(column)
                    .is_some_and(|cell| cell.trim() != "" || cell.is_empty())
        };
        if !in_word(at) || cells[at].is_empty() {
            return None;
        }
        let mut first = at;
        while first > 0 && in_word(first - 1) {
            first -= 1;
        }
        let mut last = at;
        while in_word(last + 1) {
            last += 1;
        }
        Some(Selection {
            anchor: Spot {
                row: spot.row,
                column: u16::try_from(first).ok()?,
            },
            head: Spot {
                row: spot.row,
                column: u16::try_from(last).ok()?,
            },
        })
    }

    /// The whole row at `spot`, from its first column of text.
    pub(crate) fn row_at(&self, spot: Spot) -> Option<Selection> {
        let cells = self.rows.get(usize::from(spot.row))?;
        let start = self.starts.get(usize::from(spot.row)).copied().unwrap_or(0);
        Some(Selection {
            anchor: Spot {
                row: spot.row,
                column: u16::try_from(start).ok()?,
            },
            head: Spot {
                row: spot.row,
                column: u16::try_from(cells.len().checked_sub(1)?).ok()?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use ratatui::layout::Rect;

    use super::*;

    /// The text of a screen whose rows are `rows`, with rows 1 and 2 marked in their first 3
    /// columns as the conversation's are.
    fn screen(rows: &[&str]) -> ScreenText {
        let width = rows.iter().map(|row| display_width(row)).max().unwrap_or(0);
        let area = Rect::new(
            0,
            0,
            u16::try_from(width).unwrap(),
            u16::try_from(rows.len()).unwrap(),
        );
        let mut buffer = Buffer::empty(area);
        for (row, text) in rows.iter().enumerate() {
            buffer.set_string(
                0,
                u16::try_from(row).unwrap(),
                text,
                ratatui::style::Style::new(),
            );
        }
        ScreenText::read(&buffer, 1..3, 3)
    }

    fn spot(row: u16, column: u16) -> Spot {
        Spot { row, column }
    }

    fn from(anchor: Spot, head: Spot) -> Selection {
        Selection { anchor, head }
    }

    #[test]
    fn a_selection_reads_its_rows_without_their_marks_or_trailing_spaces() {
        let text = screen(&["header   ", "●  one two  ⧉", "│  three    "]);

        assert_eq!(
            text.selected(from(spot(1, 0), spot(2, 11))),
            "one two\nthree"
        );
        // Backwards gives the same, and the first row starts where the drag did.
        assert_eq!(text.selected(from(spot(2, 4), spot(1, 7))), "two\nth");
        // A row outside the conversation keeps every column.
        assert_eq!(text.selected(from(spot(0, 0), spot(0, 2))), "hea");
    }

    #[test]
    fn a_wide_character_is_copied_once_and_kept_in_its_word() {
        let text = screen(&["日付を直した ok"]);

        assert_eq!(
            text.selected(text.row_at(spot(0, 0)).unwrap()),
            "日付を直した ok"
        );
        assert_eq!(
            text.selected(text.word_at(spot(0, 2)).unwrap()),
            "日付を直した"
        );
    }

    #[test]
    fn a_selection_tells_which_cells_it_holds_in_reading_order() {
        let selection = from(spot(2, 1), spot(1, 5));

        assert!(selection.holds(spot(1, 5)));
        assert!(selection.holds(spot(1, 9)));
        assert!(selection.holds(spot(2, 0)));
        assert!(!selection.holds(spot(1, 4)));
        assert!(!selection.holds(spot(2, 2)));
    }

    #[test]
    fn a_word_and_a_row_are_picked_by_their_spaces_and_marks() {
        let text = screen(&["header", "●  one two-3 x", "│  three"]);

        let word = text.word_at(spot(1, 8)).unwrap();
        assert_eq!(text.selected(word), "two-3");
        assert_eq!(text.word_at(spot(1, 6)), None);
        // The mark is not part of the word beside it.
        assert_eq!(text.word_at(spot(1, 0)), None);
        assert_eq!(text.word_at(spot(1, 3)), Some(from(spot(1, 3), spot(1, 5))));
        // A word at the screen's left edge, where nothing marks the row.
        assert_eq!(text.word_at(spot(0, 2)), Some(from(spot(0, 0), spot(0, 5))));

        assert_eq!(
            text.selected(text.row_at(spot(1, 9)).unwrap()),
            "one two-3 x"
        );
        assert_eq!(text.row_at(spot(9, 0)), None);
    }
}
