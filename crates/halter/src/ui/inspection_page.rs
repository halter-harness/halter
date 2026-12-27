//! The page /inspect shows in place of the conversation: the faults that the last inspection showed,
//! of which the user ticks those that the model gets.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::ops::Range;

use halter_core::attached_files::{Attached, with_attached};
use halter_core::event::{EndReason, Entry, Line as RecordLine};
use halter_core::helper_run::HelperOutcome;
use halter_core::inspection::{Broken, Fault};
use halter_core::unseen_characters::with_unseen_written_out;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::text_log::{end_of_helper, fault_text, in_one_row};
use crate::ui::file_differences::said;
use crate::ui::item_lines::{MARGIN, TEXT_START, why_it_ended, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::notes_page::marked;
use crate::ui::theme::Theme;

/// How far a fault's words start right of its box.
const INDENT: usize = 4;

/// The most rows of the screen that a command takes, and what it printed. `r` shows all of both.
const MOST_ROWS: usize = 6;

/// What the model is told of the faults that the user picked. They come beside it as a file does, since
/// neither what the inspector wrote nor what a command printed is the user's own words.
const HANDED_OVER: &str = "\
Somebody who did not see how you worked has tried out your work and reports the problems in [1]. Each comes with a command that was run on it and what that printed.

A report can be right about what the command shows and still wrong about what was asked for. So take them one at a time:

- Run the command and see for yourself. Files that it made outside the project are gone, so make them again where it needs them, or try the same thing your own way.
- Read again what I asked for about it.
- Where the work does not do what I asked for, fix it.
- Where what I asked for allows what the work does, leave it as it is and say why.

What worked before has to keep working.";

/// The faults, which of them are ticked and the one the user is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InspectionPage {
    faults: Vec<Fault>,
    /// Why the inspection was over before all of the work was tried, if it was.
    ended_early: Option<String>,
    /// The places of the faults that the model is to get.
    ticked: BTreeSet<usize>,
    /// The place of the fault that the keys act on.
    chosen: usize,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To send this message to the model.
    HandOver(String),
    /// To hand over faults, though none is ticked.
    NoneTicked,
    /// To read this text, which is all of a fault.
    Read(String),
    /// To inspect the work again.
    Again,
}

impl InspectionPage {
    /// The page of the last inspection in the record `lines`, with no fault ticked, or none when it
    /// showed no fault or the session has gone on since: the faults can be gone by then.
    pub(crate) fn of_the_last(lines: &[RecordLine]) -> Option<InspectionPage> {
        let last = lines.iter().rfind(|line| {
            matches!(
                line.entry,
                Entry::Inspected { .. } | Entry::PromptStarted { .. } | Entry::Rewound { .. }
            )
        })?;
        let Entry::Inspected {
            helper, findings, ..
        } = &last.entry
        else {
            return None;
        };
        (!findings.is_empty()).then(|| InspectionPage {
            faults: findings.clone(),
            ended_early: ended_early(lines, *helper),
            ticked: BTreeSet::new(),
            chosen: 0,
        })
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => self.chosen = (self.chosen + 1).min(self.faults.len() - 1),
            KeyCode::Char(' ') => {
                if !self.ticked.remove(&self.chosen) {
                    self.ticked.insert(self.chosen);
                }
            }
            KeyCode::Enter if self.ticked.is_empty() => return Asked::NoneTicked,
            KeyCode::Enter => return Asked::HandOver(self.message()),
            KeyCode::Char('r') => {
                let fault = &self.faults[self.chosen];
                return Asked::Read(fault_text(self.chosen + 1, fault));
            }
            KeyCode::Char('i') => return Asked::Again,
            _ => {}
        }
        Asked::Nothing
    }

    /// The message with the ticked faults, as the inspector wrote them.
    fn message(&self) -> String {
        let mut text = String::new();
        let ticked = self.ticked.iter().map(|place| &self.faults[*place]);
        for (number, fault) in (1..).zip(ticked) {
            if number > 1 {
                text.push('\n');
            }
            let broken = match &fault.broken {
                Broken::Words(words) => format!("What was asked for: {words}"),
                Broken::TestFile(file) => format!("A test of the project that fails: {file}"),
            };
            // Writing to a string never fails.
            let _ = write!(
                text,
                "## Problem {number}\n\n{}\n\n{broken}\n\nCommand:\n\n{}\n\nWhat it printed:\n\n{}\n",
                fault.problem,
                set_in(&fault.command),
                set_in(&fault.printed),
            );
        }
        let problems = Attached {
            name: "problems".to_owned(),
            uri: "halter:inspection".to_owned(),
            text: Some(text),
        };
        with_attached(HANDED_OVER, &[problems])
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(&self, keys: &KeyNames) -> Vec<KeyHint> {
        let tick = if self.ticked.contains(&self.chosen) {
            "take the tick away"
        } else {
            "tick this fault"
        };
        let send = match self.ticked.len() {
            0 => None,
            count => Some(format!("send {count} to the model")),
        };
        let mut hints = Vec::new();
        if self.faults.len() > 1 {
            hints.push(KeyHint::new("↑ ↓", "choose"));
        }
        hints.push(KeyHint::new("space", tick));
        hints.extend(send.map(|send| KeyHint::new(keys.send, send)));
        hints.extend([
            KeyHint::new("r", "read all of this fault"),
            KeyHint::new("i", "inspect the work again"),
        ]);
        hints
    }

    /// The page's lines for a window `width` columns wide, which of them are the chosen fault's and
    /// how many stand above the first one.
    pub(crate) fn lines(
        &self,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let quiet = Style::new().fg(theme.quiet);
        let mut lines = said("Faults that the inspector showed", width, bold);
        let about = "The model has not seen them. Tick those that it should look at. Most are real, \
                     and some are not what you asked for.";
        lines.extend(said(about, width, quiet));
        if let Some(early) = &self.ended_early {
            lines.extend(said(early, width, quiet));
        }
        let above_the_first = lines.len() + 1;
        let mut chosen_lines = 0..0;
        for (place, fault) in self.faults.iter().enumerate() {
            lines.push(Line::default());
            let start = lines.len();
            let is_chosen = place == self.chosen;
            let rows = fault_rows(fault, self.ticked.contains(&place), width, theme);
            lines.extend(marked(rows, is_chosen, width, theme));
            if is_chosen {
                chosen_lines = start..lines.len();
            }
        }
        (lines, chosen_lines, above_the_first)
    }
}

/// Why the inspection by the helper number `inspector` in `lines` was over before all of the work was
/// tried, or none when it came to its end.
pub(crate) fn ended_early(lines: &[RecordLine], inspector: u32) -> Option<String> {
    let why = match end_of_helper(lines, inspector)? {
        HelperOutcome::Ended {
            end: EndReason::Completed,
        } => return None,
        HelperOutcome::Ended { end } => why_it_ended(end),
        HelperOutcome::CutOff => "It was cut off.".into(),
    };
    Some(format!("Not all of the work was tried. {why}"))
}

/// `text` set in as a block of a message, which no line in it can end.
fn set_in(text: &str) -> String {
    let lines: Vec<String> = text.lines().map(|line| format!("    {line}")).collect();
    lines.join("\n")
}

/// The rows of a fault: its box and its problem, what is broken, the command and what that printed.
fn fault_rows(
    fault: &Fault,
    is_ticked: bool,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let room = width.saturating_sub(TEXT_START + MARGIN + INDENT).max(1);
    let text = Style::new().fg(theme.text);
    let quiet = Style::new().fg(theme.quiet);
    let tick = if is_ticked { "[x] " } else { "[ ] " };
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    for row in wrap(&in_one_row(&fault.problem), room) {
        let before = if rows.is_empty() { tick } else { "    " };
        rows.push(vec![Span::styled(before, text), Span::styled(row, text)]);
    }
    let mut add = |shown: Vec<String>, style: Style| {
        let row = |row| vec![Span::raw(" ".repeat(INDENT)), Span::styled(row, style)];
        rows.extend(shown.into_iter().map(row));
    };
    let broken = match &fault.broken {
        Broken::Words(words) => format!("You asked: {}", in_one_row(words)),
        Broken::TestFile(file) => format!("A test of the project fails: {}", in_one_row(file)),
    };
    add(wrap(&broken, room), quiet);
    for (heading, shown) in [("Command:", &fault.command), ("Printed:", &fault.printed)] {
        add(vec![heading.to_owned()], quiet);
        add(first_rows(shown, room), text);
    }
    rows
}

/// The first rows of `text`, and how many more there are.
fn first_rows(text: &str, room: usize) -> Vec<String> {
    let text = with_unseen_written_out(text).replace('\t', "    ");
    let mut rows = wrap(text.trim_end(), room);
    let more = rows.len().saturating_sub(MOST_ROWS);
    // One row less would be there in place of the words on it.
    if more > 1 {
        rows.truncate(MOST_ROWS);
        rows.push(format!("… and {more} more rows"));
    }
    rows
}

#[cfg(test)]
mod tests {
    use halter_core::attached_files::own_words;
    use halter_core::session::Event;

    use super::*;
    use crate::ui::key_names::MAC;
    use crate::ui::sample::{inspection, prompt_started, session_started, two_faults};
    use crate::ui::theme::DARK;

    fn lines_of(events: impl IntoIterator<Item = Event>) -> Vec<RecordLine> {
        let lines = events.into_iter().map(|event| match event {
            Event::Recorded(line) => line,
            other => panic!("not a line: {other:?}"),
        });
        lines.collect()
    }

    fn page() -> InspectionPage {
        let lines = lines_of(inspection(5, "completed", &two_faults()));
        InspectionPage::of_the_last(&lines).unwrap()
    }

    #[test]
    fn only_faults_of_the_work_as_it_is_now_have_a_page() {
        assert_eq!(InspectionPage::of_the_last(&[]), None);
        let mut lines = lines_of([session_started(), prompt_started(1, "00:00.000", "go")]);
        assert_eq!(InspectionPage::of_the_last(&lines), None);
        lines.extend(lines_of(inspection(2, "completed", &two_faults())));
        let page = InspectionPage::of_the_last(&lines).unwrap();
        assert_eq!(page.faults.len(), 2);
        assert_eq!(page.ended_early, None);

        let none = lines_of(inspection(5, "completed", &serde_json::json!([])));
        let later = [none, lines_of([prompt_started(5, "01:00.000", "more")])];
        for later in later {
            let lines = [lines.clone(), later].concat();
            assert_eq!(InspectionPage::of_the_last(&lines), None);
        }
    }

    #[test]
    fn the_model_gets_the_ticked_faults_and_no_other() {
        let mut page = page();
        assert_eq!(page.take_key(KeyCode::Enter), Asked::NoneTicked);
        page.take_key(KeyCode::Char(' '));
        page.take_key(KeyCode::Down);
        page.take_key(KeyCode::Down);
        page.take_key(KeyCode::Char(' '));
        let Asked::HandOver(both) = page.take_key(KeyCode::Enter) else {
            panic!("two are ticked");
        };
        page.take_key(KeyCode::Up);
        page.take_key(KeyCode::Char(' '));
        let Asked::HandOver(second) = page.take_key(KeyCode::Enter) else {
            panic!("one is ticked");
        };

        let first = "## Problem 1\n\nA leap day is refused in 2028.\n\n\
             What was asked for: fix the failing date test\n\nCommand:\n\n    python - <<'END'\n    \
             from dates import valid\n    print(valid(2028, 2, 29))\n    END\n\nWhat it printed:\n\n    \
             False\n";
        assert!(
            both.contains(&format!("\">\n{first}\n## Problem 2")),
            "{both}"
        );
        // Neither the inspector nor what a command printed can speak for the user.
        assert_eq!(own_words(&both), HANDED_OVER);
        assert!(
            both.contains("## Problem 2\n\nThe tests of the week"),
            "{both}"
        );
        assert!(!second.contains("leap day"), "{second}");
        let test = "A test of the project that fails: tests/test_week.py";
        assert!(second.contains(test), "{second}");
        assert!(
            second.contains("## Problem 1\n\nThe tests of the week"),
            "{second}"
        );
    }

    #[test]
    fn a_single_fault_offers_no_choice_and_its_first_row_is_told() {
        let page = page();
        let choose = KeyHint::new("↑ ↓", "choose");
        assert_eq!(page.keys(&MAC)[0], choose);
        let (_, chosen, above_the_first) = page.lines(80, &DARK);
        assert_eq!(chosen.start, above_the_first);

        let mut one = page;
        one.faults.truncate(1);
        assert!(!one.keys(&MAC).contains(&choose));
    }

    #[test]
    fn a_fault_can_be_read_whole_and_the_work_inspected_again() {
        let mut page = page();
        page.take_key(KeyCode::Down);
        let Asked::Read(text) = page.take_key(KeyCode::Char('r')) else {
            panic!("the pager shows it");
        };
        assert!(
            text.starts_with("2. The tests of the week view fail."),
            "{text}"
        );
        assert!(text.contains("1 failed"), "{text}");
        assert_eq!(page.take_key(KeyCode::Char('i')), Asked::Again);
        assert_eq!(page.take_key(KeyCode::Esc), Asked::Close);
    }

    #[test]
    fn a_long_output_is_cut_only_where_that_saves_a_row() {
        let rows = |count: usize| first_rows(&"row\n".repeat(count), 20);
        assert_eq!(rows(MOST_ROWS + 1), ["row"; MOST_ROWS + 1]);
        let cut = rows(MOST_ROWS + 2);
        assert_eq!(cut.len(), MOST_ROWS + 1);
        assert_eq!(cut[MOST_ROWS], "… and 2 more rows");
    }
}
