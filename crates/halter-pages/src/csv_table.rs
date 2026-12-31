//! Reads the rows of a CSV.

use std::borrow::Cow;

/// The columns and rows of a CSV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CsvTable<'a> {
    /// The names in its first row.
    pub(crate) columns: Vec<Cow<'a, str>>,
    /// The rows after it, each with as many cells as there are columns.
    pub(crate) rows: Vec<CsvRow<'a>>,
}

/// One row of a CSV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CsvRow<'a> {
    /// The line of the text that it starts on, from 1.
    pub(crate) line: usize,
    pub(crate) cells: Vec<Cow<'a, str>>,
}

/// Why a text is no CSV that can be shown.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CsvError {
    /// Its bytes are no text.
    #[error("is not UTF-8 text")]
    NotText,
    /// It has no row after the one with the names of the columns.
    #[error("has no rows under the names of its columns")]
    NoRows,
    /// A quote starts a cell and no other ends it.
    #[error("has a quote in line {line} that nothing closes")]
    OpenQuote {
        /// Where the cell starts.
        line: usize,
    },
    /// A row has more or fewer cells than there are columns.
    #[error("has {found} cells in line {line}, and {wanted} columns")]
    CellCount {
        /// Where the row starts.
        line: usize,
        /// How many cells it has.
        found: usize,
        /// How many columns there are.
        wanted: usize,
    },
}

impl<'a> CsvTable<'a> {
    /// The table in `text`, whose cells have commas between them. A cell in quotes can hold commas,
    /// line breaks and, written twice, quotes. Empty lines are passed over.
    pub(crate) fn read(text: &'a str) -> Result<CsvTable<'a>, CsvError> {
        let mut rows = Rows {
            rest: text.strip_prefix('\u{feff}').unwrap_or(text),
            line: 1,
        };
        let Some(names) = rows.next_row()? else {
            return Err(CsvError::NoRows);
        };
        let columns = names.cells;
        let mut table = CsvTable {
            columns,
            rows: Vec::new(),
        };
        while let Some(row) = rows.next_row()? {
            if row.cells.len() != table.columns.len() {
                return Err(CsvError::CellCount {
                    line: row.line,
                    found: row.cells.len(),
                    wanted: table.columns.len(),
                });
            }
            table.rows.push(row);
        }
        if table.rows.is_empty() {
            return Err(CsvError::NoRows);
        }
        Ok(table)
    }
}

/// The cells of the CSV row that `line` holds, or none when it is empty.
pub(crate) fn cells_in(line: &str) -> Result<Vec<Cow<'_, str>>, CsvError> {
    let mut rows = Rows {
        rest: line,
        line: 1,
    };
    Ok(rows.next_row()?.map_or_default(|row| row.cells))
}

/// The number in `cell`, as a program writes one: `1200`, `-0.5` or `3e6`.
pub(crate) fn number(cell: &str) -> Option<f64> {
    // Past this a difference of two would be no number any more.
    const LARGEST: f64 = 1e300;
    let number: f64 = cell.parse().ok()?;
    (number.abs() <= LARGEST).then_some(number)
}

/// The rows of a text that are still to be read.
struct Rows<'a> {
    rest: &'a str,
    /// The line that `rest` starts on.
    line: usize,
}

impl<'a> Rows<'a> {
    fn next_row(&mut self) -> Result<Option<CsvRow<'a>>, CsvError> {
        while let Some(rest) = after_line_break(self.rest) {
            self.rest = rest;
            self.line += 1;
        }
        if self.rest.is_empty() {
            return Ok(None);
        }
        let line = self.line;
        let mut cells = Vec::new();
        loop {
            cells.push(self.next_cell()?);
            if let Some(rest) = self.rest.strip_prefix(',') {
                self.rest = rest;
                continue;
            }
            if let Some(rest) = after_line_break(self.rest) {
                self.rest = rest;
                self.line += 1;
            }
            return Ok(Some(CsvRow { line, cells }));
        }
    }

    /// The next cell, without the spaces around it. What is left starts with what ended it.
    fn next_cell(&mut self) -> Result<Cow<'a, str>, CsvError> {
        let from_quote = self.rest.trim_start_matches([' ', '\t']);
        let Some(quoted) = from_quote.strip_prefix('"') else {
            let cell = self.up_to_the_end_of_a_cell();
            return Ok(Cow::Borrowed(cell.trim()));
        };
        let line = self.line;
        let mut cell = Cow::Borrowed("");
        let mut rest = quoted;
        loop {
            let Some((part, after)) = rest.split_once('"') else {
                return Err(CsvError::OpenQuote { line });
            };
            self.line += part.matches('\n').count();
            cell += part;
            let Some(after_two) = after.strip_prefix('"') else {
                self.rest = after;
                break;
            };
            cell += "\"";
            rest = after_two;
        }
        // Some programs go on after the closing quote.
        let more = self.up_to_the_end_of_a_cell().trim_end();
        if !more.is_empty() {
            cell += more;
        }
        Ok(cell)
    }

    fn up_to_the_end_of_a_cell(&mut self) -> &'a str {
        let end = self.rest.find([',', '\n', '\r']).unwrap_or(self.rest.len());
        let (cell, rest) = self.rest.split_at(end);
        self.rest = rest;
        cell
    }
}

/// What comes after the line break that `text` starts with.
fn after_line_break(text: &str) -> Option<&str> {
    text.strip_prefix("\r\n")
        .or_else(|| text.strip_prefix(['\n', '\r']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_read_with_their_quotes_and_lines() {
        let text = "\u{feff}name, \"solved, of 100\" ,note\r\n\r\nHalter,80,\"a \"\"b\"\"\nc\"\n\
            x , ,\"\" d\n\n";
        let table = CsvTable::read(text).unwrap();
        assert_eq!(table.columns, ["name", "solved, of 100", "note"]);
        let rows: Vec<_> = table
            .rows
            .iter()
            .map(|row| (row.line, row.cells.join("|")))
            .collect();
        assert_eq!(
            rows,
            [
                (3, "Halter|80|a \"b\"\nc".to_owned()),
                (5, "x|| d".to_owned())
            ]
        );
    }

    #[test]
    fn a_text_that_is_no_table_says_where() {
        for (text, problem) in [
            ("", CsvError::NoRows),
            ("a,b\n\n", CsvError::NoRows),
            ("a,b\n1,2\n\"x\ny,3", CsvError::OpenQuote { line: 3 }),
            (
                "a,b\n\"1\n\",2\n1,2,",
                CsvError::CellCount {
                    line: 4,
                    found: 3,
                    wanted: 2,
                },
            ),
        ] {
            assert_eq!(CsvTable::read(text), Err(problem), "{text}");
        }
    }

    #[test]
    fn only_a_plain_number_is_one() {
        assert_eq!(number("-1.5e3"), Some(-1500.0));
        assert_eq!(number("1e300"), Some(1e300));
        for cell in [
            "", "$3", "1,000", "80%", "n/a", "NaN", "inf", "-1e301", "0x1",
        ] {
            assert_eq!(number(cell), None, "{cell}");
        }
    }
}
