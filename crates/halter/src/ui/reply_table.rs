//! Lays out a table in a reply: its columns lined up, or one value to a row where the window is
//! too narrow for them.

use std::iter;

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::ui::inline_text::inline;
use crate::ui::item_lines::display_width;
use crate::ui::theme::{Theme, marks};
use crate::ui::wrapped_runs::{Row, Run, natural_width, widest_word, wrapped};

/// The empty columns between two columns of the table.
const GAP: usize = 3;

/// The columns a long word can claim before it may be broken, so that one path or address doesn't
/// push the other columns out.
const WORD_KEEPS: usize = 20;

/// The side a column's values stand on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Centre,
    Right,
}

/// A table as written.
pub(crate) struct Table {
    sides: Vec<Side>,
    // One for each column.
    headings: Vec<String>,
    // Each has a value for every column.
    rows: Vec<Vec<String>>,
}

/// The table that `lines` start with and how many of them it takes, or none when they start with
/// no table. `ends` says which lines start something else, and so end it.
pub(crate) fn table_at(lines: &[&str], ends: impl Fn(&str) -> bool) -> Option<(Table, usize)> {
    let (heading, rest) = lines.split_first()?;
    let sides = sides(rest.first()?)?;
    if !heading.contains('|') || cells(heading).len() != sides.len() {
        return None;
    }
    let headings = values(heading, sides.len());
    let rows: Vec<Vec<String>> = rest[1..]
        .iter()
        .take_while(|line| line.contains('|') && !ends(line))
        .map(|line| values(line, sides.len()))
        .collect();
    let taken = 2 + rows.len();
    let empty = headings.iter().chain(rows.iter().flatten());
    if empty.clone().all(String::is_empty) {
        return None;
    }
    let table = Table {
        sides,
        headings,
        rows,
    };
    Some((table, taken))
}

/// The sides of a table's columns from the line below its headings, such as `|:--|--:|`.
fn sides(line: &str) -> Option<Vec<Side>> {
    if !line.contains('|') {
        return None;
    }
    let side = |cell: &&str| {
        let cell = cell.trim();
        let dashes = cell.strip_prefix(':').unwrap_or(cell);
        let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
        if dashes.is_empty() || dashes.contains(|character| character != '-') {
            return None;
        }
        Some(match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => Side::Centre,
            (false, true) => Side::Right,
            (_, false) => Side::Left,
        })
    };
    cells(line).iter().map(side).collect()
}

/// The values of a table's line, parted by `|`, as written. A `\|` parts none.
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = Vec::new();
    let mut start = 0;
    for (index, _) in line.match_indices('|') {
        if !line[..index].ends_with('\\') {
            cells.push(&line[start..index]);
            start = index + 1;
        }
    }
    // A `|` at the end of the line closes the last value and starts none.
    if start < line.len() || cells.is_empty() {
        cells.push(&line[start..]);
    }
    cells
}

/// The values of a table's line, one for each of `columns`. More of them come from a `|` in the last
/// value, such as a command's, so that value goes on to the line's end.
fn values(line: &str, columns: usize) -> Vec<String> {
    let mut cells = cells(line);
    while cells.len() > columns && cells.last().is_some_and(|cell| cell.trim().is_empty()) {
        cells.pop();
    }
    let rest = cells.split_off(columns.min(cells.len()));
    let mut values: Vec<String> = cells.iter().map(|cell| (*cell).to_owned()).collect();
    if let Some(last) = values.last_mut() {
        for cell in rest {
            last.push('|');
            last.push_str(cell);
        }
    }
    values.resize(columns, String::new());
    let plain = |value: &String| value.replace("\\|", "|").trim().to_owned();
    values.iter().map(plain).collect()
}

/// A value as runs of one style.
type Value = Vec<Run>;

/// The rows of `table`, no wider than `width` columns.
pub(crate) fn table_rows(table: &Table, width: usize, theme: &Theme) -> Vec<Row> {
    let heading_style = Style::new().fg(theme.quiet).add_modifier(Modifier::BOLD);
    let values = |cells: &[String], style: Style| -> Vec<Value> {
        let values = cells.iter().map(|cell| inline(cell, style, theme));
        values.collect()
    };
    let headings = values(&table.headings, heading_style);
    let rows: Vec<Vec<Value>> = table
        .rows
        .iter()
        .map(|row| values(row, Style::new().fg(theme.text)))
        .collect();
    let columns = 0..table.sides.len();
    // The most that a value of the column measures, its heading included.
    let widest = |column: usize, measure: &dyn Fn(&[Run]) -> usize| {
        let cells = iter::once(&headings).chain(&rows).map(|row| &row[column]);
        cells.map(|value| measure(value)).max().unwrap_or(0)
    };
    let natural: Vec<usize> = columns
        .clone()
        .map(|column| widest(column, &natural_width))
        .collect();
    let least: Vec<usize> = columns
        .map(|column| widest(column, &widest_word).min(WORD_KEEPS))
        .collect();
    let Some(widths) = widths(&natural, least, width) else {
        return stacked(&headings, &rows, width);
    };
    let line_up = |row: &[Value]| lined_up(row, &widths, &table.sides);

    let mut laid = Vec::new();
    if table.headings.iter().any(|heading| !heading.is_empty()) {
        laid.extend(line_up(&headings));
        let rule = marks::RULE.repeat(taken_by(&widths));
        laid.push(vec![Span::styled(rule, Style::new().fg(theme.rail))]);
    }
    let rows: Vec<Vec<Row>> = rows.iter().map(|row| line_up(row)).collect();
    // Where most rows go on below, they need something to tell one from the next.
    let apart = rows.iter().filter(|row| row.len() > 1).count() * 2 > rows.len();
    for (index, row) in rows.into_iter().enumerate() {
        if apart && index > 0 {
            laid.push(Vec::new());
        }
        laid.extend(row);
    }
    laid
}

/// The columns of the window that a table's columns of `widths` take, with the gaps between them. One
/// without any value has no width and no gap.
fn taken_by(widths: &[usize]) -> usize {
    let shown = widths.iter().filter(|width| **width > 0);
    let taken: usize = shown.map(|width| width + GAP).sum();
    taken.saturating_sub(GAP)
}

/// How wide each column gets in `room`: as wide as it is by `natural` where all of them fit. Where
/// they don't, each gets its `least` and the narrowest grow first, so that a column of long text
/// makes way for those of short values. None when not even the least fits.
fn widths(natural: &[usize], least: Vec<usize>, room: usize) -> Option<Vec<usize>> {
    let mut widths = least;
    let mut left = room.checked_sub(taken_by(&widths))?;
    while left > 0 {
        let growing = widths.iter_mut().zip(natural);
        let growing = growing.filter(|(width, natural)| **width < **natural);
        let Some((width, _)) = growing.min_by_key(|(width, _)| **width) else {
            break;
        };
        *width += 1;
        left -= 1;
    }
    Some(widths)
}

/// One row of the table in columns of `widths`, as many rows high as its longest value.
fn lined_up(row: &[Value], widths: &[usize], sides: &[Side]) -> Vec<Row> {
    let columns: Vec<(Vec<Row>, usize, Side)> = row
        .iter()
        .zip(widths)
        .zip(sides)
        .filter(|((_, width), _)| **width > 0)
        .map(|((value, width), side)| (wrapped(value, *width, "", ""), *width, *side))
        .collect();
    let height = columns.iter().map(|(lines, ..)| lines.len()).max();
    (0..height.unwrap_or(1))
        .map(|index| {
            let mut laid: Row = Vec::new();
            // The spaces before the next words. Those after a row's last words are left out.
            let mut space = 0;
            for (lines, width, side) in &columns {
                let words = lines.get(index).cloned().unwrap_or_default();
                let used: usize = words.iter().map(|span| display_width(&span.content)).sum();
                let free = width.saturating_sub(used);
                let before = match side {
                    Side::Left => 0,
                    Side::Centre => free / 2,
                    Side::Right => free,
                };
                if used > 0 {
                    laid.push(Span::raw(" ".repeat(space + before)));
                    laid.extend(words);
                    space = free - before + GAP;
                } else {
                    space += width + GAP;
                }
            }
            laid
        })
        .collect()
}

/// The table with one value to a row, each after its heading, and an empty row between two rows of
/// the table.
fn stacked(headings: &[Value], rows: &[Vec<Value>], width: usize) -> Vec<Row> {
    let hanging = " ".repeat(2.min(width.saturating_sub(1) / 2));
    let mut laid = Vec::new();
    for row in rows {
        let mut lines = Vec::new();
        for (heading, value) in headings.iter().zip(row) {
            if value.is_empty() {
                continue;
            }
            let mut words = heading.clone();
            if let Some((_, style)) = heading.last() {
                words.push((": ".to_owned(), *style));
            }
            words.extend(value.iter().cloned());
            lines.extend(wrapped(&words, width, "", &hanging));
        }
        if !laid.is_empty() && !lines.is_empty() {
            laid.push(Vec::new());
        }
        laid.extend(lines);
    }
    if laid.is_empty() {
        let shown = headings.iter().filter(|heading| !heading.is_empty());
        laid.extend(shown.flat_map(|heading| wrapped(heading, width, "", &hanging)));
    }
    laid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    fn laid(lines: &[&str], width: usize) -> Vec<Row> {
        let (table, taken) = table_at(lines, |_| false).expect("the lines are a table");
        assert_eq!(taken, lines.len());
        table_rows(&table, width, &DARK)
    }

    fn text(rows: &[Row]) -> Vec<String> {
        let words = |row: &Row| row.iter().map(|span| span.content.as_ref()).collect();
        rows.iter().map(words).collect()
    }

    const CHAPTERS: [&str; 5] = [
        "| Ch. | Title | Pages |",
        "|---:|---|:---:|",
        "| | **Part I** | |",
        "| 1 | Introduction | 3–15 |",
        "| 12 | Improving *agents* | 181–197 |",
    ];

    #[test]
    fn columns_line_up_under_their_headings_on_the_side_the_table_says() {
        let rows = laid(&CHAPTERS, 80);

        assert_eq!(
            text(&rows),
            [
                "Ch.   Title               Pages",
                "────────────────────────────────",
                "      Part I",
                "  1   Introduction        3–15",
                " 12   Improving agents   181–197",
            ]
        );
        let heading = rows[0].iter().find(|span| span.content == "Title").unwrap();
        assert_eq!(heading.style.fg, Some(DARK.quiet));
        assert!(heading.style.add_modifier.contains(Modifier::BOLD));
        let part = rows[2].iter().find(|span| span.content == "Part").unwrap();
        assert!(part.style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(part.style.fg, Some(DARK.text));
    }

    #[test]
    fn an_empty_row_parts_the_rows_where_most_of_them_wrap() {
        let lines = [
            "| Key | What it does |",
            "|---|---|",
            "| esc | Stops the prompt that runs now |",
            "| ? | Lists all of the keys here |",
            "| q | Quits |",
        ];

        let rows = text(&laid(&lines, 24));

        assert_eq!(
            rows,
            [
                "Key   What it does",
                "────────────────────────",
                "esc   Stops the prompt",
                "      that runs now",
                "",
                "?     Lists all of the",
                "      keys here",
                "",
                "q     Quits",
            ]
        );

        let half = [lines[0], lines[1], lines[2], lines[4]];
        assert_eq!(
            text(&laid(&half, 24))[2..],
            [
                "esc   Stops the prompt",
                "      that runs now",
                "q     Quits"
            ]
        );
    }

    #[test]
    fn a_table_as_wide_as_the_window_keeps_each_row_on_one() {
        assert_eq!(text(&laid(&CHAPTERS, 32)).len(), 5);
        assert!(text(&laid(&CHAPTERS, 31)).len() > 5);
    }

    #[test]
    fn the_narrowest_columns_grow_first() {
        assert_eq!(
            widths(&[4, 40, 10], vec![2, 5, 5], 40),
            Some(vec![4, 20, 10])
        );
        assert_eq!(widths(&[4, 5, 0], vec![2, 5, 0], 40), Some(vec![4, 5, 0]));
        assert_eq!(widths(&[4, 5], vec![4, 5], 12), Some(vec![4, 5]));
        assert_eq!(widths(&[4, 5], vec![4, 5], 11), None);
        assert_eq!(widths(&[4, 5, 0], vec![4, 5, 0], 12), Some(vec![4, 5, 0]));
    }

    #[test]
    fn a_window_too_narrow_for_the_columns_gets_one_value_to_a_row() {
        let rows = laid(&CHAPTERS, 17);

        assert_eq!(
            text(&rows),
            [
                "Title: Part I",
                "",
                "Ch.: 1",
                "Title:",
                "  Introduction",
                "Pages: 3–15",
                "",
                "Ch.: 12",
                "Title: Improving",
                "  agents",
                "Pages: 181–197",
            ]
        );
        assert_eq!(rows[0][1].style.fg, Some(DARK.quiet));
    }

    #[test]
    fn a_narrow_window_shows_the_headings_of_a_table_without_rows_yet() {
        let rows = laid(&["| Model | Price |", "|---|---|"], 9);
        assert_eq!(text(&rows), ["Model", "Price"]);

        let narrowest = laid(&["| Model | Price |", "|---|---|"], 3);
        assert_eq!(text(&narrowest), ["Mod", " el", "Pri", " ce"]);
    }

    #[test]
    fn a_long_word_breaks_before_it_pushes_a_column_out() {
        let path = "crates/halter/src/ui/reply_table.rs";
        let row = format!("| {path} | new |");
        let rows = text(&laid(&["| File | State |", "|---|---|", &row], 30));

        assert_eq!(rows[2], "crates/halter/src/ui/r   new");
        assert_eq!(rows[3], "eply_table.rs");
    }

    #[test]
    fn a_line_break_in_a_value_starts_a_row() {
        let rows = laid(&["| a | b |", "|---|---|", "| x<br>y<br />z | 1 |"], 20);
        assert_eq!(text(&rows)[2..], ["x   1", "y", "z"]);

        let code = laid(&["| a | b |", "|---|---|", "| `<br>` | **c<br>d** |"], 20);
        assert_eq!(text(&code)[2..], ["<br>   c", "       d"]);
        let blank = laid(&["| | |", "|---|---|", "| <br> | |"], 20);
        assert_eq!(text(&blank), [""]);

        let narrow = laid(&["| abcd | b |", "|---|---|", "| x<br>y | |"], 7);
        assert_eq!(text(&narrow), ["abcd: x", "  y"]);
    }

    #[test]
    fn a_bar_inside_a_value_stays_in_it() {
        let lines = [
            "Command | Runs",
            "--- | ---",
            r"a \| b | c",
            "| ls | `ls | wc -l` |",
            "| only |",
        ];
        assert_eq!(
            text(&laid(&lines, 60))[2..],
            ["a | b     c", "ls        ls | wc -l", "only"]
        );

        let lines = [
            "| a | b |",
            "|---|---|",
            "| x | `make || exit 1` |",
            "| y | p|q | |",
        ];
        assert_eq!(
            text(&laid(&lines, 60))[2..],
            ["x   make || exit 1", "y   p|q"]
        );
    }

    #[test]
    fn empty_headings_and_columns_without_values_take_no_room() {
        let rows = laid(
            &[
                "| | | |",
                "|---|---|---|",
                "| CPU | | 8 |",
                "| RAM | | 32 |",
            ],
            40,
        );
        assert_eq!(text(&rows), ["CPU   8", "RAM   32"]);
    }

    #[test]
    fn a_table_ends_at_the_first_line_that_is_no_row() {
        let lines = ["| a | b |", "|---|---|", "| 1 | 2 |", "", "| 3 | 4 |"];
        assert_eq!(table_at(&lines, |_| false).unwrap().1, 3);
        let ended = table_at(&["a | b", "-|-", "1 | 2", "# c | d"], |line| {
            line.starts_with('#')
        });
        assert_eq!(ended.unwrap().1, 3);
    }

    #[test]
    fn lines_that_only_look_like_a_table_are_none() {
        for lines in [
            &["| a | b |"][..],
            &["| a | b |", "| c | d |"],
            &["| a | b |", "|---|"],
            &["| a | b |", "|---|:|"],
            &["| a |", "---"],
            &["a", "|---|"],
            &["| | |", "|---|---|"],
            &["| | |", "|---|---|", "| | | |"],
        ] {
            assert!(table_at(lines, |_| false).is_none(), "{lines:?}");
        }
    }
}
