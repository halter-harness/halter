//! Reads the settings of a `chart` or `table` block and finds its data.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

use crate::csv_table::{CsvError, cells_in};

/// The most names of columns that a failure lists.
const MOST_NAMES: usize = 30;

/// The most letters of a cell, a name or a setting that a failure repeats.
const MOST_LETTERS: usize = 60;

/// How many letters of a path a message repeats. Real ones are shorter, and a whole one can be
/// opened.
const MOST_OF_A_PATH: usize = 300;

/// A code block of a document that shows data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataBlock {
    /// Lines or bars.
    Chart,
    /// Rows.
    Table,
}

impl DataBlock {
    /// The block that a fence with the words `info` after it opens, or none when it is code.
    pub(crate) fn named(info: &str) -> Option<DataBlock> {
        match info.trim() {
            "chart" => Some(DataBlock::Chart),
            "table" => Some(DataBlock::Table),
            _ => None,
        }
    }

    /// The settings that it takes.
    fn known_settings(self) -> &'static [&'static str] {
        match self {
            DataBlock::Chart => &["type", "data", "x", "y", "title", "unit"],
            DataBlock::Table => &["data", "columns"],
        }
    }
}

impl fmt::Display for DataBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DataBlock::Chart => "chart",
            DataBlock::Table => "table",
        })
    }
}

/// Why a block of data can't be shown.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BlockProblem {
    /// A line before the first empty one is no setting.
    #[error("{:?} is no setting; write each as \"name: value\", and the CSV after an empty line", short(.0))]
    NotASetting(String),
    /// A setting that the block doesn't take.
    #[error("it has no setting {:?}, only {}", short(.name), .known.join(", "))]
    UnknownSetting {
        /// The setting's name.
        name: String,
        /// Those it takes.
        known: &'static [&'static str],
    },
    /// The same setting twice.
    #[error("it sets {0} twice")]
    SetTwice(String),
    /// A setting that the block needs is not there.
    #[error("it needs the setting {0}")]
    NoSetting(&'static str),
    /// A kind of chart that Halter doesn't draw.
    #[error("the type is {:?}, and it has to be line or bar", short(.0))]
    UnknownType(String),
    /// It names a file and has a CSV of its own too, or neither.
    #[error("it needs either data, with the path of a CSV, or the CSV itself after an empty line")]
    NotOneSource,
    /// The file it names was not given.
    #[error("the file {} is missing", start_of(.0, MOST_OF_A_PATH))]
    NoFile(String),
    /// The file it names is too large.
    #[error("{0} has more than 10 MB")]
    FileTooLarge(String),
    /// Its data is no CSV that can be shown.
    #[error("{source_name} {problem}")]
    Csv {
        /// The file, or `the CSV`.
        source_name: String,
        /// What is wrong with it.
        problem: CsvError,
    },
    /// A column that the data doesn't have.
    #[error("{source_name} has no column {:?}; it has {}", short(.column), some_of(.columns))]
    NoColumn {
        /// The file, or `the CSV`.
        source_name: String,
        /// The column that was asked for.
        column: String,
        /// Those there are.
        columns: Vec<String>,
    },
    /// A list of columns opens a quote and doesn't close it.
    #[error("the setting {0} has a quote that nothing closes")]
    OpenQuote(&'static str),
    /// The same column twice in one list.
    #[error("the setting {setting} names the column {:?} twice", short(.column))]
    ColumnTwice {
        /// The setting with the list.
        setting: &'static str,
        /// The column.
        column: String,
    },
    /// More columns than fit.
    #[error("it would have {0} columns, and a table has room for 100; name some under columns")]
    TooManyColumns(usize),
    /// A unit that leaves no room for the chart.
    #[error("its unit has more than 20 letters; put it in the title")]
    LongUnit,
    /// A cell of a chart's `y` is no number.
    #[error(
        "{source_name} has {:?} in line {line}, column {:?}, which is no number",
        short(.cell),
        short(.column)
    )]
    NotANumber {
        /// The file, or `the CSV`.
        source_name: String,
        /// The line in it.
        line: usize,
        /// The column.
        column: String,
        /// What stands there.
        cell: String,
    },
    /// More series than a reader can tell apart.
    #[error("it has {0} columns under y, and a chart shows at most 6")]
    TooManySeries(usize),
    /// More bars than fit.
    #[error("it would have {0} bars, and a chart has room for 200; use lines or fewer rows")]
    TooManyBars(usize),
}

/// The first of `names`, and how many more there are.
fn some_of(names: &[String]) -> String {
    let shown: Vec<String> = names
        .iter()
        .take(MOST_NAMES)
        .map(|name| short(name))
        .collect();
    let more = names.len() - shown.len();
    let shown = shown.join(", ");
    if more == 0 {
        shown
    } else {
        format!("{shown} and {more} more")
    }
}

/// The start of `text`, which can be as long as a whole file.
fn short(text: &str) -> String {
    start_of(text, MOST_LETTERS)
}

/// The first `letters` of `text`, with a mark when there are more.
fn start_of(text: &str, letters: usize) -> String {
    let mut shown: String = text.chars().take(letters).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    shown
}

/// Where the rows of a block come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DataSource<'a> {
    /// A CSV at this path.
    File(&'a str),
    /// The CSV in the block itself.
    Inline(&'a str),
}

/// What a block says before its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockSettings<'a> {
    /// Each name with what follows it, quotes and all.
    values: Vec<(&'a str, &'a str)>,
    /// Where its rows come from.
    pub(crate) source: DataSource<'a>,
}

impl<'a> BlockSettings<'a> {
    /// The settings of a `block` with this `text`. Fails on one that the block doesn't take.
    pub(crate) fn read(block: DataBlock, text: &'a str) -> Result<BlockSettings<'a>, BlockProblem> {
        let mut values = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            rest = after;
            if line.trim().is_empty() {
                break;
            }
            let (name, value) = line
                .split_once(':')
                .ok_or_else(|| BlockProblem::NotASetting(line.trim().to_owned()))?;
            let name = name.trim();
            if !block.known_settings().contains(&name) {
                return Err(BlockProblem::UnknownSetting {
                    name: name.to_owned(),
                    known: block.known_settings(),
                });
            }
            if values.iter().any(|(earlier, _)| *earlier == name) {
                return Err(BlockProblem::SetTwice(name.to_owned()));
            }
            values.push((name, value.trim()));
        }
        let file = value_of(&values, "data").map(unquoted);
        let source = match (file, rest.trim().is_empty()) {
            (Some(path), true) => DataSource::File(path),
            (None, false) => DataSource::Inline(rest),
            (Some(_), false) | (None, true) => return Err(BlockProblem::NotOneSource),
        };
        Ok(BlockSettings { values, source })
    }

    /// The value of the setting `name`, when it has one.
    pub(crate) fn value(&self, name: &str) -> Option<&'a str> {
        value_of(&self.values, name).map(unquoted)
    }

    /// The names of columns that the setting `name` lists with commas between them, when it is
    /// there. One that holds a comma has quotes around it, as in a CSV.
    ///
    /// Fails when a quote stays open and when a column comes twice.
    pub(crate) fn columns(&self, name: &'static str) -> Result<Vec<Cow<'a, str>>, BlockProblem> {
        let listed = value_of(&self.values, name).unwrap_or_default();
        let cells = cells_in(listed).map_err(|_| BlockProblem::OpenQuote(name))?;
        let mut names: Vec<Cow<'a, str>> = Vec::new();
        let mut seen = HashSet::new();
        for cell in cells {
            let column = match cell {
                Cow::Borrowed(cell) => Cow::Borrowed(unquoted(cell)),
                Cow::Owned(cell) => Cow::Owned(cell),
            };
            if column.is_empty() {
                continue;
            }
            if !seen.insert(column.clone()) {
                return Err(BlockProblem::ColumnTwice {
                    setting: name,
                    column: column.into_owned(),
                });
            }
            names.push(column);
        }
        Ok(names)
    }

    /// The value of the setting `name`, which the block can't do without.
    pub(crate) fn needed(&self, name: &'static str) -> Result<&'a str, BlockProblem> {
        self.value(name).ok_or(BlockProblem::NoSetting(name))
    }

    /// What a failure calls its data.
    pub(crate) fn source_name(&self) -> String {
        match self.source {
            DataSource::File(path) => start_of(path, MOST_OF_A_PATH),
            DataSource::Inline(_) => "the CSV".to_owned(),
        }
    }
}

/// Where the column `wanted` is in `columns`.
pub(crate) fn place_of(
    wanted: &str,
    columns: &[Cow<'_, str>],
    source_name: &str,
) -> Result<usize, BlockProblem> {
    let place = columns.iter().position(|column| column == wanted);
    place.ok_or_else(|| BlockProblem::NoColumn {
        source_name: source_name.to_owned(),
        column: wanted.to_owned(),
        columns: columns.iter().map(ToString::to_string).collect(),
    })
}

fn value_of<'a>(values: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    let set = values.iter().find(|(set, _)| *set == name);
    set.map(|(_, value)| *value)
        .filter(|value| !value.is_empty())
}

/// `value` without the quotes around it, which people put there as in YAML.
fn unquoted(value: &str) -> &str {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(value)
}
