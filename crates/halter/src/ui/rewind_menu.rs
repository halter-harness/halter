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
    /// What of the conversation the model gets to read in full again, or none when no compaction came
    /// after it.
    pub(crate) uncompacted: Option<Uncompacted>,
}

/// What the model reads in full again once a rewind has undone a compaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Uncompacted {
    /// Everything, since no other compaction came before the place.
    Everything,
    /// The turns after an earlier compaction, which stays.
    NewerTurns,
}

/// What going back to a place takes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Since {
    /// These calls of the session, those on the branches it left too: a rewind of the
    /// conversation alone leaves what they did to the files.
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
    /// The place `target` in the session `record`.
    fn new(target: &RewindTarget, record: &[RecordLine]) -> Place {
        let (name, about, at, since) = match &target.place {
            TargetPlace::BeforePrompt { prompt, text, sent } => (
                format!("before prompt {prompt}"),
                text.clone(),
                *sent,
                Since::calls(record, target.seq),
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
        let uncompacted = match target.place {
            TargetPlace::BeforePrompt { .. } => Uncompacted::before(record, target.seq),
            TargetPlace::BeforeRewind { .. } => None,
        };
        Place {
            line: target.seq,
            name,
            about,
            at,
            since,
            uncompacted,
        }
    }
}

impl Uncompacted {
    /// What a rewind of the conversation to the line `target` of the session `record` brings back.
    fn before(record: &[RecordLine], target: u64) -> Option<Uncompacted> {
        let path = active_path(record);
        let mut compactions = path
            .iter()
            .filter(|line| matches!(line.entry, Entry::Compacted { .. }))
            .map(|line| line.seq);
        let oldest = compactions.next()?;
        let newest = compactions.next_back().unwrap_or(oldest);
        if oldest > target {
            Some(Uncompacted::Everything)
        } else if newest > target {
            Some(Uncompacted::NewerTurns)
        } else {
            None
        }
    }

    /// What a rewind's preview says of it.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Uncompacted::Everything => {
                "The conversation was compacted after this prompt. Rewinding it brings the full \
                 conversation back."
            }
            Uncompacted::NewerTurns => {
                "The conversation was compacted again after this prompt. Rewinding it brings back in \
                 full what that compaction took out."
            }
        }
    }
}

impl Since {
    /// The calls that started after the line `target` of the session `record`.
    fn calls(record: &[RecordLine], target: u64) -> Since {
        let started = |tool: &str| {
            record
                .iter()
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
                    "{}, {}",
                    counted(edits, "edit"),
                    counted(commands, "command")
                )
            }
            Since::Rewind => String::new(),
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
        let mut places: Vec<Place> = targets
            .iter()
            .map(|target| Place::new(target, record))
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
                    "Rewind the session",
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
        if own > 0 {
            lines.push(columns.headings(theme));
        }
        for (index, place) in self.places.iter().enumerate() {
            if index == own {
                if own > 0 {
                    lines.extend([Line::default(), Line::default()]);
                }
                lines.push(Line::from(vec![
                    Span::raw(" ".repeat(TEXT_START)),
                    Span::styled(UNDO, Style::new().fg(theme.faint)),
                ]));
            }
            if index == self.chosen {
                chosen_line = lines.len();
            }
            lines.push(columns.line(place, index == self.chosen, now, theme));
        }
        (lines, chosen_line)
    }
}

/// The headings of the menu's columns: the place, the prompt it is before, when that was sent, and
/// what the session has done since.
const HEADINGS: [&str; 4] = ["Rewind to", "Prompt", "Sent", "Done since"];

/// The heading of the places before a rewind, which undo it.
const UNDO: &str = "Undo a rewind";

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
        // Headings stand over the places on the session's own conversation alone.
        let headed = places.iter().any(|place| place.since != Since::Rewind);
        let widest = |heading: &str, words: &dyn Fn(&Place) -> String| {
            let widest = places
                .iter()
                .map(|place| display_width(&words(place)))
                .max();
            let heading = if headed { display_width(heading) } else { 0 };
            widest.unwrap_or(0).max(heading)
        };
        let [name, _, at, since] = HEADINGS;
        let mut columns = Columns {
            name: widest(name, &|place| place.name.clone()),
            about: 0,
            at: widest(at, &|place| time_ago(place.at, now)),
            since: widest(since, &|place| place.since.words()),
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

    /// The row of headings, each over its column.
    fn headings(&self, theme: &Theme) -> Line<'static> {
        let [name, about, at, since] = HEADINGS;
        let mut words = " ".repeat(TEXT_START);
        words.push_str(&padded(name, self.name));
        for (heading, column) in [(about, self.about), (at, self.at), (since, self.since)] {
            if column > 0 {
                words.push_str(&" ".repeat(GAP));
                words.push_str(&padded(&cut(heading, column), column));
            }
        }
        Line::styled(words, Style::new().fg(theme.faint))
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

#[cfg(test)]
mod tests {
    use halter_core::rewind_targets::rewind_targets;

    use super::*;
    use crate::ui::theme::DARK;

    /// A session that was rewound twice, with a prompt after each.
    fn record() -> Vec<RecordLine> {
        include_str!("../../../halter-core/tests/fixtures/rewound_record.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("the fixture's lines are record lines"))
            .collect()
    }

    fn menu() -> RewindMenu {
        let record = record();
        let targets = rewind_targets(&record).expect("the record is a new one");
        RewindMenu::new(&targets, &record).expect("there are places")
    }

    /// The menu's rows as text, ten minutes after the record's last line.
    fn rows(menu: &RewindMenu, width: usize) -> Vec<String> {
        let last = record().last().expect("the record has lines").ts;
        let now = last + jiff::SignedDuration::from_mins(10);
        let (lines, _) = menu.lines(now, width, &DARK);
        lines
            .iter()
            .map(|line| {
                let text: String = line.iter().map(|span| span.content.as_ref()).collect();
                text.trim_end().to_owned()
            })
            .collect()
    }

    #[test]
    fn a_prompt_before_a_compaction_says_what_comes_back_in_full() {
        let long_run = |lines: usize| -> Vec<RecordLine> {
            include_str!("../../../halter-core/tests/fixtures/long_run_record.jsonl")
                .lines()
                .take(lines)
                .map(|line| serde_json::from_str(line).expect("the fixture's lines are lines"))
                .collect()
        };
        let uncompacted = |record: &[RecordLine]| -> Vec<Option<Uncompacted>> {
            let targets = rewind_targets(record).expect("the record is a new one");
            let menu = RewindMenu::new(&targets, record).expect("there are places");
            menu.places.iter().map(|place| place.uncompacted).collect()
        };
        assert_eq!(
            uncompacted(&long_run(40)),
            [Some(Uncompacted::NewerTurns), Some(Uncompacted::Everything)]
        );
        // The newest prompt has no compaction yet, and the one before it has two.
        assert_eq!(
            uncompacted(&long_run(32)),
            [None, Some(Uncompacted::Everything)]
        );
        // One compaction, so it is the oldest and the newest.
        assert_eq!(uncompacted(&long_run(15)), [Some(Uncompacted::Everything)]);
        assert!(uncompacted(&record()).iter().all(Option::is_none));
    }

    #[test]
    fn a_narrow_window_loses_the_time_first_and_then_what_is_taken_back() {
        let menu = menu();
        let first = |width| rows(&menu, width)[3].clone();
        assert!(first(100).ends_with("ago   1 command"), "{}", first(100));
        assert_eq!(
            first(67),
            "   ❯  before prompt 4   run the tests once…   1 command"
        );
        assert_eq!(first(45), "   ❯  before prompt 4   run the tests onc…");
        // Each column stays as long as the prompt has 16 columns beside it.
        let shown = |width| {
            let row = first(width);
            (row.contains("ago"), row.contains("1 command"))
        };
        let narrowest = |wanted| (36..120).find(|width| shown(*width) == wanted);
        let with_both = narrowest((true, true)).expect("a wide window has both");
        let with_one = narrowest((false, true)).expect("a narrower one has the count");
        for width in [with_both, with_one] {
            assert!(first(width).contains("   run the tests o…   "), "{width}");
        }
        for width in 36..120 {
            let widest = rows(&menu, width)
                .iter()
                .map(|row| display_width(row))
                .max();
            assert!(widest <= Some(width), "{width}");
        }
    }

    #[test]
    fn each_heading_stands_over_its_column() {
        let rows = rows(&menu(), 100);
        let column = |row: &str, words: &str| {
            let start = row.find(words).expect("the row has the words");
            display_width(&row[..start])
        };
        for (heading, words) in [
            ("Rewind to", "before prompt 4"),
            ("Prompt", "run the tests"),
            ("Sent", "10 minutes ago"),
            ("Done since", "1 command"),
        ] {
            assert_eq!(
                column(&rows[2], heading),
                column(&rows[3], words),
                "{heading}"
            );
        }
    }

    #[test]
    fn a_column_is_as_wide_as_its_heading_where_no_place_undoes_a_rewind() {
        let mut menu = menu();
        menu.places.retain(|place| place.since != Since::Rewind);
        menu.places.truncate(1);
        menu.chosen = 0;
        let rows = rows(&menu, 100);
        let headings = rows.iter().find(|row| row.contains("Done since"));
        let headings = headings.expect("the headings are shown");
        assert!(display_width(headings) <= 100 - MARGIN, "{headings}");
        assert!(headings.contains("   Done since"), "{headings}");
    }

    #[test]
    fn the_chosen_row_stays_within_the_list_and_is_filled_to_the_edge() {
        let mut menu = menu();
        let chosen = |menu: &RewindMenu| {
            let (lines, chosen) = menu.lines(record()[0].ts, 80, &DARK);
            let line = &lines[chosen];
            assert_eq!(line.style.bg, Some(DARK.chosen_fill));
            assert_eq!(line.width(), 80);
            (chosen, menu.chosen().line)
        };
        let top = chosen(&menu);
        assert_eq!(top.0, 3);
        menu.up();
        assert_eq!(chosen(&menu), top);
        for _ in 0..10 {
            menu.down();
        }
        // Three prompts, two empty rows, a heading, and the two ends that rewinds left.
        assert_eq!(chosen(&menu).0, 10);
        menu.up();
        assert_eq!(chosen(&menu).0, 9);
    }

    #[test]
    fn what_goes_back_is_counted_from_the_place_on() {
        let record = record();
        for (target, words) in [
            (0, "1 edit, 2 commands"),
            (u64::MAX, "no edits or commands"),
        ] {
            assert_eq!(Since::calls(&record, target).words(), words);
        }
        // Its command is on the branch that the rewind of the first 20 lines left.
        assert_eq!(Since::calls(&record[..20], 0).words(), "1 edit, 1 command");
        let calls = |edits, commands| Since::Calls { edits, commands }.words();
        assert_eq!(calls(2, 0), "2 edits");
        assert_eq!(calls(0, 1), "1 command");
        assert_eq!(calls(1, 1), "1 edit, 1 command");
    }

    #[test]
    fn a_session_rewound_to_its_start_lists_only_what_rewinds_left() {
        let record = record();
        let mut targets = rewind_targets(&record).expect("the record is a new one");
        targets.retain(|target| matches!(target.place, TargetPlace::BeforeRewind { .. }));
        let menu = RewindMenu::new(&targets, &record).expect("there are places");
        assert_eq!(menu.lines(record[0].ts, 80, &DARK).1, 3);
        let rows = rows(&menu, 80);
        assert_eq!(rows[2], "      Undo a rewind");
        assert!(rows.iter().all(|row| !row.contains("Rewind to")));
    }

    #[test]
    fn a_session_with_no_place_has_no_menu() {
        assert_eq!(RewindMenu::new(&[], &record()), None);
    }
}
