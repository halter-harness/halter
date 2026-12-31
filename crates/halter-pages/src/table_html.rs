//! Writes the rows of a CSV as a table of a page.

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::csv_table::{CsvTable, number};
use crate::data_block::{BlockProblem, BlockSettings, place_of};
use crate::escaped::escaped;

/// The most rows that a table shows.
pub(crate) const MOST_ROWS: usize = 200;

/// The most columns of a table.
const MOST_COLUMNS: usize = 100;

/// The table that a `table` block asks for.
pub(crate) fn table_block(
    settings: &BlockSettings<'_>,
    data: &CsvTable<'_>,
) -> Result<String, BlockProblem> {
    let named = settings.columns("columns")?;
    let count = if named.is_empty() {
        data.columns.len()
    } else {
        named.len()
    };
    if count > MOST_COLUMNS {
        return Err(BlockProblem::TooManyColumns(count));
    }
    let source_name = settings.source_name();
    let columns: Vec<usize> = if named.is_empty() {
        (0..count).collect()
    } else {
        let place = |name: &Cow<'_, str>| place_of(name, &data.columns, &source_name);
        named.iter().map(place).collect::<Result<_, _>>()?
    };
    Ok(table_html(data, &columns))
}

/// The first rows of `data`, with the columns at these places. It says how many there are when it
/// leaves some out.
pub(crate) fn table_html(data: &CsvTable<'_>, columns: &[usize]) -> String {
    let rows = &data.rows[..data.rows.len().min(MOST_ROWS)];
    let holds_numbers = |column: usize| {
        let mut cells = rows.iter().map(|row| &row.cells[column]);
        cells.all(|cell| cell.is_empty() || number(cell).is_some())
    };
    let classes: Vec<&str> = columns
        .iter()
        .map(|column| {
            if holds_numbers(*column) {
                " class=\"number\""
            } else {
                ""
            }
        })
        .collect();
    let row_of = |tag: &str, cells: &[Cow<'_, str>]| {
        let mut row = "<tr>".to_owned();
        for (column, class) in columns.iter().zip(&classes) {
            // Writing to a String cannot fail.
            let _ = write!(row, "<{tag}{class}>{}</{tag}>", escaped(&cells[*column]));
        }
        row + "</tr>"
    };
    let mut html = "<div class=\"wide\">\n<table><thead>".to_owned();
    html.push_str(&row_of("th", &data.columns));
    html.push_str("</thead><tbody>\n");
    for row in rows {
        html.push_str(&row_of("td", &row.cells));
        html.push('\n');
    }
    html.push_str("</tbody></table>\n</div>\n");
    if data.rows.len() > MOST_ROWS {
        let _ = writeln!(
            html,
            "<p class=\"note\">The first {MOST_ROWS} of {} rows.</p>",
            data.rows.len()
        );
    }
    html
}
