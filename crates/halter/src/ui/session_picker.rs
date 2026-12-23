//! The full-screen list of a workspace's earlier sessions, one of which the user picks to open
//! again.

use std::io;
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::session_list::{SessionList, SessionSummary, Standing};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use ratatui::Frame;
use ratatui::crossterm::event::{
    self, Event as TerminalEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::driver::{FRAME, wait_for_the_terminal};
use crate::ui::gate_question::{SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::glyphs::Glyphs;
use crate::ui::item_lines::{MARGIN, display_width, plain};
use crate::ui::key_hints::{KeyHint, first_that_fit, one_to_a_row};
use crate::ui::key_names::KeyNames;
use crate::ui::step_lines::cut;
use crate::ui::terminal::Screen;
use crate::ui::theme::{Theme, marks};

/// The rows above the list: an empty row, the title, an empty row and the columns' headings.
const ABOVE: u16 = 4;

/// The rows below the list beside the keys: an empty row, the note and an empty row.
const ABOVE_KEYS: u16 = 3;

/// The fewest rows a window needs for each key to have one of its own.
const ROOMY_HEIGHT: u16 = 16;

/// The columns between two columns of the list.
const GAP: usize = 3;

/// The fewest columns a prompt is worth showing in. The columns to its right go, one at a time,
/// until it has as many.
const PROMPT_WIDTH: usize = 16;

/// How the list looks: its colours, characters, key names and the time zone its times are in.
pub(crate) struct Look {
    /// The colours.
    pub(crate) theme: Theme,
    /// The characters the terminal can show.
    pub(crate) glyphs: Glyphs,
    /// The names of keys, as the keyboard labels them.
    pub(crate) keys: KeyNames,
    /// The user's time zone.
    pub(crate) time_zone: TimeZone,
}

/// Where leaving the list goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeavesTo {
    /// Out of Halter, for a list opened from the shell.
    TheShell,
    /// The open session, for a list opened over it.
    TheSession,
}

/// The list and where the user is in it.
pub(crate) struct Picker {
    /// At least one session, the one used last first.
    list: SessionList,
    /// The workspace, as a person writes it.
    folder: String,
    /// Where Esc goes.
    leaves_to: LeavesTo,
    /// The row the send key opens.
    chosen: usize,
    /// Whether the last key asked for a session that another Halter has open.
    refused: bool,
    /// When the list came into sight, or none until it is drawn after an early send key.
    shown_at: Option<Timestamp>,
}

/// How the list ended.
#[derive(Debug, PartialEq, Eq)]
enum Picked {
    /// With this session.
    Session(String),
    /// With none.
    Nothing,
}

impl Picker {
    /// A list on its newest session. `list` holds at least one.
    pub(crate) fn new(list: SessionList, folder: String, leaves_to: LeavesTo) -> Picker {
        Picker {
            list,
            folder,
            leaves_to,
            chosen: 0,
            refused: false,
            shown_at: None,
        }
    }

    /// Shows the list until the user picks a session or leaves, or `stop` is set. Returns the
    /// session's id, if one was picked. `in_use` says whether another Halter has a session open
    /// now. Fails when the terminal does, as one that was closed.
    pub(crate) fn run(
        &mut self,
        screen: &mut Screen,
        look: &Look,
        clock: &impl Clock,
        in_use: impl Fn(&str) -> bool,
        stop: &AtomicBool,
    ) -> io::Result<Option<String>> {
        let mut changed = true;
        while !stop.load(Ordering::Relaxed) {
            if changed {
                screen.draw(|frame| self.draw(frame, look, clock.now()))?;
                self.shown_at.get_or_insert_with(|| clock.now());
                changed = false;
            }
            wait_for_the_terminal(io::stdin().as_fd(), FRAME)?;
            while event::poll(Duration::ZERO)? {
                changed = true;
                if let TerminalEvent::Key(key) = event::read()?
                    && let Some(picked) = self.take_key_at(key, clock.now(), &in_use)
                {
                    return Ok(match picked {
                        Picked::Session(session_id) => Some(session_id),
                        Picked::Nothing => None,
                    });
                }
            }
        }
        Ok(None)
    }

    /// Takes one key that came at `now`, as [`take_key`](Self::take_key) does. The send key also
    /// opens the list over a session, so there it counts only once the list was in sight for a
    /// moment with no early press.
    fn take_key_at(
        &mut self,
        key: KeyEvent,
        now: Timestamp,
        in_use: impl Fn(&str) -> bool,
    ) -> Option<Picked> {
        if self.leaves_to == LeavesTo::TheSession
            && key.code == KeyCode::Enter
            && !settled(self.shown_at, SETTLE_AFTER_THE_SAME_KEY, now)
        {
            self.shown_at = None;
            return None;
        }
        self.take_key(key, in_use)
    }

    /// Takes one key: the arrows move, the send key opens the chosen session, and Esc, q,
    /// Ctrl+C and Ctrl+D leave. Other keys do nothing. A session that was in use when the list
    /// was made opens once `in_use` says it no longer is.
    fn take_key(&mut self, key: KeyEvent, in_use: impl Fn(&str) -> bool) -> Option<Picked> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        self.refused = false;
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return Some(Picked::Nothing),
            KeyCode::Char('c' | 'd') if control => return Some(Picked::Nothing),
            KeyCode::Up => self.chosen = self.chosen.saturating_sub(1),
            KeyCode::Down => {
                self.chosen = (self.chosen + 1).min(self.list.sessions.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                let session = self.list.sessions.get(self.chosen)?;
                if session.standing == Standing::InUse && in_use(&session.session_id) {
                    self.refused = true;
                } else {
                    return Some(Picked::Session(session.session_id.clone()));
                }
            }
            _ => {}
        }
        None
    }

    /// Draws the list at `now`, with the chosen row in sight.
    fn draw(&self, frame: &mut Frame, look: &Look, now: Timestamp) {
        let area = frame.area();
        let theme = &look.theme;
        let width = usize::from(area.width);
        let buffer = frame.buffer_mut();
        buffer.set_style(area, Style::new().bg(theme.background).fg(theme.text));
        let keys = self.keys(area.height, width, look);
        let keys_height = u16::try_from(keys.len()).unwrap_or(0);
        let keys_top = area.height.saturating_sub(keys_height);
        let rows = keys_top.saturating_sub(ABOVE + ABOVE_KEYS).max(1);
        // The chosen row is the last one shown once the list is too long for the window.
        let first = (self.chosen + 1).saturating_sub(usize::from(rows));
        let columns = Columns::for_sessions(&self.list.sessions, width, look, now);
        let mut put = |row: u16, line: &Line| {
            if row < area.height {
                buffer.set_line(0, row, line, area.width);
            }
        };
        put(1, &self.title(width, look));
        put(ABOVE - 1, &columns.headings(theme));
        let shown = self.list.sessions.iter().enumerate().skip(first);
        for (row, (index, session)) in (ABOVE..ABOVE + rows).zip(shown) {
            put(
                row,
                &columns.line(session, index == self.chosen, theme, look, now),
            );
        }
        put(keys_top.saturating_sub(2), &self.note(theme));
        for (row, line) in (keys_top..).zip(&keys) {
            put(row, line);
        }
        // The chosen row is one of the `rows` shown, so its place among them fits their type.
        let chosen = u16::try_from(self.chosen - first).unwrap_or(0);
        let margin = u16::try_from(MARGIN).unwrap_or(0);
        let row = Rect::new(
            margin,
            ABOVE + chosen,
            area.width.saturating_sub(2 * margin),
            1,
        );
        buffer.set_style(row.intersection(area), Style::new().bg(theme.chosen_fill));
        look.glyphs.cells(buffer);
    }

    /// What the list is of.
    fn title(&self, width: usize, look: &Look) -> Line<'static> {
        let title = "Open an earlier session in ";
        let room = width.saturating_sub(2 * MARGIN + display_width(title));
        let folder = cut(&plain(&self.folder), room);
        Line::from(vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(title, Style::new().add_modifier(Modifier::BOLD)),
            Span::styled(folder, Style::new().fg(look.theme.quiet)),
        ])
    }

    /// The keys, at the foot of the list: one to a row with what it does, or as many as fit in
    /// one row of a low or narrow window.
    fn keys(&self, height: u16, width: usize, look: &Look) -> Vec<Line<'static>> {
        let room = width.saturating_sub(2 * MARGIN);
        let line = |spans: Vec<Span<'static>>| {
            let mut line = Line::raw(" ".repeat(MARGIN));
            line.extend(spans);
            line
        };
        let leave = match self.leaves_to {
            LeavesTo::TheShell => "quit without opening one",
            LeavesTo::TheSession => "go back to where you were",
        };
        let hints = [
            KeyHint::new(look.keys.send, "open this session"),
            KeyHint::new("↑ ↓", "choose another"),
            KeyHint::new(look.keys.escape, leave),
        ];
        let rows = one_to_a_row(&hints, &look.theme);
        let fits = |row: &Vec<Span>| row.iter().map(Span::width).sum::<usize>() <= room;
        if height >= ROOMY_HEIGHT && rows.iter().all(fits) {
            return rows.into_iter().map(line).collect();
        }
        let short_leave = match self.leaves_to {
            LeavesTo::TheShell => "quit",
            LeavesTo::TheSession => "go back",
        };
        let short = [
            KeyHint::new(look.keys.send, "open"),
            KeyHint::new(look.keys.escape, short_leave),
            KeyHint::new("↑ ↓", "choose"),
        ];
        vec![line(first_that_fit(&short, room, &look.theme))]
    }

    /// Why the last key opened nothing, or how many sessions are missing from the list.
    fn note(&self, theme: &Theme) -> Line<'static> {
        let (note, colour) = match (self.refused, self.list.unreadable) {
            (true, _) => (
                "Another Halter has this session open. Close it there first.".to_owned(),
                theme.amber,
            ),
            (false, 0) => return Line::default(),
            (false, 1) => (
                "This version of Halter can't read 1 more session.".to_owned(),
                theme.faint,
            ),
            (false, more) => (
                format!("This version of Halter can't read {more} more sessions."),
                theme.faint,
            ),
        };
        Line::from(vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(note, Style::new().fg(colour)),
        ])
    }
}

/// The headings of the list's columns, in their order.
const HEADINGS: [&str; 5] = ["Last prompt", "Last used", "Prompts", "Cost", "State"];

/// How wide each column of the list is. A column of width 0 is left out.
struct Columns {
    prompt: usize,
    time: usize,
    prompts: usize,
    cost: usize,
    standing: usize,
}

impl Columns {
    /// Columns that fit the widest entry of each, as far as `width` has room for the prompt. In a
    /// narrow window the count of prompts goes first and the cost next. Whether a session can
    /// be opened always shows.
    fn for_sessions(
        sessions: &[SessionSummary],
        width: usize,
        look: &Look,
        now: Timestamp,
    ) -> Columns {
        // A column that has nothing to say of any session is left out with its heading.
        let widest = |heading: &str, words: &dyn Fn(&SessionSummary) -> String| {
            let widest = sessions
                .iter()
                .map(|session| display_width(&words(session)))
                .max()
                .unwrap_or(0);
            if widest == 0 {
                0
            } else {
                widest.max(display_width(heading))
            }
        };
        let [prompt, time, prompts, cost, standing] = HEADINGS;
        let mut columns = Columns {
            prompt: 0,
            time: widest(time, &|session| {
                time_words(session.last_used, now, &look.time_zone)
            }),
            prompts: widest(prompts, &|session| session.prompts.to_string()),
            cost: widest(cost, &|session| cost_words(session.cost_usd)),
            standing: widest(standing, &|session| {
                standing_words(session.standing).to_owned()
            }),
        };
        columns.prompt = columns.room(width);
        if columns.prompt < PROMPT_WIDTH {
            columns.prompts = 0;
            columns.prompt = columns.room(width);
        }
        if columns.prompt < PROMPT_WIDTH {
            columns.cost = 0;
            columns.prompt = columns.room(width);
        }
        let longest = widest(prompt, &|session| first_line(&session.prompt));
        columns.prompt = columns.prompt.min(longest);
        columns
    }

    /// The columns of `width` left for the prompt.
    fn room(&self, width: usize) -> usize {
        // The mark of the chosen row takes one column and an empty one.
        let start = MARGIN + 2 + self.time + GAP;
        let right: usize = [self.prompts, self.cost, self.standing]
            .iter()
            .filter(|column| **column > 0)
            .map(|column| column + GAP)
            .sum();
        width.saturating_sub(start + right + MARGIN + 1)
    }

    /// The row of headings, each over its column.
    fn headings(&self, theme: &Theme) -> Line<'static> {
        let [prompt, time, prompts, cost, standing] = HEADINGS;
        let mut words = " ".repeat(MARGIN + 2);
        words.push_str(&left(&cut(prompt, self.prompt), self.prompt));
        words.push_str(&" ".repeat(GAP));
        words.push_str(&left(time, self.time));
        for (heading, width) in [
            (right(prompts, self.prompts), self.prompts),
            (right(cost, self.cost), self.cost),
            (left(standing, self.standing), self.standing),
        ] {
            if width > 0 {
                words.push_str(&" ".repeat(GAP));
                words.push_str(&heading);
            }
        }
        Line::styled(words, Style::new().fg(theme.faint))
    }

    /// One session's row.
    fn line(
        &self,
        session: &SessionSummary,
        chosen: bool,
        theme: &Theme,
        look: &Look,
        now: Timestamp,
    ) -> Line<'static> {
        let quiet = Style::new().fg(theme.quiet);
        let (mark, prompt) = if chosen {
            (marks::CHOSEN, Style::new().add_modifier(Modifier::BOLD))
        } else {
            (" ", Style::new())
        };
        let standing = match session.standing {
            Standing::Ended | Standing::InUse => theme.quiet,
            Standing::CutOff => theme.red,
        };
        let mut spans = vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(mark, Style::new().fg(theme.amber)),
            Span::raw(" "),
            Span::styled(
                left(&cut(&first_line(&session.prompt), self.prompt), self.prompt),
                prompt,
            ),
            Span::raw(" ".repeat(GAP)),
            Span::styled(
                left(
                    &time_words(session.last_used, now, &look.time_zone),
                    self.time,
                ),
                quiet,
            ),
        ];
        for (words, width, style) in [
            (
                right(&session.prompts.to_string(), self.prompts),
                self.prompts,
                quiet,
            ),
            (
                right(&cost_words(session.cost_usd), self.cost),
                self.cost,
                quiet,
            ),
            (
                left(standing_words(session.standing), self.standing),
                self.standing,
                Style::new().fg(standing),
            ),
        ] {
            if width > 0 {
                spans.push(Span::raw(" ".repeat(GAP)));
                spans.push(Span::styled(words, style));
            }
        }
        Line::from(spans)
    }
}

/// The first line of a prompt, as the screen can show it.
fn first_line(prompt: &str) -> String {
    plain(prompt.trim())
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// `words` with empty columns after them, up to `width`.
fn left(words: &str, width: usize) -> String {
    let gap = width.saturating_sub(display_width(words));
    format!("{words}{}", " ".repeat(gap))
}

/// `words` at the right of `width` columns.
fn right(words: &str, width: usize) -> String {
    let gap = width.saturating_sub(display_width(words));
    format!("{}{words}", " ".repeat(gap))
}

/// A time as a list shows it, as seen from `now` in the user's time zone: `today 14:02`,
/// `18 Dec 22:15`, or `18 Dec 2025` in another year.
pub(crate) fn time_words(then: Timestamp, now: Timestamp, time_zone: &TimeZone) -> String {
    let then = then.to_zoned_datetime(time_zone.clone());
    let now = now.to_zoned_datetime(time_zone.clone());
    if then.date() == now.date() {
        then.strftime("today %H:%M").to_string()
    } else if then.year() == now.year() {
        then.strftime("%-d %b %H:%M").to_string()
    } else {
        then.strftime("%-d %b %Y").to_string()
    }
}

/// What a session cost to the cent, or nothing when that is not known.
fn cost_words(cost_usd: Option<f64>) -> String {
    match cost_usd {
        Some(cost) if cost > 0.0 && cost < 0.01 => "<$0.01".to_owned(),
        Some(cost) => format!("${cost:.2}"),
        None => String::new(),
    }
}

/// What stands out about a session, or nothing for one whose last prompt ended.
fn standing_words(standing: Standing) -> &'static str {
    match standing {
        Standing::Ended => "",
        Standing::CutOff => "cut off",
        Standing::InUse => "in use",
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use std::path::PathBuf;

    use super::*;
    use crate::ui::key_names::MAC;
    use crate::ui::screen_fixture::{assert_fixture, text};
    use crate::ui::theme::DARK;

    const NOW: &str = "2026-12-22T14:05:00Z";

    fn at(time: &str) -> Timestamp {
        time.parse().expect("the time is written right")
    }

    fn session(
        id: &str,
        last_used: &str,
        prompt: &str,
        prompts: usize,
        cost_usd: Option<f64>,
        standing: Standing,
    ) -> SessionSummary {
        SessionSummary {
            session_id: id.to_owned(),
            workspace: PathBuf::from("/work/shop"),
            last_used: at(last_used),
            prompt: prompt.to_owned(),
            prompts,
            cost_usd,
            standing,
        }
    }

    fn picker(unreadable: usize) -> Picker {
        let sessions = vec![
            session(
                "cut",
                "2026-12-22T14:02:00Z",
                "add retries to the uploader\nand test them",
                4,
                Some(0.214),
                Standing::CutOff,
            ),
            session(
                "ended",
                "2026-12-22T09:40:00Z",
                "why does test_dates fail on mac",
                2,
                Some(0.004),
                Standing::Ended,
            ),
            session(
                "open",
                "2026-12-18T22:15:00Z",
                "make the failing test pass, then tidy the imports of every module that it touches",
                1,
                Some(12.0),
                Standing::InUse,
            ),
            session(
                "unpriced",
                "2025-12-18T22:15:00Z",
                "a \u{1b}[31mred\u{1b}[0m prompt",
                31,
                None,
                Standing::Ended,
            ),
        ];
        let list = SessionList {
            sessions,
            unreadable,
        };
        Picker::new(list, "~/work/shop".to_owned(), LeavesTo::TheShell)
    }

    fn look(glyphs: Glyphs, time_zone: TimeZone) -> Look {
        Look {
            theme: DARK,
            glyphs,
            keys: MAC,
            time_zone,
        }
    }

    fn drawn(picker: &Picker, width: u16, height: u16, look: &Look) -> Buffer {
        let mut terminal =
            Terminal::new(TestBackend::new(width, height)).expect("a test backend never fails");
        terminal
            .draw(|frame| picker.draw(frame, look, at(NOW)))
            .expect("a test backend never fails");
        terminal.backend().buffer().clone()
    }

    /// Presses a key while each session that was in use when the list was made still is.
    fn press(picker: &mut Picker, code: KeyCode) -> Option<Picked> {
        picker.take_key(KeyEvent::from(code), |_| true)
    }

    #[test]
    fn the_list_shows_what_tells_sessions_apart() {
        let mut picker = picker(2);
        press(&mut picker, KeyCode::Down);

        let look = look(Glyphs::Unicode, TimeZone::UTC);
        assert_fixture("sessions", &drawn(&picker, 100, 18, &look));
    }

    #[test]
    fn a_narrow_window_keeps_the_prompt_and_whether_a_session_opens() {
        let look = look(Glyphs::Unicode, TimeZone::UTC);
        assert_fixture("sessions-60", &drawn(&picker(0), 60, 18, &look));
        // Too small for anything to line up, and still no panic.
        for (width, height) in [(20, 5), (1, 1), (4, 8)] {
            drawn(&picker(1), width, height, &look);
        }
    }

    #[test]
    fn times_are_in_the_users_time_zone() {
        // Five hours behind, 02:10 is the evening before.
        let zone = TimeZone::fixed(jiff::tz::Offset::constant(-5));
        let now = at(NOW);

        assert_eq!(
            time_words(at("2026-12-22T14:02:00Z"), now, &zone),
            "today 09:02"
        );
        assert_eq!(
            time_words(at("2026-12-22T02:10:00Z"), now, &zone),
            "21 Dec 21:10"
        );
        assert_eq!(
            time_words(at("2025-12-22T14:02:00Z"), now, &zone),
            "22 Dec 2025"
        );
        assert_eq!(
            time_words(at("2026-01-05T14:02:00Z"), now, &zone),
            "5 Jan 09:02"
        );
    }

    #[test]
    fn a_terminal_with_a_plain_locale_gets_a_plain_mark() {
        let look = look(Glyphs::Plain, TimeZone::UTC);

        let screen = text(&drawn(&picker(0), 100, 18, &look));

        assert!(screen.contains("   > add retries"), "{screen}");
        assert!(screen.is_ascii(), "{screen}");
    }

    #[test]
    fn the_send_key_opens_the_chosen_session() {
        let mut picker = picker(0);

        assert_eq!(press(&mut picker, KeyCode::Up), None);
        assert_eq!(press(&mut picker, KeyCode::Down), None);
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Some(Picked::Session("ended".to_owned()))
        );
        press(&mut picker, KeyCode::Up);
        assert_eq!(
            press(&mut picker, KeyCode::Enter),
            Some(Picked::Session("cut".to_owned()))
        );
    }

    #[test]
    fn a_column_goes_only_once_the_prompt_would_have_too_few() {
        let picker = picker(0);
        let look = look(Glyphs::Unicode, TimeZone::UTC);
        let columns = |width| Columns::for_sessions(&picker.list.sessions, width, &look, at(NOW));
        let narrowest = |kept: &dyn Fn(&Columns) -> bool| {
            (0..200)
                .map(columns)
                .find(|columns| kept(columns))
                .map(|columns| columns.prompt)
        };

        assert_eq!(
            narrowest(&|columns| columns.prompts > 0),
            Some(PROMPT_WIDTH)
        );
        assert_eq!(narrowest(&|columns| columns.cost > 0), Some(PROMPT_WIDTH));
    }

    #[test]
    fn a_cost_under_a_cent_is_told_from_nothing() {
        let words = [None, Some(0.0), Some(0.0001), Some(0.01), Some(0.214)].map(cost_words);
        assert_eq!(words, ["", "$0.00", "<$0.01", "$0.01", "$0.21"]);
    }

    #[test]
    fn a_session_in_use_does_not_open_and_says_why() {
        let look = look(Glyphs::Unicode, TimeZone::UTC);
        let mut picker = picker(0);
        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Down);

        assert_eq!(press(&mut picker, KeyCode::Enter), None);

        let why = "Another Halter has this session open. Close it there first.";
        assert!(text(&drawn(&picker, 100, 18, &look)).contains(why));
        press(&mut picker, KeyCode::Up);
        assert!(!text(&drawn(&picker, 100, 18, &look)).contains(why));
    }

    #[test]
    fn a_session_closed_elsewhere_since_the_list_was_made_opens() {
        let mut picker = picker(0);
        press(&mut picker, KeyCode::Down);
        press(&mut picker, KeyCode::Down);
        let chosen = picker.list.sessions[2].session_id.clone();
        let asked = std::cell::RefCell::new(Vec::new());

        let ended = picker.take_key(KeyEvent::from(KeyCode::Enter), |session_id| {
            asked.borrow_mut().push(session_id.to_owned());
            false
        });

        assert_eq!(ended, Some(Picked::Session(chosen.clone())));
        assert_eq!(asked.into_inner(), [chosen]);
    }

    #[test]
    fn a_list_longer_than_the_window_keeps_the_chosen_row_in_sight() {
        let look = look(Glyphs::Unicode, TimeZone::UTC);
        let mut picker = picker(0);
        // Room for two sessions.
        let shown = |picker: &Picker| text(&drawn(picker, 100, 10, &look));
        assert!(shown(&picker).contains("add retries"));
        assert!(!shown(&picker).contains("make the failing test"));

        for _ in 0..9 {
            press(&mut picker, KeyCode::Down);
        }

        let screen = shown(&picker);
        assert!(screen.contains("❯ a "), "{screen}");
        assert!(screen.contains("make the failing test"), "{screen}");
        assert!(!screen.contains("why does"), "{screen}");
        // The fill is on the chosen row, the second of the two shown.
        let filled: Vec<u16> = {
            let buffer = drawn(&picker, 100, 10, &look);
            (0..10)
                .filter(|row| buffer[(50, *row)].bg == DARK.chosen_fill)
                .collect()
        };
        assert_eq!(filled, [ABOVE + 1]);
    }

    #[test]
    fn each_key_has_a_row_of_its_own_where_there_is_room() {
        let look = look(Glyphs::Unicode, TimeZone::UTC);
        let mut picker = picker(0);
        let keys = |picker: &Picker, height, width| {
            let rows = picker.keys(height, width, &look);
            rows.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        let shell = [
            "   return   open this session",
            "   ↑ ↓      choose another",
            "   esc      quit without opening one",
        ];
        let room = display_width(shell[2]) + MARGIN;
        assert_eq!(keys(&picker, ROOMY_HEIGHT, room), shell);
        let short = "   return open   esc quit   ↑ ↓ choose";
        assert_eq!(keys(&picker, ROOMY_HEIGHT - 1, 80), [short]);
        assert_eq!(
            keys(&picker, ROOMY_HEIGHT, room - 1),
            ["   return open   esc quit"]
        );

        picker.leaves_to = LeavesTo::TheSession;
        assert_eq!(
            keys(&picker, ROOMY_HEIGHT, 80)[2],
            "   esc      go back to where you were"
        );
        assert_eq!(
            keys(&picker, 10, 80),
            ["   return open   esc go back   ↑ ↓ choose"]
        );
    }

    #[test]
    fn a_long_folder_is_cut_at_the_right_margin() {
        let look = look(Glyphs::Unicode, TimeZone::UTC);
        let mut picker = picker(0);
        picker.folder = "~/work/clients/the-example-company/shop".to_owned();

        let screen = text(&drawn(&picker, 40, 18, &look));

        assert_eq!(
            screen.lines().nth(1),
            Some("   Open an earlier session in ~/work…")
        );
    }

    #[test]
    fn the_key_that_opened_the_list_over_a_session_opens_nothing_while_it_is_held() {
        let at = |seconds: &str| -> Timestamp {
            format!("2026-12-22T14:05:{seconds}Z").parse().unwrap()
        };
        let send = KeyEvent::from(KeyCode::Enter);
        let mut picker = picker(0);
        picker.leaves_to = LeavesTo::TheSession;
        assert_eq!(picker.take_key_at(send, at("00"), |_| false), None);

        picker.shown_at = Some(at("00"));
        assert_eq!(picker.take_key_at(send, at("00.900"), |_| false), None);
        assert_eq!(picker.shown_at, None, "the wait begins again");
        picker.shown_at = Some(at("01"));
        let escape = KeyEvent::from(KeyCode::Esc);
        let left = picker.take_key_at(escape, at("01"), |_| false);
        assert_eq!(left, Some(Picked::Nothing));
        let opened = picker.take_key_at(send, at("02"), |_| false);
        assert!(matches!(opened, Some(Picked::Session(_))));

        picker.leaves_to = LeavesTo::TheShell;
        picker.shown_at = None;
        let opened = picker.take_key_at(send, at("02"), |_| false);
        assert!(matches!(opened, Some(Picked::Session(_))));
    }

    #[test]
    fn escape_q_control_c_and_control_d_leave_and_other_keys_do_not() {
        for code in [KeyCode::Esc, KeyCode::Char('q')] {
            assert_eq!(press(&mut picker(0), code), Some(Picked::Nothing));
        }
        for letter in ['c', 'd'] {
            let key = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
            assert_eq!(picker(0).take_key(key, |_| true), Some(Picked::Nothing));
            assert_eq!(press(&mut picker(0), KeyCode::Char(letter)), None);
        }
        let mut released = KeyEvent::from(KeyCode::Enter);
        released.kind = KeyEventKind::Release;
        assert_eq!(picker(0).take_key(released, |_| true), None);
    }
}
