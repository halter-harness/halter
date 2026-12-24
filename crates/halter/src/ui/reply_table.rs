//! Lays out a table in a reply: a grid with lines around its values, or one value to a row where
//! the window is too narrow for that.

use std::iter;
use std::ops::RangeInclusive;

use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::ui::inline_text::inline;
use crate::ui::item_lines::{display_width, most_columns};
use crate::ui::theme::{Theme, marks};
use crate::ui::wrapped_runs::{Row, Run, natural_width, widest_word, wrapped};

/// The columns of the window that each column of the table takes besides its values: a line and a
/// space on either side.
const AROUND: usize = 3;

/// The columns a long word can claim before it may be broken, so that one path or address doesn't
/// push the other columns out: the most of these with which the grid still fits.
const WORD_KEEPS: RangeInclusive<usize> = 12..=20;

/// The character between those of one emoji, such as a family's, which asks to draw them as one.
const JOINER: char = '\u{200d}';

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
    let words: Vec<usize> = columns.map(|column| widest(column, &widest_word)).collect();
    let fitted = WORD_KEEPS.rev().find_map(|keeps| {
        let least = words.iter().map(|word| (*word).min(keeps)).collect();
        widths(&natural, least, width)
    });
    let Some(widths) = fitted else {
        return stacked(&headings, &rows, width);
    };
    if widths.iter().all(|width| *width == 0) {
        return vec![Vec::new()];
    }
    let grid = Grid {
        widths: &widths,
        sides: &table.sides,
        line: Style::new().fg(theme.rail),
    };
    let has_headings = table.headings.iter().any(|heading| !heading.is_empty());
    let shown = iter::once(&headings).filter(|_| has_headings).chain(&rows);
    let mut laid = vec![grid.across("┌", "┬", "┐")];
    for (index, row) in shown.enumerate() {
        if index > 0 {
            laid.push(grid.across("├", "┼", "┤"));
        }
        laid.extend(grid.row(row));
    }
    laid.push(grid.across("└", "┴", "┘"));
    laid
}

/// The columns of the window that a table's columns of `widths` take, with the lines around them. One
/// without any value has no width and is left out.
fn taken_by(widths: &[usize]) -> usize {
    let shown = widths.iter().filter(|width| **width > 0);
    shown.map(|width| width + AROUND).sum::<usize>() + 1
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

/// What every row of a table's grid shares.
struct Grid<'table> {
    widths: &'table [usize],
    sides: &'table [Side],
    // The style of its lines.
    line: Style,
}

impl Grid<'_> {
    /// A line across the grid, which starts with `start`, ends with `end` and has `cross` where it
    /// meets the line between two columns.
    fn across(&self, start: &str, cross: &str, end: &str) -> Row {
        let shown = self.widths.iter().filter(|width| **width > 0);
        let columns: Vec<String> = shown.map(|width| marks::RULE.repeat(width + 2)).collect();
        let line = format!("{start}{}{end}", columns.join(cross));
        vec![Span::styled(line, self.line)]
    }

    /// One row of the table, as many rows high as its longest value.
    fn row(&self, values: &[Value]) -> Vec<Row> {
        let columns: Vec<(Vec<Row>, usize, Side)> = values
            .iter()
            .zip(self.widths)
            .zip(self.sides)
            .filter(|((_, width), _)| **width > 0)
            .map(|((value, width), side)| (wrapped(value, *width, "", ""), *width, *side))
            .collect();
        let height = columns.iter().map(|(lines, ..)| lines.len()).max();
        (0..height.unwrap_or(0))
            .map(|index| {
                let mut laid = vec![Span::styled(marks::RAIL, self.line)];
                for (lines, width, side) in &columns {
                    let words = lines.get(index).into_iter().flatten().flat_map(unjoined);
                    let words: Row = words.collect();
                    let used: usize = words.iter().map(|span| display_width(&span.content)).sum();
                    let free = width.saturating_sub(used);
                    let before = match side {
                        Side::Left => 0,
                        Side::Centre => free / 2,
                        Side::Right => free,
                    };
                    laid.push(Span::raw(" ".repeat(1 + before)));
                    laid.extend(words);
                    laid.push(Span::raw(" ".repeat(free - before + 1)));
                    laid.push(Span::styled(marks::RAIL, self.line));
                }
                laid
            })
            .collect()
    }
}

/// `span` as pieces that take as many columns in every terminal. Some terminals join characters, such
/// as those of an Arabic pair or a family emoji, and others don't, which would move the line after
/// them. Each of those gets a piece of its own here, so that none joins.
fn unjoined(span: &Span<'static>) -> Vec<Span<'static>> {
    if display_width(&span.content) >= most_columns(&span.content) {
        return vec![span.clone()];
    }
    let mut pieces: Vec<String> = Vec::new();
    for character in span
        .content
        .chars()
        .filter(|character| *character != JOINER)
    {
        match pieces.last_mut() {
            // An accent stays with its letter.
            Some(piece) if most_columns(character.encode_utf8(&mut [0; 4])) == 0 => {
                piece.push(character);
            }
            _ => pieces.push(character.to_string()),
        }
    }
    let pieces = pieces.into_iter();
    pieces
        .map(|piece| Span::styled(piece, span.style))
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
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::text::Line;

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

    /// The rows of values, without the lines around them and the spaces beside those.
    fn values_of(rows: &[Row]) -> Vec<String> {
        let rows = text(rows).into_iter().filter(|row| row.starts_with('│'));
        let inside = |row: String| {
            let values = row.trim_matches('│').split('│').map(str::trim);
            values.collect::<Vec<_>>().join(" / ").trim().to_owned()
        };
        rows.map(inside).collect()
    }

    const CHAPTERS: [&str; 5] = [
        "| Ch. | Title | Pages |",
        "|---:|---|:---:|",
        "| | **Part I** | |",
        "| 1 | Introduction | 3–15 |",
        "| 12 | Improving *agents* | 181–197 |",
    ];

    #[test]
    fn a_grid_has_lines_around_every_value_which_stands_on_the_side_the_table_says() {
        let rows = laid(&CHAPTERS, 80);

        assert_eq!(
            text(&rows),
            [
                "┌─────┬──────────────────┬─────────┐",
                "│ Ch. │ Title            │  Pages  │",
                "├─────┼──────────────────┼─────────┤",
                "│     │ Part I           │         │",
                "├─────┼──────────────────┼─────────┤",
                "│   1 │ Introduction     │  3–15   │",
                "├─────┼──────────────────┼─────────┤",
                "│  12 │ Improving agents │ 181–197 │",
                "└─────┴──────────────────┴─────────┘",
            ]
        );
        assert_eq!(rows[0][0].style.fg, Some(DARK.rail));
        assert_eq!(rows[1][0].style.fg, Some(DARK.rail));
        let heading = rows[1].iter().find(|span| span.content == "Title").unwrap();
        assert_eq!(heading.style.fg, Some(DARK.quiet));
        assert!(heading.style.add_modifier.contains(Modifier::BOLD));
        let part = rows[3].iter().find(|span| span.content == "Part").unwrap();
        assert!(part.style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(part.style.fg, Some(DARK.text));
    }

    #[test]
    fn a_wide_column_wraps_inside_its_lines() {
        let lines = [
            "| Key | What it does |",
            "|---|---|",
            "| esc | Stops the prompt that runs now |",
        ];

        assert_eq!(
            text(&laid(&lines, 28)),
            [
                "┌─────┬────────────────────┐",
                "│ Key │ What it does       │",
                "├─────┼────────────────────┤",
                "│ esc │ Stops the prompt   │",
                "│     │ that runs now      │",
                "└─────┴────────────────────┘",
            ]
        );
    }

    #[test]
    fn a_word_that_some_terminals_join_is_whole_and_leaves_the_lines_straight() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f466}";
        let no = "\u{644}\u{627}\u{64b}";
        let row = format!("| {no} | {family} |");
        let rows = laid(&["| a | b |", "|---|---|", &row], 40);

        let area = Rect::new(0, 0, 40, 5);
        let mut buffer = Buffer::empty(area);
        for (y, row) in (0..).zip(&rows) {
            buffer.set_line(0, y, &Line::from(row.clone()), area.width);
        }
        let shown = |x: u16| buffer[(x, 3)].symbol().to_owned();
        assert_eq!([shown(2), shown(3)], ["\u{644}", "\u{627}\u{64b}"]);
        assert_eq!(
            [shown(7), shown(9), shown(11)],
            ["\u{1f468}", "\u{1f469}", "\u{1f466}"]
        );
        for (x, corner) in [(0, "├"), (5, "┼"), (14, "┤")] {
            assert_eq!(buffer[(x, 2)].symbol(), corner);
            assert_eq!(shown(x), "│");
        }
    }

    #[test]
    fn a_long_word_gives_way_before_the_grid_does() {
        let lines = ["| Topic | n |", "|---|---|", "| Retrieval-Augmented | 1 |"];

        assert_eq!(
            values_of(&laid(&lines, 27))[1..],
            ["Retrieval-Augmented / 1"]
        );
        let narrow = values_of(&laid(&lines, 20));
        assert_eq!(narrow[1..], ["Retrieval- / 1", "Augmented /"]);
        assert_eq!(text(&laid(&lines, 18))[1], "  Retrieval-");

        let lines = ["| Topic | n |", "|---|---|", "| Collaborative | 1 |"];
        assert_eq!(values_of(&laid(&lines, 21))[1..], ["Collaborative / 1"]);
    }

    #[test]
    fn a_table_as_wide_as_the_window_keeps_each_row_on_one() {
        assert_eq!(text(&laid(&CHAPTERS, 36)).len(), 9);
        assert!(text(&laid(&CHAPTERS, 35)).len() > 9);
    }

    #[test]
    fn the_narrowest_columns_grow_first() {
        assert_eq!(
            widths(&[4, 40, 10], vec![2, 5, 5], 44),
            Some(vec![4, 20, 10])
        );
        assert_eq!(widths(&[4, 5, 0], vec![2, 5, 0], 40), Some(vec![4, 5, 0]));
        assert_eq!(widths(&[4, 5], vec![4, 5], 16), Some(vec![4, 5]));
        assert_eq!(widths(&[4, 5], vec![4, 5], 15), None);
        assert_eq!(widths(&[4, 5, 0], vec![4, 5, 0], 16), Some(vec![4, 5, 0]));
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
        let rows = values_of(&laid(&["| File | State |", "|---|---|", &row], 34));

        assert_eq!(rows[1], "crates/halter/src/ui/r / new");
        assert_eq!(rows[2], "eply_table.rs /");
    }

    #[test]
    fn a_line_break_in_a_value_starts_a_row() {
        let rows = laid(&["| a | b |", "|---|---|", "| x<br>y<br />z | 1 |"], 20);
        assert_eq!(values_of(&rows)[1..], ["x / 1", "y /", "z /"]);

        let code = laid(&["| a | b |", "|---|---|", "| `<br>` | **c<br>d** |"], 20);
        assert_eq!(values_of(&code)[1..], ["<br> / c", "/ d"]);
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
            values_of(&laid(&lines, 60))[1..],
            ["a | b / c", "ls / ls | wc -l", "only /"]
        );

        let lines = [
            "| a | b |",
            "|---|---|",
            "| x | `make || exit 1` |",
            "| y | p|q | |",
        ];
        assert_eq!(
            values_of(&laid(&lines, 60))[1..],
            ["x / make || exit 1", "y / p|q"]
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
        assert_eq!(
            text(&rows),
            [
                "┌─────┬────┐",
                "│ CPU │ 8  │",
                "├─────┼────┤",
                "│ RAM │ 32 │",
                "└─────┴────┘"
            ]
        );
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
