//! The page /helpers shows in place of the conversation: the helpers that the session has asked,
//! with what each was asked and what it used.

use halter_core::event::EndReason;
use halter_core::helper_run::HelperOutcome;
use halter_core::meter::tokens_in_request;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::text_log::in_one_row;
use crate::ui::columns::{Column, Value, laid_out};
use crate::ui::file_differences::said;
use crate::ui::item_lines::{MARGIN, TEXT_START, dollars, token_count, why_it_ended};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::listed_helpers::{HelperEnd, ListedHelper, role_name};
use crate::ui::settings_page::PageLines;
use crate::ui::theme::{Theme, marks};

const COLUMNS: [Column; 8] = [
    column("Question", 0),
    column("Helper", 2),
    column("Model", 3),
    column("Calls", 6),
    column("Input tokens", 5),
    column("Output tokens", 4),
    column("Cost", 1),
    column("State", 0),
];

const fn column(heading: &'static str, goes: u8) -> Column {
    Column {
        heading,
        above: "",
        goes,
    }
}

/// The helpers of the session.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HelpersPage {
    helpers: Vec<ListedHelper>,
    /// The row of the table that the keys are for.
    chosen: usize,
}

/// What a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// The page goes away.
    Close,
    /// The conversation of the helper with this number is shown.
    Open(u32),
}

impl HelpersPage {
    /// The page on the newest helper.
    pub(crate) fn new(helpers: Vec<ListedHelper>) -> HelpersPage {
        HelpersPage {
            chosen: helpers.len().saturating_sub(1),
            helpers,
        }
    }

    /// Takes in the helpers as they are after one started or ended.
    pub(crate) fn changed(&mut self, helpers: Vec<ListedHelper>) {
        self.helpers = helpers;
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Esc | KeyCode::Char('q') => return Asked::Close,
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => {
                self.chosen = (self.chosen + 1).min(self.helpers.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                if let Some(helper) = self.helpers.get(self.chosen) {
                    return Asked::Open(helper.number);
                }
            }
            _ => {}
        }
        Asked::Nothing
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(&self, keys: &KeyNames) -> Vec<KeyHint> {
        let open = (!self.helpers.is_empty())
            .then(|| KeyHint::new(keys.send, "read the helper's own conversation"));
        let back = KeyHint::new(keys.escape, "back to the conversation");
        open.into_iter().chain([back]).collect()
    }

    /// The page's rows for a window `width` columns wide.
    pub(crate) fn lines(&self, width: usize, theme: &Theme) -> PageLines {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let quiet = Style::new().fg(theme.quiet);
        let mut lines = said("Helpers", width, bold);
        lines.push(Line::default());
        let Some(chosen) = self.helpers.get(self.chosen) else {
            let none = "No helper has run in this session. With explorers on in /settings, the \
                        model can hand one a question about the code.";
            lines.extend(said(none, width, quiet));
            let end = lines.len();
            return PageLines::all_in_sight(lines, 0..end);
        };
        let rows: Vec<Vec<Value>> = self
            .helpers
            .iter()
            .map(|helper| values(helper, theme))
            .collect();
        let room = width.saturating_sub(TEXT_START + MARGIN);
        let laid = laid_out(&COLUMNS, &rows, room, theme);
        for heading in laid.headings {
            let mut spans = vec![Span::raw(" ".repeat(TEXT_START))];
            spans.extend(heading);
            lines.push(Line::from(spans));
        }
        let first = lines.len();
        for (index, row) in laid.rows.into_iter().enumerate() {
            lines.push(self.row(index, row, width, theme));
        }
        lines.extend([Line::default(), Line::default()]);
        let words_from = lines.len();
        lines.extend(about(chosen, width, theme));
        PageLines::with_words_about_a_row(lines, first, first + self.chosen, words_from)
    }

    fn row(
        &self,
        index: usize,
        values: Vec<Span<'static>>,
        width: usize,
        theme: &Theme,
    ) -> Line<'static> {
        let is_chosen = index == self.chosen;
        let mark = if is_chosen { marks::CHOSEN } else { " " };
        let mut line = Line::from(vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(mark, Style::new().fg(theme.amber)),
            Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
        ]);
        line.extend(values);
        if is_chosen {
            // The fill reaches the edge of the window.
            let rest = " ".repeat(width.saturating_sub(line.width()));
            line.push_span(Span::raw(rest));
            line = line.style(Style::new().bg(theme.chosen_fill));
        }
        line
    }
}

/// What the chosen helper was asked, in full, and why it stopped when it didn't answer.
fn about(helper: &ListedHelper, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    let mut lines = said(asked(helper), width, Style::new().fg(theme.text));
    let why = match helper.end.as_ref().map(|end| &end.outcome) {
        None
        | Some(HelperOutcome::Ended {
            end: EndReason::Completed,
        }) => return lines,
        Some(HelperOutcome::Ended { end }) => why_it_ended(end),
        Some(HelperOutcome::CutOff) => "Halter was stopped while it ran.".into(),
    };
    lines.push(Line::default());
    lines.extend(said(&why, width, Style::new().fg(theme.quiet)));
    lines
}

fn asked(helper: &ListedHelper) -> &str {
    helper.question.as_deref().unwrap_or("The finished work")
}

/// The values of a helper's row, in the order of `COLUMNS`. What is not known stays empty.
fn values(helper: &ListedHelper, theme: &Theme) -> Vec<Value> {
    let used = helper.end.as_ref().map(|end| end.used);
    let of = |value: Option<String>| (value.unwrap_or_default(), theme.quiet);
    let question = in_one_row(asked(helper).trim());
    vec![
        (question, theme.text),
        of(Some(role_name(helper.role).to_owned())),
        of(Some(in_one_row(&helper.model))),
        of(used.map(|used| used.turns.to_string())),
        of(used.map(|used| token_count(tokens_in_request(&used.usage)))),
        of(used.map(|used| token_count(used.usage.output_tokens))),
        of(used.and_then(|used| used.cost_usd).map(dollars)),
        state(helper.end.as_ref(), theme),
    ]
}

/// Whether a helper runs, or how it ended, in a word or two.
fn state(end: Option<&HelperEnd>, theme: &Theme) -> Value {
    let Some(end) = end else {
        return ("running".to_owned(), theme.teal);
    };
    let (words, colour) = match &end.outcome {
        HelperOutcome::CutOff => ("cut off", theme.red),
        HelperOutcome::Ended { end } => match end {
            EndReason::Completed => ("done", theme.quiet),
            EndReason::Cancelled => ("stopped", theme.quiet),
            EndReason::TurnCap
            | EndReason::TimeCap
            | EndReason::CostCap
            | EndReason::CostUnknown
            | EndReason::OutputLimit
            | EndReason::ContextFull { .. } => ("hit a limit", theme.red),
            EndReason::Refused
            | EndReason::NoUsableReply
            | EndReason::CheckFailed
            | EndReason::CheckNotRun
            | EndReason::ModelError { .. } => ("failed", theme.red),
        },
    };
    (words.to_owned(), colour)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::listed_helpers::listed_helpers;
    use crate::ui::listed_helpers::tests::a_record_with_helpers;
    use crate::ui::theme::DARK;

    fn page() -> HelpersPage {
        HelpersPage::new(listed_helpers(&a_record_with_helpers()))
    }

    fn text(page: &HelpersPage) -> String {
        let lines = page.lines(120, &DARK).lines.into_iter();
        let rows: Vec<String> = lines.map(|line| line.to_string()).collect();
        rows.join("\n")
    }

    #[test]
    fn the_keys_move_between_the_helpers_and_open_the_chosen_one() {
        let mut page = page();
        for (code, asked) in [
            (KeyCode::Enter, Asked::Open(4)),
            (KeyCode::Down, Asked::Nothing),
            (KeyCode::Enter, Asked::Open(4)),
            (KeyCode::Up, Asked::Nothing),
            (KeyCode::Enter, Asked::Open(3)),
            (KeyCode::Down, Asked::Nothing),
            (KeyCode::Enter, Asked::Open(4)),
            (KeyCode::Char('x'), Asked::Nothing),
            (KeyCode::Esc, Asked::Close),
            (KeyCode::Char('q'), Asked::Close),
        ] {
            assert_eq!(page.take_key(code), asked, "{code:?}");
        }
        let mut empty = HelpersPage::new(Vec::new());
        assert_eq!(empty.take_key(KeyCode::Enter), Asked::Nothing);
        assert!(text(&empty).contains("No helper has run in this session."));
    }

    #[test]
    fn a_helper_that_did_not_answer_says_why_below_the_table() {
        let mut page = page();
        assert!(text(&page).contains("Halter was stopped while it ran."));
        page.take_key(KeyCode::Up);
        assert!(text(&page).contains("Halter stopped at the turn limit."));
        page.take_key(KeyCode::Up);
        let done = text(&page);
        assert!(done.trim_end().ends_with("The finished work"), "{done}");
    }

    #[test]
    fn each_way_to_end_has_a_word() {
        for (outcome, word) in [
            (None, "running"),
            (Some(HelperOutcome::CutOff), "cut off"),
            (Some(ended(EndReason::Completed)), "done"),
            (Some(ended(EndReason::Cancelled)), "stopped"),
            (Some(ended(EndReason::TimeCap)), "hit a limit"),
            (
                Some(ended(EndReason::ContextFull { largest: None })),
                "hit a limit",
            ),
            (Some(ended(EndReason::Refused)), "failed"),
            (Some(ended(EndReason::NoUsableReply)), "failed"),
        ] {
            let mut helper = listed_helpers(&a_record_with_helpers()).remove(0);
            helper.end = outcome.map(|outcome| HelperEnd {
                outcome,
                ..helper.end.take().unwrap()
            });
            assert_eq!(state(helper.end.as_ref(), &DARK).0, word);
        }
    }

    fn ended(end: EndReason) -> HelperOutcome {
        HelperOutcome::Ended { end }
    }
}
