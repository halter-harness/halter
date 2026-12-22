//! The page a rewind is chosen on: the places to go back to, and then what going back to the
//! chosen one would do.

use halter_core::receipt::{LeftAloneReason, Receipt, RewindKind};
use halter_core::rewind::{RewindRefused, RewindTo};
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::gate_question::{SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::item_lines::{MARGIN, TEXT_START, plain, wrap};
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
}

/// What the session said about a rewind.
#[derive(Debug, Clone, PartialEq)]
enum Known {
    /// Nothing yet.
    Awaited,
    /// What it would do to the files and the conversation.
    Would(Box<Receipt>),
    /// That it can't be done, and why.
    Cannot(RewindRefused),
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
        if let Some(preview) = &mut self.preview {
            match preview.known {
                Known::Would(_) | Known::Cannot(_) => {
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
                return self.ask(!preview.to.include_interrupted);
            }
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
        });
        Asked::Rewind(to)
    }

    fn key_in_menu(&mut self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Up => self.menu.up(),
            KeyCode::Down => self.menu.down(),
            KeyCode::Enter => return self.ask(false),
            KeyCode::Esc => return Asked::Close,
            _ => {}
        }
        Asked::Nothing
    }

    /// Asks for the preview of the chosen place.
    fn ask(&mut self, include_interrupted: bool) -> Asked {
        let to = RewindTo {
            target: self.menu.chosen().line,
            kind: RewindKind::FilesAndConversation,
            include_interrupted,
        };
        self.preview = Some(Preview {
            to,
            known: Known::Awaited,
            shown_at: None,
        });
        Asked::Preview(to)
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

    /// Takes why the rewind `to` can't be done, whether it was asked about or underway.
    pub(crate) fn cannot(&mut self, to: RewindTo, why: RewindRefused) {
        if let Some(preview) = &mut self.preview
            && preview.to == to
            && matches!(preview.known, Known::Awaited | Known::Underway)
        {
            preview.known = Known::Cannot(why);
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

    fn preview_lines(&self, preview: &Preview, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let room = width.saturating_sub(TEXT_START + MARGIN);
        let indented = |spans: Vec<Span<'static>>| {
            let mut line = vec![Span::raw(" ".repeat(TEXT_START))];
            line.extend(spans);
            Line::from(line)
        };
        let place = self.menu.chosen();
        let about = plain(place.about.trim());
        let title = format!(
            "Rewind to {} · {}",
            place.name,
            about.lines().next().unwrap_or_default()
        );
        let mut lines = vec![
            indented(vec![Span::styled(
                cut(&title, room),
                Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
            )]),
            Line::default(),
        ];
        let said = |text: &str, colour| {
            wrap(&plain(text), room)
                .into_iter()
                .map(|row| indented(vec![Span::styled(row, Style::new().fg(colour))]))
                .collect::<Vec<_>>()
        };
        match &preview.known {
            Known::Awaited => lines.extend(said("Looking at what it would do …", theme.quiet)),
            Known::Underway => lines.extend(said("Rewinding …", theme.quiet)),
            Known::Cannot(why) => lines.extend(said(&format!("{}.", sentence(why)), theme.amber)),
            Known::Would(receipt) => {
                if receipt.restored.is_empty() && receipt.files_untouched.is_none() {
                    lines.extend(said("No file to put back.", theme.quiet));
                }
                let rows = rewind_receipt::rows(receipt, Tense::Future, room, theme);
                lines.extend(rows.into_iter().map(indented));
            }
        }
        lines
    }

    /// The keys the page takes now, in one line or two.
    pub(crate) fn keys(&self, names: &KeyNames) -> Vec<String> {
        let Some(preview) = &self.preview else {
            return vec![format!(
                "{} shows what it would do     ↑ ↓ move",
                names.send
            )];
        };
        let mut keys = Vec::new();
        match preview.on_return() {
            Some(RewindKind::FilesAndConversation) => {
                keys.push(format!("{} files and conversation", names.send));
                keys.push("c conversation only".to_owned());
                keys.push("f files only".to_owned());
            }
            Some(RewindKind::Conversation) => {
                keys.push(format!("{} conversation only", names.send));
            }
            Some(RewindKind::Files) | None => {}
        }
        let mut lines = Vec::new();
        if preview.offers_the_cut_off() {
            lines.push(if preview.to.include_interrupted {
                "i leave alone what a cut-off command changed".to_owned()
            } else {
                "i put back what a cut-off command changed too".to_owned()
            });
        }
        if !keys.is_empty() {
            lines.push(keys.join("     "));
        }
        lines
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

    fn can_take_back_the_conversation(&self) -> bool {
        match &self.known {
            Known::Would(_) | Known::Cannot(RewindRefused::Files(_)) => true,
            Known::Cannot(RewindRefused::NotATarget(_) | RewindRefused::OlderRecord)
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
        self.to.include_interrupted
            || receipt.more_left_alone > 0
            || receipt
                .left_alone
                .iter()
                .any(|left| left.reason == LeftAloneReason::CutOff)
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
    use halter_core::receipt::FilesUntouched;
    use halter_core::rewind_targets::rewind_targets;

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
        let rows = lines[2..].iter().map(|line| {
            let text: String = line.iter().map(|span| span.content.as_ref()).collect();
            text.trim().to_owned()
        });
        rows.collect::<Vec<_>>().join("\n")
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
        assert_eq!(said(&page), "Looking at what it would do …");
        assert_eq!(page.take_key(KeyCode::Enter), Asked::Nothing);

        page.would(second, Box::default());
        assert!(said(&page).starts_with("No file to put back."));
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
        assert_eq!(
            page.take_key(KeyCode::Char('i')),
            Asked::Preview(RewindTo {
                include_interrupted: true,
                ..to
            })
        );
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
        page.cannot(to, RewindRefused::Files(FilesUntouched::SnapshotGone));
        assert_eq!(
            said(&page),
            "The files can't be put back: the checkpoint store no longer has the snapshots."
        );
        assert_eq!(page.keys(&MAC), ["return conversation only"]);
        assert_eq!(page.take_key(KeyCode::Char('f')), Asked::Nothing);
        assert_eq!(
            page.take_key(KeyCode::Enter),
            Asked::Rewind(RewindTo {
                kind: RewindKind::Conversation,
                ..to
            })
        );
        assert_eq!(said(&page), "Rewinding …");
        assert_eq!(page.keys(&MAC), [] as [String; 0]);
    }

    #[test]
    fn a_place_that_is_gone_offers_nothing_but_the_way_back() {
        let mut page = page();
        let to = asked(&mut page);
        page.cannot(to, RewindRefused::NotATarget(to.target));
        assert_eq!(page.keys(&MAC), [] as [String; 0]);
        for key in [KeyCode::Enter, KeyCode::Char('c'), KeyCode::Char('i')] {
            assert_eq!(page.take_key(key), Asked::Nothing);
        }
        assert!(page.goes_back());
    }
}
