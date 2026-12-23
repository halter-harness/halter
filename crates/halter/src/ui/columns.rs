//! Lays out rows of values under headings, with as many columns as the window has room for.

use std::iter;

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use crate::ui::item_lines::{display_width, pieces};
use crate::ui::theme::{Theme, marks};

/// The empty columns between two columns of values.
const GAP: usize = 3;

/// The columns that the first value of a row keeps before another column goes.
const FIRST_KEEPS: usize = 28;

/// A column of values.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Column {
    /// What stands above its values.
    pub(crate) heading: &'static str,
    /// What stands above the heading of the first of several that belong together, or nothing.
    pub(crate) above: &'static str,
    /// When it goes in a narrow window: the column with the highest number goes first, and one
    /// with 0 stays.
    pub(crate) goes: u8,
}

/// A value and its colour.
pub(crate) type Value = (String, Color);

/// Headings and rows, laid out.
pub(crate) struct Laid {
    /// The rows of headings.
    pub(crate) headings: Vec<Vec<Span<'static>>>,
    /// One for each row of values.
    pub(crate) rows: Vec<Vec<Span<'static>>>,
}

/// Lays `rows`, each with a value for every one of `columns`, out in `room` columns of the window.
///
/// A column without any value is left out. The others are as wide as their widest entry, and where
/// that is too much some go, and then the first is cut short.
pub(crate) fn laid_out(
    columns: &[Column],
    rows: &[Vec<Value>],
    room: usize,
    theme: &Theme,
) -> Laid {
    let widest = |index: usize| {
        let values = rows.iter().filter_map(|row| row.get(index));
        let widest = values.map(|(value, _)| display_width(value)).max();
        match widest {
            None | Some(0) if index > 0 => 0,
            widest => widest
                .unwrap_or(0)
                .max(display_width(columns[index].heading)),
        }
    };
    let mut widths: Vec<usize> = (0..columns.len()).map(widest).collect();
    let natural = widths.first().copied().unwrap_or(0);
    let others = |widths: &[usize]| -> usize {
        let shown = widths.iter().skip(1).filter(|width| **width > 0);
        shown.map(|width| GAP + width).sum()
    };
    while natural.min(FIRST_KEEPS) + others(&widths) > room {
        let going = columns.iter().zip(&widths).enumerate();
        let going = going.filter(|(_, (column, width))| column.goes > 0 && **width > 0);
        let Some((index, _)) = going.max_by_key(|(_, (column, _))| column.goes) else {
            break;
        };
        widths[index] = 0;
    }
    let left = room.saturating_sub(others(&widths)).max(1);
    if let Some(first) = widths.first_mut() {
        *first = natural.min(left);
    }
    let headings = headings(columns, &widths, theme);
    let rows = rows
        .iter()
        .map(|row| spans(row.iter().cloned(), &widths))
        .collect();
    Laid { headings, rows }
}

/// The row of headings, with one above it where a heading that shows has something above.
fn headings(columns: &[Column], widths: &[usize], theme: &Theme) -> Vec<Vec<Span<'static>>> {
    let shown = |index: usize| widths[index] > 0;
    let bold = |mut row: Vec<Span<'static>>| {
        for span in &mut row {
            span.style = span.style.add_modifier(Modifier::BOLD);
        }
        row
    };
    let row = |words: &dyn Fn(&Column) -> &'static str| {
        let values = columns
            .iter()
            .map(|column| (words(column).to_owned(), theme.quiet));
        bold(spans(values, widths))
    };
    let mut start = 0;
    let mut above = Vec::new();
    for (index, column) in columns
        .iter()
        .enumerate()
        .filter(|(index, _)| shown(*index))
    {
        if !column.above.is_empty() {
            above.push(Span::raw(" ".repeat(start)));
            above.push(Span::styled(column.above, Style::new().fg(theme.quiet)));
        }
        start += widths[index] + GAP;
    }
    let above = Some(above).filter(|above| !above.is_empty());
    above
        .map(bold)
        .into_iter()
        .chain(iter::once(row(&|column| column.heading)))
        .collect()
}

/// One row of `values`, each as wide as its column of `widths`. A column of no width is left out.
fn spans(values: impl Iterator<Item = Value>, widths: &[usize]) -> Vec<Span<'static>> {
    let mut row = Vec::new();
    for ((value, colour), width) in values.zip(widths).filter(|(_, width)| **width > 0) {
        let value = cut_to(&value, *width);
        let rest = width - display_width(&value);
        row.push(Span::styled(value, Style::new().fg(colour)));
        row.push(Span::raw(" ".repeat(rest + GAP)));
    }
    // Nothing follows the last value.
    row.pop();
    row
}

/// `text` in at most `width` columns, with a mark at its end where some of it is missing.
fn cut_to(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_owned();
    }
    let kept = pieces(text, width.saturating_sub(1).max(1));
    format!(
        "{}{}",
        kept.first().map_or("", String::as_str),
        marks::FOLDED
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    const COLUMNS: [Column; 4] = [
        column("Model", "", 0),
        column("Runs on", "", 2),
        column("Input", "Price", 1),
        column("Output", "", 1),
    ];

    const fn column(heading: &'static str, above: &'static str, goes: u8) -> Column {
        Column {
            heading,
            above,
            goes,
        }
    }

    fn row(values: [&str; 4]) -> Vec<Value> {
        values.map(|value| (value.to_owned(), DARK.text)).to_vec()
    }

    fn text(rows: &[Vec<Span>]) -> Vec<String> {
        let words = |row: &Vec<Span>| row.iter().map(|span| span.content.as_ref()).collect();
        rows.iter().map(words).collect()
    }

    #[test]
    fn a_first_column_without_values_keeps_its_heading() {
        let laid = laid_out(&COLUMNS, &[row(["", "Example", "", ""])], 80, &DARK);
        assert_eq!(text(&laid.headings), ["Model   Runs on"]);
        assert_eq!(text(&laid.rows), ["        Example"]);
    }

    #[test]
    fn each_value_stands_under_its_heading() {
        let rows = [
            row(["example-large", "Example", "$3.00", "$15.00"]),
            row(["small", "", "$0.10", "$0.40"]),
        ];
        let laid = laid_out(&COLUMNS, &rows, 80, &DARK);
        assert_eq!(
            text(&laid.headings),
            [
                "                          Price",
                "Model           Runs on   Input   Output",
            ]
        );
        assert_eq!(
            text(&laid.rows),
            [
                "example-large   Example   $3.00   $15.00",
                "small                     $0.10   $0.40",
            ]
        );
    }

    #[test]
    fn a_narrow_window_loses_columns_and_then_the_end_of_a_long_name() {
        let rows = [row(["example-large", "Example", "$3.00", "$15.00"])];
        let shown = |room| {
            let laid = laid_out(&COLUMNS, &rows, room, &DARK);
            text(&laid.rows).remove(0)
        };
        assert_eq!(shown(40), "example-large   Example   $3.00   $15.00");
        assert_eq!(shown(39), "example-large   $3.00   $15.00");
        assert_eq!(shown(30), "example-large   $3.00   $15.00");
        assert_eq!(shown(29), "example-large   $3.00");
        assert_eq!(shown(20), "example-large");
        assert_eq!(shown(8), "example…");
    }

    #[test]
    fn a_column_with_no_value_has_no_heading_either() {
        let rows = [row(["small", "", "", "$0.40"])];
        let laid = laid_out(&COLUMNS, &rows, 80, &DARK);
        assert_eq!(text(&laid.headings), ["Model   Output"]);
        assert_eq!(text(&laid.rows), ["small   $0.40"]);
    }
}
