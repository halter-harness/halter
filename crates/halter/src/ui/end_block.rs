//! Draws what came of the work on a prompt, above the line that says it is over: the files that changed,
//! the commands that still fail and the last command.

use halter_core::command_result::{CommandResult, CommandVerdict};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::command_words::{failure_words, result_words};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width};
use crate::ui::part_title::{WIDE_FROM, line_counts, one_row};
use crate::ui::step_lines::{cut, cut_front};
use crate::ui::step_row::spans_width;
use crate::ui::theme::{Theme, marks};

/// How many files, and how many failures, are named before the others are counted.
const MOST_ROWS: usize = 5;

/// The columns that the names of the rows take.
const NAMES_WIDTH: usize = 15;
const NARROW_NAMES_WIDTH: usize = 11;

/// The columns kept free between what a row names and its result.
const GAP: usize = 2;

/// What came of the work on a prompt.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WorkResult {
    /// The files that changed as far as that is known, the one that changed most first.
    pub(crate) changed: Vec<ResultFile>,
    /// How many more there are.
    pub(crate) more_changed: u64,
    /// Whether others can have changed too.
    pub(crate) may_be_more: bool,
    /// The commands that failed, with nothing since that settles that. The last command is not among
    /// them.
    pub(crate) not_passed: Vec<ResultCommand>,
    /// The last command that ran with every change made, or none when no file changed.
    pub(crate) last_command: Option<ResultLast>,
}

/// The last command of the work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResultLast {
    /// This one.
    Ran(ResultCommand),
    /// None ran after the last change.
    NoneAfterTheChange,
}

/// A file that changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultFile {
    pub(crate) path: String,
    /// How many lines were added and removed, or none when nobody can tell.
    pub(crate) lines: Option<(usize, usize)>,
}

/// A command and how it went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultCommand {
    pub(crate) command: String,
    /// None when it failed without an exit code.
    pub(crate) result: Option<CommandResult>,
}

/// The rows for `work`, in a window `width` columns wide.
pub(crate) fn end_block(work: &WorkResult, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let mut rows = Rows {
        lines: Vec::new(),
        width,
        names: NAMES_WIDTH,
        theme,
    };
    let is_narrow = rows.is_narrow();
    if is_narrow {
        rows.names = NARROW_NAMES_WIDTH;
    }
    rows.add_changed(work);
    let mut name = "Not passed";
    for failed in work.not_passed.iter().take(MOST_ROWS) {
        rows.add_command(std::mem::take(&mut name), failed);
    }
    let more = work.not_passed.len().saturating_sub(MOST_ROWS);
    if more > 0 {
        rows.add_words("", &format!("{more} more"), theme.quiet);
    }
    let name = if is_narrow {
        "Last run"
    } else {
        "Last command"
    };
    match &work.last_command {
        Some(ResultLast::Ran(last)) => rows.add_command(name, last),
        Some(ResultLast::NoneAfterTheChange) => {
            let words = if is_narrow {
                "none after that"
            } else {
                "None ran after the last change."
            };
            rows.add_words(name, words, theme.amber);
        }
        None => {}
    }
    rows.lines
}

/// The rows so far, and how they are drawn.
struct Rows<'a> {
    lines: Vec<Line<'static>>,
    width: usize,
    /// The columns that the names take.
    names: usize,
    theme: &'a Theme,
}

impl Rows<'_> {
    fn is_narrow(&self) -> bool {
        self.width < WIDE_FROM
    }

    fn add_changed(&mut self, work: &WorkResult) {
        let mut name = "Changed";
        for file in work.changed.iter().take(MOST_ROWS) {
            let counts = file.lines.map_or_else(Vec::new, |(added, removed)| {
                line_counts(added, removed, self.theme)
            });
            let room = self.room_beside(&counts);
            let path = cut_front(&one_row(&file.path), room);
            self.add(std::mem::take(&mut name), path, self.theme.text, counts);
        }
        let hidden = work.changed.len().saturating_sub(MOST_ROWS) as u64 + work.more_changed;
        if hidden > 0 {
            let noun = if hidden == 1 { "file" } else { "files" };
            let words = format!("{hidden} more {noun}");
            let page = vec![Span::styled("/diff", Style::new().fg(self.theme.faint))];
            let words = cut(&words, self.room_beside(&page));
            self.add(std::mem::take(&mut name), words, self.theme.quiet, page);
        }
        if work.may_be_more {
            let words = if name.is_empty() {
                "others not known"
            } else {
                "not known"
            };
            self.add_words(name, words, self.theme.quiet);
        }
    }

    fn add_command(&mut self, name: &'static str, ran: &ResultCommand) {
        let verdict = ran.result.as_ref().map(|result| result.verdict);
        let (mark, colour) = match verdict {
            None | Some(CommandVerdict::Failed) => (marks::FAILED, self.theme.red),
            Some(CommandVerdict::NotKnown) => ("", self.theme.amber),
            Some(CommandVerdict::Passed | CommandVerdict::Ended) => ("", self.theme.quiet),
        };
        let words = match &ran.result {
            Some(result) if result.verdict != CommandVerdict::Failed => result_words(result),
            Some(result) if result.tests.is_some() || !self.is_narrow() => failure_words(result),
            Some(_) | None => "failed".to_owned(),
        };
        let command = one_row(&ran.command);
        // The command keeps half of the row where it is that long.
        let room = self.room_beside(&[]);
        let kept = display_width(&command).min(room / 2) + GAP;
        let words = cut(
            format!("{mark} {words}").trim_start(),
            room.saturating_sub(kept),
        );
        let result = vec![Span::styled(words, Style::new().fg(colour))];
        let command = cut(&command, self.room_beside(&result));
        self.add(name, command, self.theme.text, result);
    }

    fn add_words(&mut self, name: &'static str, words: &str, colour: Color) {
        let words = cut(words, self.room_beside(&[]));
        self.add(name, words, colour, Vec::new());
    }

    /// The columns that are left beside a row's name and its `result`.
    fn room_beside(&self, result: &[Span]) -> usize {
        let taken = match spans_width(result) {
            0 => 0,
            result => result + GAP,
        };
        self.width
            .saturating_sub(TEXT_START + MARGIN + self.names + taken)
    }

    fn add(
        &mut self,
        name: &'static str,
        words: String,
        colour: Color,
        result: Vec<Span<'static>>,
    ) {
        let names = self.names;
        let mut spans = vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(marks::RAIL, Style::new().fg(self.theme.rail)),
            Span::raw("  "),
            Span::styled(format!("{name:<names$}"), Style::new().fg(self.theme.faint)),
        ];
        let used = display_width(&words);
        spans.push(Span::styled(words, Style::new().fg(colour)));
        if !result.is_empty() {
            let gap = self.room_beside(&result) + GAP - used;
            spans.push(Span::raw(" ".repeat(gap)));
            spans.extend(result);
        }
        self.lines.push(Line::from(spans));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    fn ran(command: &str, code: i32, output: &str) -> ResultCommand {
        ResultCommand {
            command: command.to_owned(),
            result: Some(CommandResult::new(command, code, output)),
        }
    }

    fn file(path: &str, lines: Option<(usize, usize)>) -> ResultFile {
        ResultFile {
            path: path.to_owned(),
            lines,
        }
    }

    fn nothing() -> WorkResult {
        WorkResult {
            changed: Vec::new(),
            more_changed: 0,
            may_be_more: false,
            not_passed: Vec::new(),
            last_command: None,
        }
    }

    /// The rows without the rail before them.
    fn rows(work: &WorkResult, width: usize) -> Vec<String> {
        let lines = end_block(work, width, &DARK);
        let words = |line: &Line| {
            let line = line.to_string();
            let words = line.strip_prefix("   │  ").expect("the rail goes on");
            assert!(display_width(&line) <= width - MARGIN, "{line}");
            words.trim_end().to_owned()
        };
        lines.iter().map(words).collect()
    }

    #[test]
    fn the_end_tells_what_changed_what_still_fails_and_the_last_command() {
        let work = WorkResult {
            changed: vec![file("src/a.py", Some((39, 7))), file("logo.png", None)],
            not_passed: vec![ran("ruff check src", 1, "")],
            last_command: Some(ResultLast::Ran(ran("pytest -q", 0, "22 passed in 0.1s"))),
            ..nothing()
        };
        assert_eq!(
            rows(&work, 60),
            [
                "Changed        src/a.py                      +39 −7",
                "               logo.png",
                "Not passed     ruff check src         ✗ exit code 1",
                "Last command   pytest -q                  22 passed",
            ]
        );
        assert_eq!(
            rows(&work, 40),
            [
                "Changed    src/a.py      +39 −7",
                "           logo.png",
                "Not passed ruff chec…  ✗ failed",
                "Last run   pytest -q  22 passed",
            ]
        );
    }

    #[test]
    fn a_long_list_ends_with_how_many_more_there_are() {
        let mut work = WorkResult {
            changed: (1..=7)
                .map(|number| file(&format!("{number}.py"), Some((1, 0))))
                .collect(),
            more_changed: 3,
            not_passed: (1..=6)
                .map(|number| ran(&format!("make {number}"), 2, ""))
                .collect(),
            last_command: Some(ResultLast::NoneAfterTheChange),
            ..nothing()
        };
        let shown = rows(&work, 80);
        assert!(shown[4].starts_with("               5.py"), "{shown:#?}");
        assert!(
            shown[5].starts_with("               5 more files"),
            "{shown:#?}"
        );
        assert!(shown[5].ends_with("/diff"), "{shown:#?}");
        assert!(shown[10].starts_with("               make 5"), "{shown:#?}");
        assert_eq!(
            shown[11..],
            [
                "               1 more",
                "Last command   None ran after the last change.",
            ]
        );
        assert_eq!(rows(&work, 40)[12], "Last run   none after that");

        work.changed.truncate(6);
        work.more_changed = 0;
        assert!(rows(&work, 80)[5].starts_with("               1 more file "));
    }

    #[test]
    fn a_window_of_any_width_has_the_rows() {
        let work = WorkResult {
            changed: vec![file("src/a.py", Some((39, 7)))],
            more_changed: 12_345,
            not_passed: vec![ran("ruff check src", 1, "")],
            last_command: Some(ResultLast::NoneAfterTheChange),
            ..nothing()
        };
        for width in 1..=120 {
            assert_eq!(end_block(&work, width, &DARK).len(), 4, "{width}");
        }
        assert_eq!(rows(&work, 40)[1], "           12345 more f…  /diff");
    }

    #[test]
    fn what_nobody_knows_is_said() {
        let mut work = WorkResult {
            may_be_more: true,
            last_command: Some(ResultLast::Ran(ran("make docs | tail", 0, ""))),
            ..nothing()
        };
        assert_eq!(
            rows(&work, 60),
            [
                "Changed        not known",
                "Last command   make docs | tail    result not known",
            ]
        );
        work.changed = vec![file("a.py", Some((1, 0)))];
        work.last_command = Some(ResultLast::Ran(ResultCommand {
            command: "make".to_owned(),
            result: None,
        }));
        assert_eq!(
            rows(&work, 60)[1..],
            [
                "               others not known",
                "Last command   make                        ✗ failed",
            ]
        );
    }

    #[test]
    fn a_result_is_red_only_when_it_failed_and_never_green() {
        for (command, code, colour) in [
            ("make", 2, DARK.red),
            ("make", 0, DARK.quiet),
            ("make | tail", 0, DARK.amber),
        ] {
            let work = WorkResult {
                last_command: Some(ResultLast::Ran(ran(command, code, ""))),
                ..nothing()
            };
            let lines = end_block(&work, 80, &DARK);
            let result = lines[0].spans.last().unwrap();
            assert_eq!(result.style.fg, Some(colour), "{command}: {code}");
        }
    }
}
