//! Draws what came of the work on a prompt, above the line that says it is over: the files that changed,
//! the checkboxes of the work, the commands that still fail and the last command.

use std::fmt::Write as _;

use halter_core::command_result::{CommandResult, CommandVerdict};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use crate::command_words::{failure_words, fewest_words, result_words};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width};
use crate::ui::part_title::{WIDE_FROM, line_counts, one_row};
use crate::ui::step_lines::{cut, cut_front};
use crate::ui::step_row::spans_width;
use crate::ui::theme::{Theme, marks};

/// How many files, and how many failures, are named before the others are counted.
const MOST_ROWS: usize = 5;

/// How many items with a checkbox are named before the others are counted.
const MOST_ITEMS: usize = 8;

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
    /// The file with the checkboxes of the work, where the user named one.
    pub(crate) list: Option<ResultList>,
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

/// A file with checkboxes once the work is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultList {
    pub(crate) path: String,
    pub(crate) items: ResultItems,
    /// How many items fewer there are than before the work.
    pub(crate) fewer: usize,
}

/// The items with a checkbox in a file once the work is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResultItems {
    Read(Vec<ResultItem>),
    /// There are none, since the file is gone.
    Gone,
    /// Nobody can tell, since the file can't be read any more.
    NotReadable,
}

impl ResultList {
    /// Whether the work changed something in it that the user has to know.
    pub(crate) fn has_news(&self) -> bool {
        match &self.items {
            ResultItems::Read(items) => {
                self.fewer > 0 || items.iter().any(|item| item.tick.step().is_some())
            }
            ResultItems::Gone | ResultItems::NotReadable => true,
        }
    }
}

/// An item with a checkbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResultItem {
    pub(crate) text: String,
    pub(crate) tick: ResultTick,
}

/// Whether an item has a tick, and what was known of the work when it got it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResultTick {
    Open,
    /// It had one before the work began.
    FromBefore,
    /// It got one while no step could have set it.
    SetOutside,
    /// This `step` set it, after a run of the tests with every change made. The `result` is none when
    /// that run ended without an exit code.
    SetAfterTests {
        step: usize,
        result: Option<CommandResult>,
    },
    /// This `step` set it, with no run of the tests after the last change.
    SetWithoutTests {
        step: usize,
    },
}

impl ResultTick {
    /// How soon an item with it is named where there is no room for all: first what came of this work,
    /// then what is open.
    fn rank(self) -> usize {
        match self {
            ResultTick::SetOutside
            | ResultTick::SetAfterTests { .. }
            | ResultTick::SetWithoutTests { .. } => 0,
            ResultTick::Open => 1,
            ResultTick::FromBefore => 2,
        }
    }

    /// The step that set it, or none when no step did.
    fn step(self) -> Option<usize> {
        match self {
            ResultTick::Open | ResultTick::FromBefore | ResultTick::SetOutside => None,
            ResultTick::SetAfterTests { step, .. } | ResultTick::SetWithoutTests { step } => {
                Some(step)
            }
        }
    }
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
    if let Some(list) = &work.list {
        rows.add_list(
            list,
            !work.not_passed.is_empty() || work.last_command.is_some(),
        );
    }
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

    fn add_command(&mut self, name: &str, ran: &ResultCommand) {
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
        let words = format!("{mark} {words}");
        self.add_with_result(name, &one_row(&ran.command), (words.trim_start(), colour));
    }

    /// Adds the items of `list`, with an empty row before them and one after them where more `follows`.
    fn add_list(&mut self, list: &ResultList, follows: bool) {
        let has_room = !self.is_narrow();
        if has_room && !self.lines.is_empty() {
            self.add_words("", "", self.theme.text);
        }
        let mut name = cut_front(&one_row(&list.path), self.names - 1);
        let amber = self.theme.amber;
        match &list.items {
            ResultItems::Read(items) => self.add_items(&mut name, items),
            ResultItems::Gone => self.add_words(&name, "The file is gone.", amber),
            ResultItems::NotReadable => {
                self.add_words(&name, "The file can't be read any more.", amber);
            }
        }
        if list.fewer > 0 {
            let noun = if list.fewer == 1 { "item" } else { "items" };
            let words = format!("{} {noun} fewer than before this prompt.", list.fewer);
            self.add_words(&name, &words, amber);
        }
        if has_room && follows {
            self.add_words("", "", self.theme.text);
        }
    }

    fn add_items(&mut self, name: &mut String, items: &[ResultItem]) {
        let mut shown: Vec<usize> = (0..items.len()).collect();
        shown.sort_by_key(|at| items[*at].tick.rank());
        shown.truncate(MOST_ITEMS);
        shown.sort_unstable();
        let hidden = (0..items.len()).filter(|at| shown.binary_search(at).is_err());
        let hidden: Vec<&ResultItem> = hidden.map(|at| &items[at]).collect();
        let shown: Vec<&ResultItem> = shown.into_iter().map(|at| &items[at]).collect();
        for (at, item) in shown.iter().enumerate() {
            let has_tick = item.tick != ResultTick::Open;
            let text = format!(
                "[{}] {}",
                if has_tick { 'x' } else { ' ' },
                one_row(&item.text)
            );
            let (words, short, colour) = self.tick_words(item.tick);
            let has_room = display_width(&words) <= self.room_for_result(&text);
            let words = if has_room && !self.is_narrow() {
                words
            } else {
                short
            };
            self.add_with_result(&std::mem::take(name), &text, (&words, colour));
            let Some(step) = item.tick.step() else {
                continue;
            };
            let is_same = |item: &&ResultItem| item.tick.step() == Some(step);
            let together = items.iter().filter(is_same).count();
            if together > 1 && !shown[at + 1..].iter().any(is_same) {
                let words = format!("These {together} were ticked at once.");
                self.add_words("", &words, self.theme.faint);
            }
        }
        if !hidden.is_empty() {
            let noun = if hidden.len() == 1 { "item" } else { "items" };
            let open = hidden.iter().filter(|item| item.tick == ResultTick::Open);
            let mut words = format!("{} more {noun}, {} open", hidden.len(), open.count());
            let new = hidden.iter().filter(|item| item.tick.rank() == 0).count();
            if new > 0 {
                write!(words, ", {new} ticked now").expect("a string takes text");
            }
            self.add_words("", &words, self.theme.quiet);
        }
    }

    /// What is said beside an item with this `tick`, the same in few words, and its colour. A tick is never
    /// green, since it is only what the model says.
    fn tick_words(&self, tick: ResultTick) -> (String, String, Color) {
        let theme = self.theme;
        let (words, short, colour) = match tick {
            ResultTick::Open => ("open", "open", theme.amber),
            ResultTick::FromBefore => ("ticked before this prompt", "before", theme.faint),
            ResultTick::SetOutside => ("ticked outside the steps", "outside", theme.faint),
            ResultTick::SetWithoutTests { .. } => {
                ("no test run after the last change", "no tests", theme.amber)
            }
            ResultTick::SetAfterTests { result, .. } => return self.tests_words(result),
        };
        (words.to_owned(), short.to_owned(), colour)
    }

    /// How the tests went that ran before a tick, as [`Self::tick_words`] tells it.
    fn tests_words(&self, result: Option<CommandResult>) -> (String, String, Color) {
        let verdict = result.map_or(CommandVerdict::Failed, |result| result.verdict);
        let (mark, colour) = match verdict {
            CommandVerdict::Failed => ("✗ ", self.theme.red),
            CommandVerdict::NotKnown => ("", self.theme.amber),
            CommandVerdict::Passed | CommandVerdict::Ended => ("", self.theme.quiet),
        };
        let words = match &result {
            Some(result) if result.tests.is_some() || verdict == CommandVerdict::NotKnown => {
                result_words(result)
            }
            Some(result) => format!("exit code {}", result.exit_code),
            None => "the tests did not finish".to_owned(),
        };
        let short = match &result {
            Some(result) if result.tests.is_some() => fewest_words(result),
            Some(result) if verdict != CommandVerdict::NotKnown => {
                format!("exit {}", result.exit_code)
            }
            Some(_) => "not known".to_owned(),
            None => "stopped".to_owned(),
        };
        (
            format!("when ticked: {mark}{words}"),
            format!("{mark}{short}"),
            colour,
        )
    }

    /// The columns for what stands at the end of a row with `text`, which keeps half of it where it is
    /// that long.
    fn room_for_result(&self, text: &str) -> usize {
        let room = self.room_beside(&[]);
        room.saturating_sub(display_width(text).min(room / 2) + GAP)
    }

    /// Adds `text` with the words of its `result` at the end of the row, in their colour.
    fn add_with_result(&mut self, name: &str, text: &str, result: (&str, Color)) {
        let (words, colour) = result;
        let words = cut(words, self.room_for_result(text));
        let result = vec![Span::styled(words, Style::new().fg(colour))];
        let text = cut(text, self.room_beside(&result));
        self.add(name, text, self.theme.text, result);
    }

    fn add_words(&mut self, name: &str, words: &str, colour: Color) {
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

    fn add(&mut self, name: &str, words: String, colour: Color, result: Vec<Span<'static>>) {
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
            list: None,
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

    fn item(text: &str, tick: ResultTick) -> ResultItem {
        ResultItem {
            text: text.to_owned(),
            tick,
        }
    }

    fn after_tests(step: usize, command: &str, code: i32, output: &str) -> ResultTick {
        ResultTick::SetAfterTests {
            step,
            result: Some(CommandResult::new(command, code, output)),
        }
    }

    fn with_list(items: Option<Vec<ResultItem>>, fewer: usize) -> WorkResult {
        let path = "todo.md".to_owned();
        WorkResult {
            list: Some(ResultList {
                path,
                items: items.map_or(ResultItems::Gone, ResultItems::Read),
                fewer,
            }),
            ..nothing()
        }
    }

    #[test]
    fn each_item_says_what_the_tests_said_when_it_was_ticked() {
        let items = vec![
            item("Read", ResultTick::FromBefore),
            item("Write", after_tests(1, "pytest", 0, "31 passed in 1s")),
            item(
                "Test",
                after_tests(2, "pytest", 1, "1 failed, 30 passed in 1s"),
            ),
            item("Ship", after_tests(3, "pytest | grep x", 0, "")),
            item("Tell", ResultTick::SetWithoutTests { step: 4 }),
            item("Rest", after_tests(5, "python3 -m unittest", 0, "")),
            item("Wait", ResultTick::SetOutside),
            item("Plan", ResultTick::Open),
        ];
        let work = with_list(Some(items), 0);
        assert_eq!(
            rows(&work, 80),
            [
                "todo.md        [x] Read                       ticked before this prompt",
                "               [x] Write                         when ticked: 31 passed",
                "               [x] Test              when ticked: ✗ 1 failed, 30 passed",
                "               [x] Ship                   when ticked: result not known",
                "               [x] Tell               no test run after the last change",
                "               [x] Rest                        when ticked: exit code 0",
                "               [x] Wait                        ticked outside the steps",
                "               [ ] Plan                                            open",
            ]
        );
        assert_eq!(
            rows(&work, 40),
            [
                "todo.md    [x] Read      before",
                "           [x] Write  31 passed",
                "           [x] Test  ✗ 1 failed",
                "           [x] Ship   not known",
                "           [x] Tell    no tests",
                "           [x] Rest      exit 0",
                "           [x] Wait     outside",
                "           [ ] Plan        open",
            ]
        );
    }

    #[test]
    fn a_long_item_leaves_less_to_say_of_its_tick() {
        let words = "Refuse a file whose first row has a name twice";
        let items = [
            after_tests(1, "pytest", 1, "1 failed, 30 passed in 1s"),
            ResultTick::SetWithoutTests { step: 2 },
            after_tests(3, "pytest", 0, "31 passed in 1s"),
        ];
        let items = items.map(|tick| item(words, tick)).into();
        assert_eq!(
            rows(&with_list(Some(items), 0), 80),
            [
                "todo.md        [x] Refuse a file whose first row has a nam…  ✗ 1 failed",
                "               [x] Refuse a file whose first row has a name …  no tests",
                "               [x] Refuse a file whose first r…  when ticked: 31 passed",
            ]
        );
    }

    #[test]
    fn a_tick_is_never_green_and_red_where_the_tests_failed() {
        for (tick, colour) in [
            (ResultTick::Open, DARK.amber),
            (ResultTick::FromBefore, DARK.faint),
            (ResultTick::SetOutside, DARK.faint),
            (ResultTick::SetWithoutTests { step: 1 }, DARK.amber),
            (after_tests(1, "pytest", 0, "3 passed in 1s"), DARK.quiet),
            (after_tests(1, "pytest", 1, "3 failed in 1s"), DARK.red),
            (after_tests(1, "pytest | grep x", 0, ""), DARK.amber),
            (
                ResultTick::SetAfterTests {
                    step: 1,
                    result: None,
                },
                DARK.red,
            ),
        ] {
            let lines = end_block(&with_list(Some(vec![item("Write", tick)]), 0), 80, &DARK);
            let result = lines[0].spans.last().unwrap();
            assert_eq!(result.style.fg, Some(colour), "{tick:?}");
        }
    }

    #[test]
    fn items_that_one_step_ticked_say_so_under_the_last_of_them_in_sight() {
        let ticked = |step| ResultTick::SetWithoutTests { step };
        let mut items = vec![
            item("a", ticked(1)),
            item("b", ResultTick::Open),
            item("c", ticked(1)),
            item("d", ticked(2)),
        ];
        let words = |items: &[ResultItem]| -> Vec<String> {
            let rows = rows(&with_list(Some(items.to_vec()), 0), 100);
            let rows = rows.iter().map(|row| row["todo.md        ".len()..].trim());
            rows.map(|row| row.split("   ").next().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            words(&items),
            [
                "[x] a",
                "[ ] b",
                "[x] c",
                "These 2 were ticked at once.",
                "[x] d"
            ]
        );

        items.extend((5..=9).map(|number| item(&number.to_string(), ticked(2))));
        items.push(item("10", ResultTick::Open));
        let shown = words(&items);
        assert_eq!(
            shown[8..],
            [
                "[x] 9",
                "These 6 were ticked at once.",
                "2 more items, 2 open"
            ]
        );
        items.truncate(9);
        assert_eq!(words(&items)[10], "1 more item, 1 open");
    }

    #[test]
    fn a_long_list_names_first_what_this_work_ticked_then_what_is_open() {
        let items = |before: usize, now: usize, open: usize| -> Vec<ResultItem> {
            let ticks = std::iter::repeat_n(ResultTick::FromBefore, before)
                .chain((0..now).map(|step| ResultTick::SetWithoutTests { step }))
                .chain(std::iter::repeat_n(ResultTick::Open, open));
            let items = ticks.enumerate();
            items
                .map(|(at, tick)| item(&format!("{at}"), tick))
                .collect()
        };
        let shown = |items| -> Vec<String> {
            let rows = rows(&with_list(Some(items), 0), 100);
            let rows = rows.iter().map(|row| row["todo.md        ".len()..].trim());
            rows.map(|row| row.split("   ").next().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            shown(items(10, 2, 8)),
            [
                "[x] 10",
                "[x] 11",
                "[ ] 12",
                "[ ] 13",
                "[ ] 14",
                "[ ] 15",
                "[ ] 16",
                "[ ] 17",
                "12 more items, 2 open"
            ]
        );
        let all_new = shown(items(1, 10, 1));
        assert_eq!(all_new[0], "[x] 1");
        assert_eq!(all_new[8], "4 more items, 1 open, 2 ticked now");
    }

    #[test]
    fn a_list_that_lost_items_or_is_gone_says_so() {
        let open = vec![item("Write", ResultTick::Open)];
        let shown = rows(&with_list(Some(open), 2), 80);
        assert_eq!(
            shown[1],
            "               2 items fewer than before this prompt."
        );
        assert_eq!(
            rows(&with_list(Some(Vec::new()), 1), 80),
            ["todo.md        1 item fewer than before this prompt."]
        );
        assert_eq!(
            rows(&with_list(None, 0), 80),
            ["todo.md        The file is gone."]
        );
        let mut work = with_list(None, 0);
        work.list.as_mut().unwrap().items = ResultItems::NotReadable;
        assert_eq!(
            rows(&work, 80),
            ["todo.md        The file can't be read any more."]
        );
    }

    #[test]
    fn a_list_has_empty_rows_around_it_where_there_is_room() {
        let mut work = with_list(Some(vec![item("Write", ResultTick::Open)]), 0);
        work.list.as_mut().unwrap().path = "docs/release-checklist.md".to_owned();
        work.changed = vec![file("a.py", Some((1, 0)))];
        work.last_command = Some(ResultLast::NoneAfterTheChange);
        let names = |work: &WorkResult| -> Vec<String> {
            let rows = rows(work, 80);
            let names = rows
                .iter()
                .map(|row| row.chars().take(14).collect::<String>());
            names.map(|name| name.trim_end().to_owned()).collect()
        };
        assert_eq!(
            names(&work),
            ["Changed", "", "…-checklist.md", "", "Last command"]
        );
        assert_eq!(rows(&work, 40).len(), 3);
        work.not_passed = vec![ran("make", 2, "")];
        work.last_command = None;
        assert_eq!(names(&work)[3..], ["", "Not passed"]);
        work.not_passed.clear();
        assert_eq!(names(&work).len(), 3, "nothing follows the list");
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
