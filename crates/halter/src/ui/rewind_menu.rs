//! The list of places a session can be rewound to, one of which the user picks.

use halter_core::active_path::active_path;
use halter_core::event::{Entry, Line as RecordLine};
use halter_core::receipt::RewindKind;
use halter_core::rewind_targets::{RewindTarget, TargetPlace};
use jiff::Timestamp;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::cut_off_bar::time_ago;
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, plain};
use crate::ui::step_lines::cut;
use crate::ui::theme::{Theme, marks};

/// The columns between two columns of the list.
const GAP: usize = 3;

/// The fewest columns a prompt is worth showing in. The columns to its right go, one at a time,
/// until it has as many.
const PROMPT_WIDTH: usize = 16;

/// One place to go back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The `seq` of the line it is.
    pub(crate) line: u64,
    /// Where it is, such as `before prompt 2`.
    pub(crate) name: String,
    /// The prompt after it, or what left the branch it is the end of.
    pub(crate) about: String,
    /// When that prompt was sent, or that branch left.
    pub(crate) at: Timestamp,
    /// What going back to it takes back.
    pub(crate) since: Since,
}

/// What going back to a place takes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Since {
    /// These calls of the conversation the session is on.
    Calls {
        /// How many files were edited, each time counted.
        edits: usize,
        /// How many commands ran.
        commands: usize,
    },
    /// The rewind that left the branch this place is the end of.
    Rewind,
}

impl Place {
    /// The place `target` in a session on the conversation `path`.
    fn new(target: &RewindTarget, path: &[&RecordLine]) -> Place {
        let (name, about, at, since) = match &target.place {
            TargetPlace::BeforePrompt { prompt, text, sent } => (
                format!("before prompt {prompt}"),
                text.clone(),
                *sent,
                Since::calls(path, target.seq),
            ),
            TargetPlace::BeforeRewind {
                after_prompt,
                kind,
                rewound,
            } => (
                after_prompt.map_or_else(
                    || "the start".to_owned(),
                    |prompt| format!("after prompt {prompt}"),
                ),
                match kind {
                    RewindKind::FilesAndConversation => "before you rewound",
                    RewindKind::Conversation => "before you rewound the conversation",
                    RewindKind::Files => "before you rewound the files",
                }
                .to_owned(),
                *rewound,
                Since::Rewind,
            ),
        };
        Place {
            line: target.seq,
            name,
            about,
            at,
            since,
        }
    }
}

impl Since {
    /// The calls that started after the line `target` of the conversation `path`.
    pub(crate) fn calls(path: &[&RecordLine], target: u64) -> Since {
        let started = |tool: &str| {
            path.iter()
                .filter(|line| line.seq > target)
                .filter(
                    |line| matches!(&line.entry, Entry::ToolCallStarted { name, .. } if name == tool),
                )
                .count()
        };
        Since::Calls {
            edits: started("edit"),
            commands: started("shell"),
        }
    }

    fn words(self) -> String {
        let counted = |count: usize, noun: &str| match count {
            1 => format!("1 {noun}"),
            more => format!("{more} {noun}s"),
        };
        match self {
            Since::Calls {
                edits: 0,
                commands: 0,
            } => "no edits or commands".to_owned(),
            Since::Calls { edits, commands: 0 } => counted(edits, "edit"),
            Since::Calls { edits: 0, commands } => counted(commands, "command"),
            Since::Calls { edits, commands } => {
                format!(
                    "{} · {}",
                    counted(edits, "edit"),
                    counted(commands, "command")
                )
            }
            Since::Rewind => "undoes that rewind".to_owned(),
        }
    }
}

/// The places and the one the user is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RewindMenu {
    /// At least one place: the ones on the session's own conversation, the newest first, then
    /// the ends of the branches that rewinds left.
    places: Vec<Place>,
    /// The row the send key picks.
    chosen: usize,
}

impl RewindMenu {
    /// A menu of the `targets` of the session `record` on its first one, or none when there is
    /// none.
    pub(crate) fn new(targets: &[RewindTarget], record: &[RecordLine]) -> Option<RewindMenu> {
        let path = active_path(record);
        let mut places: Vec<Place> = targets
            .iter()
            .map(|target| Place::new(target, &path))
            .collect();
        // Stable, so each group keeps the newest first.
        places.sort_by_key(|place| place.since == Since::Rewind);
        (!places.is_empty()).then_some(RewindMenu { places, chosen: 0 })
    }

    /// The place the user is on.
    pub(crate) fn chosen(&self) -> &Place {
        &self.places[self.chosen]
    }

    /// Goes to the place above.
    pub(crate) fn up(&mut self) {
        self.chosen = self.chosen.saturating_sub(1);
    }

    /// Goes to the place below.
    pub(crate) fn down(&mut self) {
        self.chosen = (self.chosen + 1).min(self.places.len() - 1);
    }

    /// The menu's lines at `now` for a window `width` columns wide, and which of them is the
    /// chosen place's.
    pub(crate) fn lines(
        &self,
        now: Timestamp,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, usize) {
        let columns = Columns::for_places(&self.places, now, width);
        let mut lines = vec![
            Line::from(vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(
                    "Rewind to",
                    Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::default(),
        ];
        let own = self
            .places
            .iter()
            .take_while(|place| place.since != Since::Rewind)
            .count();
        let mut chosen_line = 0;
        for (index, place) in self.places.iter().enumerate() {
            if index == own && own > 0 {
                lines.push(Line::default());
            }
            if index == self.chosen {
                chosen_line = lines.len();
            }
            lines.push(columns.line(place, index == self.chosen, now, theme));
        }
        (lines, chosen_line)
    }
}

/// How wide each column of the menu is. A column of width 0 is left out.
struct Columns {
    name: usize,
    about: usize,
    at: usize,
    since: usize,
    /// The window's width.
    width: usize,
}

impl Columns {
    /// Columns that fit the widest entry of each, with the rest of `width` for the prompt. In a
    /// narrow window the time goes first and what is taken back next.
    fn for_places(places: &[Place], now: Timestamp, width: usize) -> Columns {
        let widest = |words: &dyn Fn(&Place) -> String| {
            places
                .iter()
                .map(|place| display_width(&words(place)))
                .max()
                .unwrap_or(0)
        };
        let mut columns = Columns {
            name: widest(&|place| place.name.clone()),
            about: 0,
            at: widest(&|place| time_ago(place.at, now)),
            since: widest(&|place| place.since.words()),
            width,
        };
        columns.about = columns.room(width);
        if columns.about < PROMPT_WIDTH {
            columns.at = 0;
            columns.about = columns.room(width);
        }
        if columns.about < PROMPT_WIDTH {
            columns.since = 0;
            columns.about = columns.room(width);
        }
        columns
    }

    /// The columns of `width` left for the prompt.
    fn room(&self, width: usize) -> usize {
        let right: usize = [self.at, self.since]
            .iter()
            .filter(|column| **column > 0)
            .map(|column| column + GAP)
            .sum();
        width.saturating_sub(TEXT_START + self.name + GAP + right + MARGIN)
    }

    /// One place's row.
    fn line(&self, place: &Place, chosen: bool, now: Timestamp, theme: &Theme) -> Line<'static> {
        let quiet = Style::new().fg(theme.quiet);
        let (mark, name) = if chosen {
            (marks::CHOSEN, Style::new().add_modifier(Modifier::BOLD))
        } else {
            (" ", Style::new())
        };
        let about = plain(place.about.trim());
        let about = cut(about.lines().next().unwrap_or_default(), self.about);
        let mut spans = vec![
            Span::raw(" ".repeat(MARGIN)),
            Span::styled(mark, Style::new().fg(theme.amber)),
            Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
            Span::styled(padded(&place.name, self.name), name.fg(theme.text)),
            Span::raw(" ".repeat(GAP)),
            Span::styled(padded(&about, self.about), Style::new().fg(theme.text)),
        ];
        for (words, column) in [
            (time_ago(place.at, now), self.at),
            (place.since.words(), self.since),
        ] {
            if column > 0 {
                spans.push(Span::raw(" ".repeat(GAP)));
                spans.push(Span::styled(padded(&words, column), quiet));
            }
        }
        let line = Line::from(spans);
        if !chosen {
            return line;
        }
        // The fill reaches the edge of the window.
        let rest = " ".repeat(self.width.saturating_sub(line.width()));
        let mut line = line.style(Style::new().bg(theme.chosen_fill));
        line.push_span(Span::raw(rest));
        line
    }
}

/// `words` with empty columns after them, up to `width`.
fn padded(words: &str, width: usize) -> String {
    let gap = width.saturating_sub(display_width(words));
    format!("{words}{}", " ".repeat(gap))
}
