//! What a background job has printed, as the page about it shows it.

use std::path::Path;
use std::sync::Arc;

use halter_core::newest_job_output::{NewestJobOutput, newest_job_output};
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::ui::item_lines::{MARGIN, TEXT_START, pieces, plain};
use crate::ui::step_lines::as_printed_last;
use crate::ui::theme::Theme;

/// How much of the output is shown at most. More takes long to lay out each time the job prints.
const MOST_SHOWN: u64 = 256 * 1024;

/// The newest output of one job.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShownOutput {
    text: String,
    read_back: ReadBack,
    /// Whether the newest line stays in sight as more comes. While the user reads further up, the
    /// text stands still.
    follows: bool,
    /// The rows as they were last laid out.
    laid_out: Option<LaidOut>,
}

/// What came of reading the output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReadBack {
    /// It was not read yet.
    NotYet,
    /// It was read.
    Text {
        /// Whether there is none.
        is_empty: bool,
        /// Whether more came before what is shown.
        has_more_before: bool,
        /// Why nothing that the job printed after it was saved, when that is so.
        not_saved_after: Option<String>,
    },
    /// It could not be read, for this reason.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
struct LaidOut {
    width: usize,
    theme: Theme,
    rows: Arc<[Line<'static>]>,
}

impl Default for ShownOutput {
    fn default() -> ShownOutput {
        ShownOutput {
            text: String::new(),
            read_back: ReadBack::NotYet,
            follows: true,
            laid_out: None,
        }
    }
}

impl ShownOutput {
    /// Reads the newest output of `job` from the session's `outputs` folder, unless the user reads
    /// further up in what was read before.
    pub(crate) fn read(&mut self, outputs: &Path, job: u32) {
        if !self.follows && matches!(self.read_back, ReadBack::Text { .. }) {
            return;
        }
        match newest_job_output(outputs, job, MOST_SHOWN) {
            Ok(NewestJobOutput {
                text,
                has_more_before,
                not_saved_after,
            }) => {
                self.read_back = ReadBack::Text {
                    is_empty: text.is_empty(),
                    has_more_before,
                    not_saved_after,
                };
                if text != self.text {
                    self.text = text;
                    self.laid_out = None;
                }
            }
            Err(error) => self.read_back = ReadBack::Failed(error.to_string()),
        }
    }

    pub(crate) fn read_back(&self) -> &ReadBack {
        &self.read_back
    }

    pub(crate) fn follows(&self) -> bool {
        self.follows
    }

    /// Sets whether the newest line stays in sight.
    pub(crate) fn follow(&mut self, follows: bool) {
        self.follows = follows;
    }

    /// The output's rows for a window `width` columns wide.
    pub(crate) fn rows(&mut self, width: usize, theme: &Theme) -> Arc<[Line<'static>]> {
        if let Some(laid_out) = &self.laid_out
            && laid_out.width == width
            && laid_out.theme == *theme
        {
            return Arc::clone(&laid_out.rows);
        }
        let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
        let quiet = Style::new().fg(theme.quiet);
        let text = self.text.trim_end_matches('\n');
        let rows: Arc<[Line<'static>]> = text
            .split('\n')
            .filter(|_| !text.is_empty())
            .flat_map(|line| in_rows(&plain(as_printed_last(line)), room))
            .map(|row| {
                Line::from(vec![
                    Span::raw(" ".repeat(TEXT_START)),
                    Span::styled(row, quiet),
                ])
            })
            .collect();
        self.laid_out = Some(LaidOut {
            width,
            theme: *theme,
            rows: Arc::clone(&rows),
        });
        rows
    }
}

/// `line` in rows of at most `room` columns.
fn in_rows(line: &str, room: usize) -> Vec<String> {
    // Most output is plain ASCII, which needs no look at the width of each character.
    if !line.is_ascii() {
        return pieces(line, room);
    }
    if line.len() <= room {
        return vec![line.to_owned()];
    }
    let mut rest = line;
    let mut rows = Vec::new();
    while rest.len() > room {
        let (row, after) = rest.split_at(room);
        rows.push(row.to_owned());
        rest = after;
    }
    rows.push(rest.to_owned());
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::{DARK, LIGHT};

    #[test]
    fn the_rows_fit_the_window_and_take_its_colours_as_these_change() {
        let mut output = ShownOutput {
            text: "abcdefghijkl\n".to_owned(),
            ..ShownOutput::default()
        };
        let around = TEXT_START + MARGIN;
        let shown = |rows: &[Line<'_>]| -> Vec<String> {
            let rows = rows.iter().map(|row| row.to_string().trim().to_owned());
            rows.collect()
        };
        let wide = output.rows(around + 8, &DARK);
        assert_eq!(shown(&wide), ["abcdefgh", "ijkl"]);
        let narrow = output.rows(around + 4, &DARK);
        assert_eq!(shown(&narrow), ["abcd", "efgh", "ijkl"]);
        let light = output.rows(around + 4, &LIGHT);
        assert_eq!(light[0].spans[1].style.fg, Some(LIGHT.quiet));
    }

    #[test]
    fn a_long_line_takes_as_many_rows_as_it_needs() {
        assert_eq!(in_rows("", 3), [""]);
        assert_eq!(in_rows("abc", 3), ["abc"]);
        assert_eq!(in_rows("abcdef", 3), ["abc", "def"]);
        assert_eq!(in_rows("abcdefg", 3), ["abc", "def", "g"]);
        assert_eq!(in_rows("äbcd", 3), ["äbc", "d"]);
    }
}
