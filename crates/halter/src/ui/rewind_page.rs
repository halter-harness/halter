//! The page a rewind is chosen on: the places to go back to, and then what going back to the
//! chosen one would do.

use halter_core::checkpoints::CheckpointFailure;
use halter_core::receipt::{LeftAloneReason, Receipt, RewindKind};
use halter_core::rewind::{RewindRefused, RewindTo};
use halter_core::rewind_plan::Include;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::job_numbers::job_numbers;
use crate::ui::gate_question::{SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::item_lines::{MARGIN, TEXT_START, plain, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::rewind_menu::RewindMenu;
use crate::ui::rewind_receipt::{self, Tense};
use crate::ui::step_lines::cut;
use crate::ui::theme::Theme;

/// What a key on the page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing more: the page has dealt with it.
    Nothing,
    /// To scroll the page, when it is the arrows or the page keys.
    Scroll,
    /// To close the page.
    Close,
    /// To have the session say what this rewind would do.
    Preview(RewindTo),
    /// To have the session read what this rewind would change in each file.
    Differences(RewindTo),
    /// To have the session do this rewind.
    Rewind(RewindTo),
}

/// The menu, and the preview of the place chosen on it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RewindPage {
    menu: RewindMenu,
    preview: Option<Preview>,
}

/// What a rewind to the chosen place would do, as far as it is known.
#[derive(Debug, Clone, PartialEq)]
struct Preview {
    /// The rewind that was last asked about, or that is being done.
    to: RewindTo,
    known: Known,
    /// Since when the answer has been in sight.
    shown_at: Option<Timestamp>,
    differences: Differences,
}

/// How far the page is with showing what changes in each file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Differences {
    NotAsked,
    /// The session reads the files.
    Reading,
    /// It could not, for this reason.
    Failed(String),
}

/// Which line of a preview holds the text of the prompt it goes back to.
const PROMPT_LINE: usize = 1;

/// What the session said about a rewind.
#[derive(Debug, Clone, PartialEq)]
enum Known {
    /// Nothing yet.
    Awaited,
    /// What it would do to the files and the conversation.
    Would(Box<Receipt>),
    /// That it can't be done, and why.
    Cannot {
        why: RewindRefused,
        /// The background jobs that run, which a rewind of the conversation alone stops too.
        jobs: Vec<u32>,
    },
    /// Nothing more: the user chose it, and it is being done.
    Underway,
}

impl RewindPage {
    /// The page with `menu` on it and nothing chosen yet.
    pub(crate) fn new(menu: RewindMenu) -> RewindPage {
        RewindPage {
            menu,
            preview: None,
        }
    }

    /// Whether a key pressed at `now` counts. What a rewind would do has to be in sight a moment
    /// before a key can start it, so a second press of the key that asked for it can't. One that
    /// comes too early starts the wait again, so a key that is held down never counts.
    pub(crate) fn takes_key_at(&mut self, code: KeyCode, now: Timestamp) -> bool {
        match &mut self.preview {
            Some(preview)
                if starts_a_rewind(code)
                    && !settled(preview.shown_at, SETTLE_AFTER_THE_SAME_KEY, now) =>
            {
                preview.shown_at = None;
                false
            }
            Some(_) | None => true,
        }
    }

    /// Notes that the page is drawn at `now`.
    pub(crate) fn drawn_at(&mut self, now: Timestamp) {
        // A key pressed while the files are read is meant for the pager they open in.
        if let Some(preview) = &mut self.preview
            && preview.differences != Differences::Reading
        {
            match preview.known {
                Known::Would(_) | Known::Cannot { .. } => {
                    preview.shown_at.get_or_insert(now);
                }
                Known::Awaited | Known::Underway => {}
            }
        }
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        let Some(preview) = &self.preview else {
            return self.key_in_menu(code);
        };
        let kind = match code {
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown => {
                return Asked::Scroll;
            }
            KeyCode::Esc => {
                // One that is underway can't be called back, so there is nothing to go back to.
                if preview.known == Known::Underway {
                    return Asked::Close;
                }
                self.preview = None;
                return Asked::Nothing;
            }
            KeyCode::Char('i' | 'I') if preview.offers_the_cut_off() => {
                let include = preview.to.include;
                return self.ask(Include {
                    interrupted: !include.interrupted,
                    ..include
                });
            }
            KeyCode::Char('j' | 'J') if preview.offers_the_job_changes() => {
                let include = preview.to.include;
                return self.ask(Include {
                    job_changes: !include.job_changes,
                    ..include
                });
            }
            KeyCode::Char('d' | 'D') => return self.ask_for_differences(),
            KeyCode::Enter => preview.on_return(),
            KeyCode::Char('c' | 'C') => preview
                .can_take_back_the_conversation()
                .then_some(RewindKind::Conversation),
            KeyCode::Char('f' | 'F') => preview.can_put_files_back().then_some(RewindKind::Files),
            _ => None,
        };
        let Some(kind) = kind else {
            return Asked::Nothing;
        };
        let to = RewindTo { kind, ..preview.to };
        self.preview = Some(Preview {
            to,
            known: Known::Underway,
            shown_at: None,
            differences: Differences::NotAsked,
        });
        Asked::Rewind(to)
    }

    fn key_in_menu(&mut self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Up => self.menu.up(),
            KeyCode::Down => self.menu.down(),
            KeyCode::Enter => return self.ask(Include::default()),
            KeyCode::Esc => return Asked::Close,
            _ => {}
        }
        Asked::Nothing
    }

    /// Asks for the preview of the chosen place, with the files that `include` names.
    fn ask(&mut self, include: Include) -> Asked {
        let to = RewindTo {
            target: self.menu.chosen().line,
            kind: RewindKind::FilesAndConversation,
            include,
        };
        self.preview = Some(Preview {
            to,
            known: Known::Awaited,
            shown_at: None,
            differences: Differences::NotAsked,
        });
        Asked::Preview(to)
    }

    fn ask_for_differences(&mut self) -> Asked {
        match &mut self.preview {
            Some(preview)
                if preview.can_show_differences()
                    && preview.differences != Differences::Reading =>
            {
                preview.differences = Differences::Reading;
                preview.shown_at = None;
                Asked::Differences(preview.to)
            }
            Some(_) | None => Asked::Nothing,
        }
    }

    /// Takes the session's answer about what the rewind `to` would change in each file: the files
    /// or why they could not be read. Returns the place it goes back to when the files are to be
    /// shown now, or none when they are no longer waited for.
    pub(crate) fn differences_read(
        &mut self,
        to: RewindTo,
        problem: Option<&CheckpointFailure>,
    ) -> Option<String> {
        let preview = self.preview.as_mut()?;
        if preview.to != to || preview.differences != Differences::Reading {
            return None;
        }
        if let Some(problem) = problem {
            preview.differences = Differences::Failed(problem.to_string());
            return None;
        }
        preview.differences = Differences::NotAsked;
        Some(self.menu.chosen().name.clone())
    }

    /// Takes the session's answer about the rewind `to`. One that is no longer waited for, since
    /// the user went on to another or chose this one, is dropped.
    pub(crate) fn would(&mut self, to: RewindTo, receipt: Box<Receipt>) {
        if let Some(preview) = &mut self.preview
            && preview.to == to
            && preview.known == Known::Awaited
        {
            preview.known = Known::Would(receipt);
        }
    }

    /// Takes why the rewind `to` can't be done, whether it was asked about or underway, while
    /// these background `jobs` run.
    pub(crate) fn cannot(&mut self, to: RewindTo, why: RewindRefused, jobs: Vec<u32>) {
        if let Some(preview) = &mut self.preview
            && preview.to == to
            && matches!(preview.known, Known::Awaited | Known::Underway)
        {
            preview.known = Known::Cannot { why, jobs };
        }
    }

    /// The page's lines at `now` for a window `width` columns wide, and the line that has to
    /// stay in sight, if one has to.
    pub(crate) fn lines(
        &self,
        now: Timestamp,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Option<usize>) {
        match &self.preview {
            None => {
                let (lines, chosen) = self.menu.lines(now, width, theme);
                (lines, Some(chosen))
            }
            Some(preview) => (self.preview_lines(preview, width, theme), None),
        }
    }

    /// The same for a low window: a preview without its empty rows and without the prompt's
    /// text, which the menu shows too.
    pub(crate) fn tight_lines(
        &self,
        now: Timestamp,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Option<usize>) {
        let (mut lines, chosen) = self.lines(now, width, theme);
        if self.preview.is_some() {
            lines.remove(PROMPT_LINE);
            lines.retain(|line| line.iter().any(|span| !span.content.trim().is_empty()));
        }
        (lines, chosen)
    }

    fn preview_lines(&self, preview: &Preview, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let room = width.saturating_sub(TEXT_START + MARGIN);
        let indented = |spans: Vec<Span<'static>>| {
            let mut line = vec![Span::raw(" ".repeat(TEXT_START))];
            line.extend(spans);
            Line::from(line)
        };
        let place = self.menu.chosen();
        let about = plain(place.about.trim());
        let title = format!("Rewind to {}", place.name);
        let mut lines = vec![
            indented(vec![Span::styled(
                cut(&title, room),
                Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
            )]),
            indented(vec![Span::styled(
                cut(about.lines().next().unwrap_or_default(), room),
                Style::new().fg(theme.quiet),
            )]),
            Line::default(),
            Line::default(),
        ];
        let said = |text: &str, colour| {
            wrap(&plain(text), room)
                .into_iter()
                .map(|row| indented(vec![Span::styled(row, Style::new().fg(colour))]))
                .collect::<Vec<_>>()
        };
        match &preview.known {
            Known::Awaited => {
                lines.extend(said("Working out what this would change …", theme.quiet));
            }
            Known::Underway => lines.extend(said("Rewinding …", theme.quiet)),
            Known::Cannot { why, jobs } => {
                lines.extend(said(&format!("{}.", sentence(why)), theme.amber));
                if !jobs.is_empty() && preview.can_take_back_the_conversation() {
                    let jobs = job_numbers(jobs);
                    let stops = format!("A rewind of the conversation stops {jobs} first.");
                    lines.extend(said(&stops, theme.text));
                }
            }
            Known::Would(receipt) => {
                if receipt.restored.is_empty() && receipt.files_untouched.is_none() {
                    lines.extend(said("There are no files to restore.", theme.text));
                    lines.push(Line::default());
                }
                let rows = rewind_receipt::rows(receipt, &place.name, Tense::Future, room, theme);
                lines.extend(rows.into_iter().map(indented));
                if let Some(uncompacted) = place.uncompacted {
                    lines.push(Line::default());
                    lines.extend(said(uncompacted.words(), theme.text));
                }
            }
        }
        lines
    }

    /// The keys the page takes now, each with what it does.
    pub(crate) fn keys(&self, names: &KeyNames) -> Vec<KeyHint> {
        let Some(preview) = &self.preview else {
            return vec![
                KeyHint::new("↑ ↓", "choose"),
                KeyHint::new(names.send, "see what the rewind would change"),
            ];
        };
        let mut keys = Vec::new();
        match preview.on_return() {
            Some(RewindKind::FilesAndConversation) => {
                let both = "rewind the files and the conversation";
                keys.push(KeyHint::new(names.send, both));
                keys.push(KeyHint::new("c", "rewind only the conversation"));
                keys.push(KeyHint::new("f", "rewind only the files"));
            }
            Some(RewindKind::Conversation) => {
                keys.push(KeyHint::new(names.send, "rewind only the conversation"));
            }
            Some(RewindKind::Files) | None => {}
        }
        if preview.can_show_differences() {
            let words = match &preview.differences {
                Differences::NotAsked => "show the diff".to_owned(),
                Differences::Reading => "reading the files …".to_owned(),
                Differences::Failed(why) => {
                    let why = plain(&why.replace('\n', " "));
                    format!("the diff can't be shown: {why}")
                }
            };
            keys.push(KeyHint::new("d", words));
        }
        if preview.offers_the_cut_off() {
            let files = "the files that changed while a command was cut off";
            keys.push(KeyHint::new(
                "i",
                if preview.to.include.interrupted {
                    format!("leave alone {files}")
                } else {
                    format!("also restore {files}")
                },
            ));
        }
        if preview.offers_the_job_changes() {
            let files = "the files that changed while a job ran";
            keys.push(KeyHint::new(
                "j",
                if preview.to.include.job_changes {
                    format!("leave alone {files}")
                } else {
                    format!("also restore {files}")
                },
            ));
        }
        keys
    }

    /// The same keys in fewer words, for a small window. Their order lets them share rows in the
    /// narrowest one.
    pub(crate) fn short_keys(&self, names: &KeyNames) -> Vec<KeyHint> {
        let Some(preview) = &self.preview else {
            return vec![
                KeyHint::new("↑ ↓", "choose"),
                KeyHint::new(names.send, "preview"),
            ];
        };
        let mut keys = Vec::new();
        match preview.on_return() {
            Some(RewindKind::FilesAndConversation) => {
                keys.push(KeyHint::new(names.send, "rewind"));
                keys.push(KeyHint::new("f", "only files"));
                keys.push(KeyHint::new("c", "only conversation"));
            }
            Some(RewindKind::Conversation) => {
                keys.push(KeyHint::new(names.send, "only conversation"));
            }
            Some(RewindKind::Files) | None => {}
        }
        if preview.can_show_differences() {
            let words = match &preview.differences {
                Differences::NotAsked => "diff",
                Differences::Reading => "reading …",
                Differences::Failed(_) => "diff can't be shown",
            };
            keys.push(KeyHint::new("d", words));
        }
        if preview.offers_the_cut_off() {
            keys.push(KeyHint::new(
                "i",
                if preview.to.include.interrupted {
                    "leave the cut-off files"
                } else {
                    "also the cut-off files"
                },
            ));
        }
        if preview.offers_the_job_changes() {
            keys.push(KeyHint::new(
                "j",
                if preview.to.include.job_changes {
                    "leave the job files"
                } else {
                    "also the job files"
                },
            ));
        }
        keys
    }

    /// Whether Esc goes back to the menu rather than closing the page.
    pub(crate) fn goes_back(&self) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|preview| preview.known != Known::Underway)
    }
}

impl Preview {
    /// What the send key takes back: all of it, or the conversation alone when the files can't
    /// be put back. None while that is not known.
    fn on_return(&self) -> Option<RewindKind> {
        if self.can_put_files_back() {
            Some(RewindKind::FilesAndConversation)
        } else if self.can_take_back_the_conversation() {
            Some(RewindKind::Conversation)
        } else {
            None
        }
    }

    fn can_put_files_back(&self) -> bool {
        matches!(&self.known, Known::Would(receipt) if receipt.files_untouched.is_none())
    }

    /// Whether there is a file it would put back.
    fn can_show_differences(&self) -> bool {
        matches!(&self.known, Known::Would(receipt)
            if receipt.files_untouched.is_none() && !receipt.restored.is_empty())
    }

    fn can_take_back_the_conversation(&self) -> bool {
        match &self.known {
            Known::Would(_)
            | Known::Cannot {
                why: RewindRefused::Files(_),
                ..
            } => true,
            Known::Cannot {
                why: RewindRefused::NotATarget(_) | RewindRefused::OlderRecord,
                ..
            }
            | Known::Awaited
            | Known::Underway => false,
        }
    }

    /// Whether there are files that changed while a command was cut off to choose about, or may
    /// be among those the receipt only counts.
    fn offers_the_cut_off(&self) -> bool {
        let Known::Would(receipt) = &self.known else {
            return false;
        };
        self.to.include.interrupted
            || receipt.more_left_alone > 0
            || receipt
                .left_alone
                .iter()
                .any(|left| left.reason == LeftAloneReason::CutOff)
    }

    /// Whether there are files that changed while a background job ran to choose about.
    fn offers_the_job_changes(&self) -> bool {
        matches!(&self.known, Known::Would(receipt)
            if self.to.include.job_changes || receipt.left_beside_jobs > 0)
    }
}

/// Whether the key can start a rewind once a preview is shown.
fn starts_a_rewind(code: KeyCode) -> bool {
    matches!(code, KeyCode::Enter | KeyCode::Char('c' | 'C' | 'f' | 'F'))
}

/// Why a rewind can't be done, as the start of a sentence.
fn sentence(why: &RewindRefused) -> String {
    let text = why.to_string();
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}

#[cfg(test)]
mod tests {
    use halter_core::receipt::{FilesUntouched, RestoreAction, RestoredPath};
    use halter_core::rewind_targets::rewind_targets;
    use jiff::SignedDuration;

    use super::*;
    use crate::ui::key_names::MAC;
    use crate::ui::theme::DARK;

    fn page() -> RewindPage {
        let record: Vec<halter_core::event::Line> =
            include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
                .lines()
                .map(|line| {
                    serde_json::from_str(line).expect("the fixture's lines are record lines")
                })
                .collect();
        let targets = rewind_targets(&record).expect("the record is a new one");
        RewindPage::new(RewindMenu::new(&targets, &record).expect("there are places"))
    }

    fn asked(page: &mut RewindPage) -> RewindTo {
        match page.take_key(KeyCode::Enter) {
            Asked::Preview(to) => to,
            other => panic!("the send key asks for a preview, not {other:?}"),
        }
    }

    /// What the page says below its heading.
    fn said(page: &RewindPage) -> String {
        let (lines, _) = page.lines(Timestamp::UNIX_EPOCH, 100, &DARK);
        let rows = lines[4..].iter().map(|line| {
            let text: String = line.iter().map(|span| span.content.as_ref()).collect();
            text.trim().to_owned()
        });
        rows.collect::<Vec<_>>().join("\n")
    }

    /// A page whose preview puts one file back, and the rewind it is of.
    fn with_a_file() -> (RewindPage, RewindTo) {
        let mut page = page();
        let to = asked(&mut page);
        let file = RestoredPath {
            path: "src/dates.py".to_owned(),
            action: RestoreAction::ContentsPutBack,
            beside_jobs: Vec::new(),
        };
        let receipt = Receipt {
            restored: vec![file],
            ..Receipt::default()
        };
        page.would(to, Box::new(receipt));
        (page, to)
    }

    /// What the page says `key` does.
    fn on(page: &RewindPage, key: &str) -> Option<String> {
        let keys = page.keys(&MAC);
        let hint = keys.into_iter().find(|hint| hint.key == key);
        hint.map(|hint| hint.does)
    }

    /// What the page says `key` does in a small window.
    fn briefly_on(page: &RewindPage, key: &str) -> Option<String> {
        let keys = page.short_keys(&MAC);
        let hint = keys.into_iter().find(|hint| hint.key == key);
        hint.map(|hint| hint.does)
    }

    fn on_d(page: &RewindPage) -> String {
        on(page, "d").expect("the page takes d")
    }

    const D: KeyCode = KeyCode::Char('d');

    #[test]
    fn what_changes_in_each_file_is_read_once_and_then_shown() {
        let (mut page, to) = with_a_file();
        let place = page.menu.chosen().name.clone();
        assert_eq!(on_d(&page), "show the diff");
        assert_eq!(page.take_key(D), Asked::Differences(to));
        assert_eq!(on_d(&page), "reading the files …");
        assert_eq!(page.take_key(D), Asked::Nothing);
        assert_eq!(page.take_key(KeyCode::Down), Asked::Scroll);

        assert_eq!(page.differences_read(to, None), Some(place));
        assert_eq!(page.differences_read(to, None), None, "it is shown once");
        assert_eq!(page.take_key(D), Asked::Differences(to));
    }

    #[test]
    fn files_nobody_waits_for_any_more_are_not_shown() {
        for key in [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('c')] {
            let (mut page, to) = with_a_file();
            page.take_key(D);
            page.take_key(key);
            assert_eq!(page.differences_read(to, None), None, "{key:?}");
        }
        let (mut page, to) = with_a_file();
        page.take_key(D);
        let target = to.target + 1;
        assert_eq!(page.differences_read(RewindTo { target, ..to }, None), None);
    }

    #[test]
    fn why_the_files_cannot_be_shown_is_said_and_they_can_be_asked_for_again() {
        let (mut page, to) = with_a_file();
        page.take_key(D);
        let full = CheckpointFailure::GitFailed {
            problem: "one\ntwo".to_owned(),
        };
        assert_eq!(page.differences_read(to, Some(&full)), None);
        assert_eq!(on_d(&page), "the diff can't be shown: one two");
        let briefly = "diff can't be shown".to_owned();
        assert_eq!(briefly_on(&page, "d"), Some(briefly));
        assert_eq!(page.take_key(D), Asked::Differences(to));
    }

    #[test]
    fn with_no_file_to_put_back_there_is_nothing_to_show() {
        let mut page = page();
        let to = asked(&mut page);
        assert_eq!(page.take_key(D), Asked::Nothing);
        page.would(to, Box::default());
        assert_eq!(page.take_key(D), Asked::Nothing);
        assert!(page.keys(&MAC).iter().all(|hint| hint.key != "d"));
    }

    #[test]
    fn a_key_meant_for_the_pager_does_not_start_the_rewind_when_it_closes() {
        let (mut page, to) = with_a_file();
        let after = |seconds| Timestamp::UNIX_EPOCH + SignedDuration::from_secs(seconds);
        page.drawn_at(after(0));
        page.take_key(D);
        page.drawn_at(after(1));
        assert!(!page.takes_key_at(KeyCode::Enter, after(30)));
        page.differences_read(to, None);
        assert!(!page.takes_key_at(KeyCode::Enter, after(60)));
        page.drawn_at(after(60));
        assert!(page.takes_key_at(KeyCode::Enter, after(62)));
    }

    #[test]
    fn an_answer_about_another_place_is_dropped() {
        let mut page = page();
        let first = asked(&mut page);
        page.take_key(KeyCode::Esc);
        page.take_key(KeyCode::Down);
        let second = asked(&mut page);
        assert_ne!(first.target, second.target);

        page.would(first, Box::default());
        assert_eq!(said(&page), "Working out what this would change …");
        assert_eq!(page.take_key(KeyCode::Enter), Asked::Nothing);

        page.would(second, Box::default());
        assert!(said(&page).starts_with("There are no files to restore."));
    }

    #[test]
    fn an_answer_that_comes_twice_gives_a_rewind_underway_no_keys() {
        let mut page = page();
        let to = asked(&mut page);
        page.would(to, Box::default());
        assert_eq!(page.take_key(KeyCode::Enter), Asked::Rewind(to));
        page.would(to, Box::default());
        assert_eq!(said(&page), "Rewinding …");
        assert_eq!(page.take_key(KeyCode::Enter), Asked::Nothing);
    }

    #[test]
    fn files_the_receipt_only_counts_may_be_a_cut_off_commands_too() {
        let mut page = page();
        let to = asked(&mut page);
        let receipt = Receipt {
            more_left_alone: 1,
            ..Receipt::default()
        };
        page.would(to, Box::new(receipt));
        let files = "the files that changed while a command was cut off";
        assert_eq!(on(&page, "i"), Some(format!("also restore {files}")));
        let with_them = RewindTo {
            include: Include {
                interrupted: true,
                ..Include::default()
            },
            ..to
        };
        assert_eq!(page.take_key(KeyCode::Char('i')), Asked::Preview(with_them));
        page.would(with_them, Box::default());
        assert_eq!(on(&page, "i"), Some(format!("leave alone {files}")));
        let briefly = "leave the cut-off files".to_owned();
        assert_eq!(briefly_on(&page, "i"), Some(briefly));
    }

    #[test]
    fn files_that_changed_beside_a_job_can_be_included_and_left_again() {
        let mut page = page();
        let to = asked(&mut page);
        page.would(to, Box::default());
        assert_eq!(on(&page, "j"), None);
        assert_eq!(page.take_key(KeyCode::Char('j')), Asked::Nothing);

        page.take_key(KeyCode::Esc);
        asked(&mut page);
        let receipt = Receipt {
            left_beside_jobs: 2,
            ..Receipt::default()
        };
        page.would(to, Box::new(receipt));
        let files = "the files that changed while a job ran";
        assert_eq!(on(&page, "j"), Some(format!("also restore {files}")));
        assert_eq!(
            briefly_on(&page, "j"),
            Some("also the job files".to_owned())
        );
        let with_them = RewindTo {
            include: Include {
                job_changes: true,
                ..to.include
            },
            ..to
        };
        assert_eq!(page.take_key(KeyCode::Char('j')), Asked::Preview(with_them));
        page.would(with_them, Box::default());
        assert_eq!(on(&page, "j"), Some(format!("leave alone {files}")));
        assert_eq!(
            briefly_on(&page, "j"),
            Some("leave the job files".to_owned())
        );
        assert_eq!(page.take_key(KeyCode::Char('J')), Asked::Preview(to));
    }

    #[test]
    fn only_a_key_that_starts_a_rewind_waits_until_the_preview_was_seen() {
        let mut page = page();
        let now = Timestamp::UNIX_EPOCH;
        assert!(page.takes_key_at(KeyCode::Enter, now));
        let to = asked(&mut page);
        page.would(to, Box::default());
        page.drawn_at(now);
        for key in [KeyCode::Enter, KeyCode::Char('c'), KeyCode::Char('F')] {
            assert!(!page.takes_key_at(key, now), "{key:?}");
        }
        for key in [KeyCode::Esc, KeyCode::Down, KeyCode::Char('i')] {
            assert!(page.takes_key_at(key, now), "{key:?}");
        }
    }

    #[test]
    fn why_the_files_stay_is_said_and_the_conversation_can_still_go_back() {
        let mut page = page();
        let to = asked(&mut page);
        page.cannot(
            to,
            RewindRefused::Files(FilesUntouched::SnapshotGone),
            Vec::new(),
        );
        assert_eq!(
            said(&page),
            "The files can't be restored: the checkpoint store no longer has the snapshots."
        );
        // The conversation alone stops the running jobs too.
        page.preview.as_mut().unwrap().known = Known::Awaited;
        let gone = RewindRefused::Files(FilesUntouched::SnapshotGone);
        page.cannot(to, gone, vec![1, 3]);
        assert!(
            said(&page).ends_with("\nA rewind of the conversation stops jobs 1 and 3 first."),
            "{}",
            said(&page)
        );
        assert_eq!(
            page.keys(&MAC),
            [KeyHint::new("return", "rewind only the conversation")]
        );
        assert_eq!(
            page.short_keys(&MAC),
            [KeyHint::new("return", "only conversation")]
        );
        assert_eq!(page.take_key(KeyCode::Char('f')), Asked::Nothing);
        assert_eq!(
            page.take_key(KeyCode::Enter),
            Asked::Rewind(RewindTo {
                kind: RewindKind::Conversation,
                ..to
            })
        );
        assert_eq!(said(&page), "Rewinding …");
        assert_eq!(page.keys(&MAC), []);
    }

    #[test]
    fn a_place_that_is_gone_offers_nothing_but_the_way_back() {
        let mut page = page();
        let to = asked(&mut page);
        page.cannot(to, RewindRefused::NotATarget(to.target), vec![1]);
        assert_eq!(page.keys(&MAC), []);
        assert_eq!(page.short_keys(&MAC), []);
        for key in [KeyCode::Enter, KeyCode::Char('c'), KeyCode::Char('i')] {
            assert_eq!(page.take_key(key), Asked::Nothing);
        }
        assert!(page.goes_back());
    }
}
