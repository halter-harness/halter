//! The question whether background jobs that run may be stopped, before Halter closes the session
//! they belong to.

use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;

use crate::text_log::in_one_row;
use crate::ui::file_differences::said;
use crate::ui::gate_question::{SETTLE, SETTLE_AFTER_THE_SAME_KEY, settled};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::listed_jobs::ListedJob;
use crate::ui::theme::Theme;

/// What closes the session once the user agrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClosesFor {
    /// The user leaves Halter.
    Leaving,
    /// A new session takes its place.
    NewSession,
    /// The earlier session with this id takes its place.
    EarlierSession(String),
    /// It opens again with what the user turned on, or with its new key.
    OpeningAgain,
}

/// The question, for the jobs that still run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClosingPage {
    running: Vec<ListedJob>,
    closes_for: ClosesFor,
    /// Since when the question has been on the screen.
    shown_at: Option<Timestamp>,
}

/// What a key says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing.
    Nothing,
    /// The jobs go on, and so does the session.
    Stay,
    /// The session closes, for this.
    Close(ClosesFor),
}

impl ClosingPage {
    /// The question about these `running` jobs before the session closes for `closes_for`.
    pub(crate) fn new(running: Vec<ListedJob>, closes_for: ClosesFor) -> ClosingPage {
        ClosingPage {
            running,
            closes_for,
            shown_at: None,
        }
    }

    /// Takes in the jobs that still run after one ended.
    pub(crate) fn changed(&mut self, running: Vec<ListedJob>) {
        self.running = running;
    }

    /// What the session would close for.
    pub(crate) fn closes_for(&self) -> &ClosesFor {
        &self.closes_for
    }

    /// Notes that the page is drawn at `now`.
    pub(crate) fn drawn_at(&mut self, now: Timestamp) {
        self.shown_at.get_or_insert(now);
    }

    /// Whether the page takes a key pressed at `now`: not before it has been in sight a moment, as
    /// the key may have been meant for the text being written.
    pub(crate) fn takes_keys_at(&self, now: Timestamp) -> bool {
        settled(self.shown_at, SETTLE, now)
    }

    /// Whether the page takes a control key pressed at `now`. The same key can have opened the
    /// question, so one that is held down waits for as long as it is.
    pub(crate) fn takes_control_key_at(&mut self, now: Timestamp) -> bool {
        let takes = settled(self.shown_at, SETTLE_AFTER_THE_SAME_KEY, now);
        if !takes {
            self.shown_at = None;
        }
        takes
    }

    /// Takes a key.
    pub(crate) fn take_key(&self, code: KeyCode) -> Asked {
        match code {
            KeyCode::Char('y' | 'Y') => Asked::Close(self.closes_for.clone()),
            KeyCode::Esc | KeyCode::Char('n' | 'N' | 'q') => Asked::Stay,
            _ => Asked::Nothing,
        }
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(&self, keys: &KeyNames) -> Vec<KeyHint> {
        let stop = match self.running.len() {
            0 => "",
            1 => "stop the job and ",
            _ => "stop the jobs and ",
        };
        let then = match self.closes_for {
            ClosesFor::Leaving => "close",
            ClosesFor::NewSession => "start a new session",
            ClosesFor::EarlierSession(_) => "open the other session",
            ClosesFor::OpeningAgain => "open this session again",
        };
        vec![
            KeyHint::new("y", format!("{stop}{then}")),
            KeyHint::new(keys.escape, "go back"),
        ]
    }

    /// The page's rows for a window `width` columns wide.
    pub(crate) fn lines(&self, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let mut lines = said(&self.question(), width, bold);
        for job in &self.running {
            let mut command = job.command.trim().lines();
            let first = in_one_row(command.next().unwrap_or_default());
            let more = if command.next().is_some() { " …" } else { "" };
            let words = format!("Job {} runs {first}{more}", job.number);
            lines.push(Line::default());
            lines.extend(said(&words, width, Style::new().fg(theme.quiet)));
        }
        lines
    }

    fn question(&self) -> String {
        let running = match self.running.as_slice() {
            [] => "No job is running any more.".to_owned(),
            [_] => "1 job is running and will be stopped.".to_owned(),
            several => format!("{} jobs are running and will be stopped.", several.len()),
        };
        let asks = match self.closes_for {
            ClosesFor::Leaving => "Close?",
            ClosesFor::NewSession => "Start a new session?",
            ClosesFor::EarlierSession(_) => "Open the other session?",
            ClosesFor::OpeningAgain => "Open this session again with what you changed?",
        };
        format!("{running} {asks}")
    }
}
