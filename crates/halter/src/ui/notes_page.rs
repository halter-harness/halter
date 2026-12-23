//! The page of the user's notes about the project, where a note is kept, discarded, edited or
//! deleted.

use std::ops::Range;

use halter_core::notes::{Note, NoteAnswer};
use halter_core::workspace_path::WorkspacePath;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::project_notes::{ListedNote, Standing};
use crate::ui::gate_question::{SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, wrap};
use crate::ui::note_words::{day_words, gone_words, proposal_words, writer_words};
use crate::ui::theme::{Theme, marks};

/// The lines above the first note: the page's name, an empty line, what Halter does with the
/// notes under it and another empty line.
pub(crate) const HEADING: usize = 4;

/// The columns between two columns of the page.
const GAP: usize = 3;

/// How far the row under a note that waits starts right of its text.
const DETAILS_INDENT: usize = 2;

/// The columns that say who wrote a kept note.
const WRITER_WIDTH: usize = 6;

/// What stands over the kept notes.
const SENT: &str = "Halter sends these to every new session";

/// The notes and the one the user is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotesPage {
    notes: Vec<ListedNote>,
    /// The row the keys act on.
    chosen: usize,
    /// The wait before a key answers another note, once one was answered.
    after_answer: Option<AfterAnswer>,
    /// Whether the last draw had room for all of the chosen note.
    whole_in_sight: bool,
}

/// A note that was just answered. The next one takes its place under the same key, so a key that
/// is held down would answer notes nobody read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct AfterAnswer {
    /// Since when the next note has been in sight.
    shown_at: Option<Timestamp>,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To write this answer about the note.
    Answer(Note, NoteAnswer),
    /// To open the note in the user's editor.
    Edit(Note),
    /// To keep a note that the window has no room to show whole.
    NotInSight,
}

impl NotesPage {
    /// The page on its first note.
    pub(crate) fn new(notes: Vec<ListedNote>) -> NotesPage {
        NotesPage {
            notes,
            chosen: 0,
            after_answer: None,
            whole_in_sight: false,
        }
    }

    /// Takes in the notes as they are after the user changed one, and stays on the same row.
    pub(crate) fn changed(&mut self, notes: Vec<ListedNote>) {
        self.chosen = self.chosen.min(notes.len().saturating_sub(1));
        self.notes = notes;
        self.after_answer = Some(AfterAnswer::default());
        self.whole_in_sight = false;
    }

    /// Whether the page takes a key pressed at `now`: one that answers a note waits until the
    /// note has been in sight a moment, when it took the place of one just answered.
    pub(crate) fn takes_key_at(&mut self, code: KeyCode, now: Timestamp) -> bool {
        let Some(after) = &mut self.after_answer else {
            return true;
        };
        if !matches!(code, KeyCode::Char('y' | 'Y' | 'n' | 'N' | 'x' | 'X')) {
            return true;
        }
        if settled(after.shown_at, SETTLE_AFTER_THE_SAME_KEY, now) {
            self.after_answer = None;
            return true;
        }
        // A key that is held down never settles.
        after.shown_at = None;
        false
    }

    /// Notes that the page is drawn at `now`, and whether all of the chosen note was in sight.
    pub(crate) fn drawn_at(&mut self, now: Timestamp, whole_in_sight: bool) {
        self.whole_in_sight = whole_in_sight;
        if let Some(after) = &mut self.after_answer {
            after.shown_at.get_or_insert(now);
        }
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        if leaves(code) {
            return Asked::Close;
        }
        match code {
            KeyCode::Up => self.go_to(self.chosen.saturating_sub(1)),
            KeyCode::Down => self.go_to(self.chosen + 1),
            KeyCode::Char(letter) => return self.letter(letter.to_ascii_lowercase()),
            _ => {}
        }
        Asked::Nothing
    }

    fn go_to(&mut self, row: usize) {
        let row = row.min(self.notes.len().saturating_sub(1));
        if row != self.chosen {
            self.chosen = row;
            self.after_answer = None;
            self.whole_in_sight = false;
        }
    }

    /// What a letter asks for of the chosen note.
    fn letter(&self, letter: char) -> Asked {
        let Some(ListedNote { note, standing }) = self.notes.get(self.chosen) else {
            return Asked::Nothing;
        };
        match (letter, standing) {
            ('y', Standing::Waiting) if !self.whole_in_sight => Asked::NotInSight,
            ('y', Standing::Waiting) => Asked::Answer(note.clone(), NoteAnswer::Keep),
            ('n', Standing::Waiting) => Asked::Answer(note.clone(), NoteAnswer::Drop),
            ('x', Standing::Kept | Standing::OutOfDate(_)) => {
                Asked::Answer(note.clone(), NoteAnswer::Delete)
            }
            ('e', _) => Asked::Edit(note.clone()),
            _ => Asked::Nothing,
        }
    }

    /// The keys that act on the chosen note, each on a row with what it does, or how to write a
    /// first note.
    pub(crate) fn foot(&self) -> &'static [&'static str] {
        match self.notes.get(self.chosen).map(|listed| &listed.standing) {
            None => &["Type /remember and one line of text to add one."],
            Some(Standing::Waiting) => &[
                "y   keep this note",
                "n   discard it",
                "e   change it in your editor, and keep it",
            ],
            Some(Standing::Kept | Standing::OutOfDate(_)) => {
                &["e   change this note in your editor", "x   delete it"]
            }
        }
    }

    /// The page's lines at `now` for a window `width` columns wide, and which of them are the
    /// chosen note's.
    pub(crate) fn lines(
        &self,
        now: Timestamp,
        time_zone: &TimeZone,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>) {
        let day = |listed: &ListedNote| day_words(&listed.note, now, time_zone);
        let day_width = self
            .notes
            .iter()
            .filter(|listed| listed.standing != Standing::Waiting)
            .map(|listed| display_width(&day(listed)))
            .max()
            .unwrap_or(0);
        let mut lines = vec![self.heading(width, theme)];
        let mut chosen_lines = 0..0;
        let mut under = "";
        for (index, listed) in self.notes.iter().enumerate() {
            let (heading, rows) = match &listed.standing {
                Standing::Waiting => (
                    "Halter won't send these until you keep them",
                    waiting_rows(&listed.note, now, time_zone, width, theme),
                ),
                Standing::Kept => (
                    SENT,
                    kept_rows(&listed.note, &day(listed), day_width, None, width, theme),
                ),
                Standing::OutOfDate(path) => (
                    SENT,
                    kept_rows(
                        &listed.note,
                        &day(listed),
                        day_width,
                        Some(path),
                        width,
                        theme,
                    ),
                ),
            };
            if under != heading {
                // Two empty lines part the two kinds of notes.
                lines.resize(
                    lines.len() + if under.is_empty() { 1 } else { 2 },
                    Line::default(),
                );
                under = heading;
                lines.extend(sentence(heading, width, theme));
                lines.push(Line::default());
            } else if listed.standing == Standing::Waiting {
                lines.push(Line::default());
            }
            let chosen = index == self.chosen;
            let start = lines.len();
            lines.extend(marked(rows, chosen, width, theme));
            if chosen {
                chosen_lines = start..lines.len();
            }
        }
        if self.notes.is_empty() {
            lines.push(Line::default());
            let none =
                "There are no notes yet. Halter sends the ones you keep to every new session.";
            lines.extend(sentence(none, width, theme));
        }
        (lines, chosen_lines)
    }

    /// The page's name, and how many notes wait at the right.
    fn heading(&self, width: usize, theme: &Theme) -> Line<'static> {
        let title = "Notes on this project";
        let waiting = self
            .notes
            .iter()
            .filter(|listed| listed.standing == Standing::Waiting)
            .count();
        let count = match waiting {
            0 => String::new(),
            count => format!("{count} to answer"),
        };
        let used = TEXT_START + title.len() + count.len() + MARGIN;
        Line::from(vec![
            Span::raw(" ".repeat(TEXT_START)),
            Span::styled(title, Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(" ".repeat(width.saturating_sub(used))),
            Span::styled(count, Style::new().fg(theme.amber)),
        ])
    }
}

/// `words` in as many rows as they take.
fn sentence(words: &str, width: usize, theme: &Theme) -> Vec<Line<'static>> {
    wrap(words, text_room(width))
        .into_iter()
        .map(|row| {
            Line::from(vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(row, Style::new().fg(theme.quiet)),
            ])
        })
        .collect()
}

/// Whether the key closes the page.
fn leaves(code: KeyCode) -> bool {
    matches!(code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q'))
}

/// The rows of a note that waits: all of its text, and when it was proposed and what it is about.
fn waiting_rows(
    note: &Note,
    now: Timestamp,
    time_zone: &TimeZone,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let room = text_room(width);
    let mut rows = text_rows(note, room, theme);
    let details = proposal_words(note, now, time_zone);
    for row in wrap(&details, room.saturating_sub(DETAILS_INDENT).max(1)) {
        rows.push(vec![
            Span::raw(" ".repeat(DETAILS_INDENT)),
            Span::styled(row, Style::new().fg(theme.quiet)),
        ]);
    }
    rows
}

/// The rows of a kept note: its day in a column of `day_width`, all of its text and who wrote it,
/// and under that why no session is sent it, when `gone` is the path that is no longer there.
fn kept_rows(
    note: &Note,
    day: &str,
    day_width: usize,
    gone: Option<&WorkspacePath>,
    width: usize,
    theme: &Theme,
) -> Vec<Vec<Span<'static>>> {
    let start = day_width + GAP;
    let room = text_room(width)
        .saturating_sub(start + GAP + WRITER_WIDTH)
        .max(1);
    let mut rows = text_rows(note, room, theme);
    for (index, row) in rows.iter_mut().enumerate() {
        let before = if index == 0 { day } else { "" };
        row.insert(
            0,
            Span::styled(format!("{before:<start$}"), Style::new().fg(theme.quiet)),
        );
    }
    if let Some(first) = rows.first_mut() {
        let used: usize = first.iter().skip(1).map(Span::width).sum();
        first.push(Span::raw(" ".repeat(room.saturating_sub(used) + GAP)));
        first.push(Span::styled(
            writer_words(note),
            Style::new().fg(theme.quiet),
        ));
    }
    for row in gone.map_or_else(Vec::new, |path| wrap(&gone_words(path), room)) {
        rows.push(vec![
            Span::raw(" ".repeat(start)),
            Span::styled(row, Style::new().fg(theme.amber)),
        ]);
    }
    rows
}

/// All of the note's text, in rows of at most `room` columns.
fn text_rows(note: &Note, room: usize, theme: &Theme) -> Vec<Vec<Span<'static>>> {
    wrap(note.text.as_str(), room)
        .into_iter()
        .map(|row| vec![Span::styled(row, Style::new().fg(theme.text))])
        .collect()
}

/// The columns between a page's left edge of text and the right margin.
fn text_room(width: usize) -> usize {
    width.saturating_sub(TEXT_START + MARGIN).max(1)
}

/// The rows as lines, with the mark and the fill of the chosen note when it is.
fn marked(
    rows: Vec<Vec<Span<'static>>>,
    chosen: bool,
    width: usize,
    theme: &Theme,
) -> Vec<Line<'static>> {
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let mark = if chosen && index == 0 {
                marks::CHOSEN
            } else {
                " "
            };
            let mut spans = vec![
                Span::raw(" ".repeat(MARGIN)),
                Span::styled(mark, Style::new().fg(theme.amber)),
                Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
            ];
            spans.extend(row);
            let line = Line::from(spans);
            if !chosen {
                return line;
            }
            // The fill reaches the edge of the window.
            let rest = " ".repeat(width.saturating_sub(line.width()));
            let mut line = line.style(Style::new().bg(theme.chosen_fill));
            line.push_span(Span::raw(rest));
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::note_words::made_up_notes;
    use crate::ui::theme::DARK;

    fn at(second: i64) -> Timestamp {
        let opened: Timestamp = "2026-12-22T14:05:00Z".parse().unwrap();
        opened + jiff::SignedDuration::from_secs(second)
    }

    /// A page of the made-up notes, drawn whole when it was opened.
    fn page() -> NotesPage {
        let mut page = NotesPage::new(made_up_notes());
        page.drawn_at(at(0), true);
        page
    }

    fn answered(asked: &Asked) -> Option<(u64, NoteAnswer)> {
        match asked {
            Asked::Answer(note, answer) => Some((note.number, *answer)),
            Asked::Nothing | Asked::Close | Asked::Edit(_) | Asked::NotInSight => None,
        }
    }

    const DOWN: KeyCode = KeyCode::Down;
    const Y: KeyCode = KeyCode::Char('y');
    const N: KeyCode = KeyCode::Char('n');
    const X: KeyCode = KeyCode::Char('x');

    #[test]
    fn each_key_acts_only_on_a_note_it_fits() {
        let mut page = page();
        assert_eq!(answered(&page.take_key(Y)), Some((3, NoteAnswer::Keep)));
        assert_eq!(answered(&page.take_key(N)), Some((3, NoteAnswer::Drop)));
        assert_eq!(page.take_key(X), Asked::Nothing);
        page.take_key(DOWN);
        page.take_key(DOWN);
        for kept in [2, 1] {
            page.drawn_at(at(1), true);
            assert_eq!(page.take_key(Y), Asked::Nothing);
            assert_eq!(page.take_key(N), Asked::Nothing);
            let deleted = page.take_key(KeyCode::Char('X'));
            assert_eq!(answered(&deleted), Some((kept, NoteAnswer::Delete)));
            let edited = page.take_key(KeyCode::Char('e'));
            assert!(matches!(edited, Asked::Edit(note) if note.number == kept));
            // The second time this is past the last note, and stays on it.
            page.take_key(DOWN);
        }
        for leaves in [KeyCode::Esc, KeyCode::Enter, KeyCode::Char('q')] {
            assert_eq!(page.take_key(leaves), Asked::Close);
        }
    }

    #[test]
    fn the_foot_names_only_the_keys_that_fit_the_chosen_note() {
        let keys = |page: &NotesPage| -> String {
            let rows = page.foot().iter();
            rows.filter_map(|row| row.chars().next()).collect()
        };
        let mut page = page();
        assert_eq!(keys(&page), "yne");
        for _ in 0..2 {
            page.take_key(DOWN);
        }
        assert_eq!(keys(&page), "ex");
        page.take_key(DOWN);
        assert_eq!(keys(&page), "ex");
        let none = NotesPage::new(Vec::new());
        assert_eq!(none.foot().len(), 1);
        assert!(none.foot()[0].contains("/remember"));
    }

    #[test]
    fn a_page_with_no_note_takes_no_answer() {
        let mut page = NotesPage::new(Vec::new());
        page.drawn_at(at(0), true);
        for key in [DOWN, Y, N, X, KeyCode::Char('e')] {
            assert_eq!(page.take_key(key), Asked::Nothing);
        }
    }

    #[test]
    fn a_note_is_kept_only_once_all_of_it_was_in_sight() {
        let mut page = page();
        page.take_key(DOWN);
        assert_eq!(page.take_key(Y), Asked::NotInSight);
        page.drawn_at(at(1), false);
        assert_eq!(page.take_key(Y), Asked::NotInSight);
        assert_eq!(answered(&page.take_key(N)), Some((4, NoteAnswer::Drop)));
        page.drawn_at(at(2), true);
        assert_eq!(answered(&page.take_key(Y)), Some((4, NoteAnswer::Keep)));
    }

    #[test]
    fn a_key_held_down_answers_one_note_and_not_the_next() {
        let mut page = page();
        assert!(page.takes_key_at(Y, at(0)));
        let mut left = made_up_notes();
        left.remove(0);
        page.changed(left);
        assert!(!page.takes_key_at(Y, at(1)));
        page.drawn_at(at(1), true);
        // Each repeat of the key starts the wait again.
        assert!(!page.takes_key_at(Y, at(1)));
        page.drawn_at(at(1), true);
        assert!(!page.takes_key_at(Y, at(1)));
        page.drawn_at(at(2), true);
        assert!(page.takes_key_at(DOWN, at(2)));
        assert!(page.takes_key_at(KeyCode::Char('e'), at(2)));
        assert!(page.takes_key_at(Y, at(3)));
        assert_eq!(answered(&page.take_key(Y)), Some((4, NoteAnswer::Keep)));
    }

    #[test]
    fn a_note_the_user_goes_to_takes_an_answer_at_once() {
        let mut page = page();
        page.changed(made_up_notes());
        page.take_key(DOWN);
        assert!(page.takes_key_at(Y, at(0)));
    }

    #[test]
    fn the_chosen_note_stays_within_the_ones_left() {
        let mut page = page();
        for _ in 0..3 {
            page.take_key(DOWN);
        }
        let mut left = made_up_notes();
        left.truncate(2);
        page.changed(left);
        page.drawn_at(at(5), true);
        assert_eq!(answered(&page.take_key(Y)), Some((4, NoteAnswer::Keep)));
    }

    #[test]
    fn all_of_a_long_note_is_on_the_page_in_any_window() {
        let long = "word ".repeat(59) + "last";
        let mut notes = made_up_notes();
        for listed in &mut notes {
            listed.note.text = halter_core::notes::NoteText::new(&long).unwrap();
        }
        for width in [40, 60, 100] {
            let page = NotesPage::new(notes.clone());
            let (lines, chosen) = page.lines(at(0), &TimeZone::UTC, width, &DARK);
            let words = |lines: &[Line]| {
                let rows: Vec<String> = lines.iter().map(ToString::to_string).collect();
                let text = rows.join(" ");
                (text.matches("word").count(), text.matches("last").count())
            };
            assert_eq!(words(&lines), (4 * 59, 4), "{width}");
            assert_eq!(words(&lines[chosen]), (59, 1), "{width}");
            assert!(lines.iter().all(|line| line.width() <= width), "{width}");
        }
    }

    #[test]
    fn only_a_note_that_waits_is_counted_as_waiting() {
        let mut notes = made_up_notes();
        notes.remove(0);
        for (notes, count) in [
            (notes, "1 to answer"),
            (made_up_notes().split_off(2), "project"),
        ] {
            let (lines, _) = NotesPage::new(notes).lines(at(0), &TimeZone::UTC, 60, &DARK);
            let heading = lines.first().unwrap().to_string();
            assert!(heading.trim_end().ends_with(count), "{heading}");
        }
    }

    #[test]
    fn the_day_of_a_note_that_waits_takes_no_room_from_the_kept_ones() {
        let mut notes = made_up_notes();
        notes.truncate(3);
        let day_after = at(24 * 60 * 60);
        notes.last_mut().unwrap().note.at = day_after;
        let (lines, _) = NotesPage::new(notes).lines(day_after, &TimeZone::UTC, 100, &DARK);
        let kept = lines.last().unwrap().to_string();
        assert!(kept.starts_with("      today   The API client"), "{kept}");
    }
}
