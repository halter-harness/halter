//! The page /jobs shows in place of the conversation: the session's background jobs, and what one
//! of them has printed.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use halter_core::job_ending::JobEnding;
use halter_core::newest_job_output::job_output_size;
use halter_core::sandbox::stand_in::is_stand_in;
use halter_core::unseen_characters::with_unseen_written_out;
use jiff::Timestamp;
use nix::sys::signal::Signal;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::text_log::in_one_row;
use crate::ui::checkpoint_words::size;
use crate::ui::file_differences::said;
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, duration, plain};
use crate::ui::job_output::{ReadBack, ShownOutput};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::listed_jobs::ListedJob;
use crate::ui::step_lines::cut;
use crate::ui::theme::{Theme, marks};

/// The empty columns between two columns of the table.
const GAP: usize = 3;

/// The columns a command needs beside the other columns to be worth reading.
const COMMAND_WIDTH: usize = 12;

/// How long the page goes by what it read of the jobs' output before it reads again.
const READ_AGAIN_AFTER: Duration = Duration::from_millis(250);

/// The rows a page key moves a job's output by.
const ROWS_AT_ONCE: usize = 10;

/// The jobs of the session, or the output of one of them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JobsPage {
    jobs: Vec<ListedJob>,
    /// The row of the table that the keys are for.
    chosen: usize,
    /// How many bytes each job that runs has printed so far, as far as its files hold them.
    sizes: BTreeMap<u32, u64>,
    /// The jobs the user has stopped that have not ended yet.
    stopping: BTreeSet<u32>,
    /// The output of the chosen job, while that is shown.
    output: Option<ShownOutput>,
    /// Whether an empty file of Halter's stands in the project where `.halter` would be.
    has_stand_in: bool,
    read_at: Option<Timestamp>,
}

/// The page's rows.
pub(crate) struct PageRows {
    pub(crate) lines: Arc<[Line<'static>]>,
    /// Which of them is the chosen job's, and how many stand above the first job. None for a page
    /// with no table.
    pub(crate) chosen: Option<(Range<usize>, usize)>,
}

/// What a key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// The page goes away.
    Close,
    /// Another part of the page is shown, from its top.
    Turn,
    /// The rows move up by this many.
    Up(usize),
    /// The rows move down by this many.
    Down(usize),
    /// The job with this number stops.
    Stop(u32),
}

impl JobsPage {
    /// The page on the first job that runs, or else on the last one.
    pub(crate) fn new(jobs: Vec<ListedJob>) -> JobsPage {
        let running = jobs.iter().position(|job| job.end.is_none());
        JobsPage {
            chosen: running.unwrap_or(jobs.len().saturating_sub(1)),
            jobs,
            sizes: BTreeMap::new(),
            stopping: BTreeSet::new(),
            output: None,
            has_stand_in: false,
            read_at: None,
        }
    }

    /// Takes in the jobs as they are after one started or ended.
    pub(crate) fn changed(&mut self, jobs: Vec<ListedJob>) {
        self.jobs = jobs;
        // What a job printed last may have come since the last look.
        self.read_at = None;
    }

    /// The start of each job, as [`ListedJob`] has it.
    #[cfg(test)]
    pub(crate) fn started(&self) -> Vec<Timestamp> {
        self.jobs.iter().map(|job| job.started).collect()
    }

    /// Whether something on the page tells the time that has passed.
    pub(crate) fn counting(&self) -> bool {
        self.jobs.iter().any(|job| job.end.is_none())
    }

    /// Looks at what the jobs have printed into the session's `outputs` folder, and at the project
    /// in `workspace`, unless it did so just before `now`. Says whether it did.
    pub(crate) fn look(&mut self, outputs: &Path, workspace: &Path, now: Timestamp) -> bool {
        let is_fresh = |read_at: Timestamp| {
            let ago = Duration::try_from(now.duration_since(read_at));
            ago.is_ok_and(|ago| ago < READ_AGAIN_AFTER)
        };
        if self.read_at.is_some_and(is_fresh) {
            return false;
        }
        // An ended job prints nothing more, so one look after its end is the last.
        let is_first = self.read_at.replace(now).is_none();
        if !is_first && !self.counting() {
            return false;
        }
        self.sizes = self
            .jobs
            .iter()
            .filter(|job| job.end.is_none())
            .filter_map(|job| Some((job.number, job_output_size(outputs, job.number).ok()?)))
            .collect();
        self.has_stand_in = is_stand_in(&workspace.join(".halter"));
        if let (Some(output), Some(job)) = (&mut self.output, self.jobs.get(self.chosen)) {
            output.read(outputs, job.number);
        }
        true
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode) -> Asked {
        if let KeyCode::Char('s' | 'S') = code {
            return self.stop();
        }
        match &mut self.output {
            Some(_) => {
                let asked = match code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.output = None;
                        return Asked::Turn;
                    }
                    KeyCode::Up => Asked::Up(1),
                    KeyCode::Down => Asked::Down(1),
                    KeyCode::PageUp => Asked::Up(ROWS_AT_ONCE),
                    KeyCode::PageDown => Asked::Down(ROWS_AT_ONCE),
                    KeyCode::End => {
                        self.follow_the_end();
                        Asked::Nothing
                    }
                    _ => Asked::Nothing,
                };
                if let Asked::Up(_) = asked {
                    self.scrolled_up();
                }
                asked
            }
            None => match code {
                KeyCode::Esc | KeyCode::Char('q') => Asked::Close,
                KeyCode::Up => {
                    self.chosen = self.chosen.saturating_sub(1);
                    Asked::Nothing
                }
                KeyCode::Down => {
                    self.chosen = (self.chosen + 1).min(self.jobs.len().saturating_sub(1));
                    Asked::Nothing
                }
                KeyCode::Enter if !self.jobs.is_empty() => {
                    self.output = Some(ShownOutput::default());
                    self.read_at = None;
                    Asked::Turn
                }
                _ => Asked::Nothing,
            },
        }
    }

    fn stop(&mut self) -> Asked {
        match self.jobs.get(self.chosen) {
            Some(job) if job.end.is_none() && self.stopping.insert(job.number) => {
                Asked::Stop(job.number)
            }
            _ => Asked::Nothing,
        }
    }

    /// Takes in that the user scrolled up in the page.
    pub(crate) fn scrolled_up(&mut self) {
        if let Some(output) = &mut self.output {
            output.follow(false);
        }
    }

    /// Whether the newest row is to be in sight, whatever row was before.
    pub(crate) fn follows_the_end(&self) -> bool {
        self.output.as_ref().is_some_and(ShownOutput::follows)
    }

    /// Takes in whether the last row was in sight as the page was drawn. From there on it follows
    /// the end.
    pub(crate) fn drawn(&mut self, last_row_in_sight: bool) {
        if last_row_in_sight {
            self.follow_the_end();
        }
    }

    fn follow_the_end(&mut self) {
        if let Some(output) = &mut self.output
            && !output.follows()
        {
            output.follow(true);
            // The text stood still meanwhile, and the job may have ended.
            self.read_at = None;
        }
    }

    /// Whether one job's output is shown.
    pub(crate) fn shows_output(&self) -> bool {
        self.output.is_some()
    }

    /// The page's keys, for its foot.
    pub(crate) fn keys(&self, keys: &KeyNames) -> Vec<KeyHint> {
        let runs = self
            .jobs
            .get(self.chosen)
            .is_some_and(|job| job.end.is_none());
        let stop = runs.then(|| KeyHint::new("s", "stop the job"));
        if self.shows_output() {
            let scroll = [
                KeyHint::new("↑ ↓", "scroll"),
                KeyHint::new(keys.newest, "go to the newest line"),
            ];
            let back = KeyHint::new(keys.escape, "back to the jobs");
            return scroll.into_iter().chain(stop).chain([back]).collect();
        }
        let open =
            (!self.jobs.is_empty()).then(|| KeyHint::new(keys.send, "open the job's output"));
        let back = KeyHint::new(keys.escape, "back to the conversation");
        open.into_iter().chain(stop).chain([back]).collect()
    }

    /// The page's rows at `now` for a window `width` columns wide.
    pub(crate) fn lines(&mut self, now: Timestamp, width: usize, theme: &Theme) -> PageRows {
        let head = match (self.jobs.get(self.chosen), &self.output) {
            (Some(job), Some(output)) => {
                self.output_head(job, output.read_back(), now, width, theme)
            }
            _ => return self.table_page(now, width, theme),
        };
        let rows = self
            .output
            .as_mut()
            .map_or_else(|| Arc::from([]), |output| output.rows(width, theme));
        PageRows {
            lines: head.into_iter().chain(rows.iter().cloned()).collect(),
            chosen: None,
        }
    }

    /// What stands above a job's output: the whole command, how the job is doing and where the rest
    /// of the output is.
    fn output_head(
        &self,
        job: &ListedJob,
        read: &ReadBack,
        now: Timestamp,
        width: usize,
        theme: &Theme,
    ) -> Vec<Line<'static>> {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let quiet = Style::new().fg(theme.quiet);
        let command = with_unseen_written_out(job.command.trim());
        let mut lines = said(&format!("Output of job {}", job.number), width, bold);
        lines.push(Line::default());
        lines.extend(said(&command, width, Style::new().fg(theme.text)));
        let mut about = self.state(job);
        if let Some(time) = time(job, now) {
            about = match &job.end {
                Some(_) => format!("{about} after {time}"),
                None => format!("{about} for {time}"),
            };
        }
        if let Some(bytes) = self.printed(job) {
            about = format!("{about}, {} of output", size(bytes));
        }
        lines.extend(said(&about, width, quiet));
        lines.push(Line::default());
        let printed_nothing = self.printed(job).is_some_and(|bytes| bytes == 0);
        let note = match read {
            ReadBack::Failed(why) => Some(format!("Halter can't read the output: {why}.")),
            ReadBack::Text {
                not_saved_after: Some(why),
                is_empty,
                ..
            } => {
                let what = if *is_empty {
                    "The output is not saved"
                } else {
                    "What it printed after this is not saved"
                };
                Some(format!("{what}: {}.", plain(why)))
            }
            ReadBack::Text { is_empty: true, .. } if job.end.is_none() => {
                Some("It has printed nothing so far.".to_owned())
            }
            ReadBack::Text { is_empty: true, .. } if printed_nothing => {
                Some("It printed nothing.".to_owned())
            }
            ReadBack::Text { is_empty: true, .. } => Some("No output was saved.".to_owned()),
            ReadBack::Text {
                has_more_before: true,
                ..
            } => Some("Only the newest part is shown here.".to_owned()),
            ReadBack::NotYet | ReadBack::Text { .. } => None,
        };
        if let Some(note) = note {
            lines.extend(said(&note, width, Style::new().fg(theme.faint)));
            lines.push(Line::default());
        }
        lines
    }

    /// How many bytes a job has printed, as far as it is known.
    fn printed(&self, job: &ListedJob) -> Option<u64> {
        match &job.end {
            Some(end) => end.output_bytes,
            None => self.sizes.get(&job.number).copied(),
        }
    }

    /// Whether a job runs, or how it ended, in a few words.
    fn state(&self, job: &ListedJob) -> String {
        match &job.end {
            Some(end) => ended(&end.ending),
            None if self.stopping.contains(&job.number) => "stopping".to_owned(),
            None => "running".to_owned(),
        }
    }

    fn table_page(&self, now: Timestamp, width: usize, theme: &Theme) -> PageRows {
        let bold = Style::new().fg(theme.text).add_modifier(Modifier::BOLD);
        let quiet = Style::new().fg(theme.quiet);
        let mut lines = said("Jobs", width, bold);
        lines.push(Line::default());
        if self.jobs.is_empty() {
            let none = "No background job has run in this session. The model starts one for a \
                 command that keeps running, such as a server.";
            lines.extend(said(none, width, quiet));
            return PageRows {
                lines: lines.into(),
                chosen: None,
            };
        }
        lines.extend(self.table(now, width, theme));
        let first_job = 3;
        let chosen = first_job + self.chosen;
        for group in self.notes() {
            lines.extend([Line::default(), Line::default()]);
            for note in group {
                lines.extend(said(&note, width, quiet));
            }
        }
        PageRows {
            lines: lines.into(),
            chosen: Some((chosen..chosen + 1, first_job)),
        }
    }

    /// What there is to say under the table while jobs run, in groups.
    fn notes(&self) -> Vec<Vec<String>> {
        let running = || self.jobs.iter().filter(|job| job.end.is_none());
        let addresses: Vec<String> = running()
            .flat_map(|job| job.ports.iter().map(move |port| (job.number, port)))
            .map(|(job, port)| format!("Job {job} is at http://localhost:{port}"))
            .collect();
        let mut groups = Vec::new();
        if !addresses.is_empty() {
            let mut group =
                vec!["The page runs in your browser, which can reach any site.".to_owned()];
            group.extend(addresses);
            groups.push(group);
        }
        if self.has_stand_in && self.counting() {
            groups.push(vec![
                "The empty file .halter in your project is Halter's. It goes away with the last \
                 job, so don't commit it."
                    .to_owned(),
            ]);
        }
        groups
    }

    /// The table with its heading. Where the window has no room for every column, the output goes
    /// first, then the time and then the port.
    fn table(&self, now: Timestamp, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let faint = Style::new().fg(theme.faint);
        let rows: Vec<Row> = self
            .jobs
            .iter()
            .map(|job| Row {
                number: job.number.to_string(),
                command: first_line(&job.command),
                state: self.state(job),
                others: [
                    time(job, now).unwrap_or_default(),
                    ports(job),
                    self.printed(job).map_or_else(String::new, size),
                ],
            })
            .collect();
        let head = Row {
            number: "Job".to_owned(),
            command: "Command".to_owned(),
            state: "State".to_owned(),
            others: ["Time", "Port", "Output"].map(str::to_owned),
        };
        let layout = Columns::fitting(&head, &rows, width.saturating_sub(TEXT_START + MARGIN));
        let mut lines = vec![Line::from(layout.spans(&head, [faint; 3]))];
        lines[0].spans.insert(0, Span::raw(" ".repeat(TEXT_START)));
        let styles = [theme.text, theme.text, theme.quiet].map(|colour| Style::new().fg(colour));
        for (index, row) in rows.iter().enumerate() {
            let is_chosen = index == self.chosen;
            let mark = if is_chosen { marks::CHOSEN } else { " " };
            let mut spans = vec![
                Span::raw(" ".repeat(MARGIN)),
                Span::styled(mark, Style::new().fg(theme.amber)),
                Span::raw(" ".repeat(TEXT_START - MARGIN - 1)),
            ];
            spans.extend(layout.spans(row, styles));
            let mut line = Line::from(spans);
            if is_chosen {
                // The fill reaches the edge of the window.
                let rest = " ".repeat(width.saturating_sub(line.width()));
                line = line.style(Style::new().bg(theme.chosen_fill));
                line.push_span(Span::raw(rest));
            }
            lines.push(line);
        }
        lines
    }
}

/// The cells of one row of the table.
struct Row {
    number: String,
    command: String,
    state: String,
    /// The time, the ports and the output.
    others: [String; 3],
}

/// How many columns each cell takes. One that is not shown takes none.
struct Columns {
    number: usize,
    command: usize,
    state: usize,
    others: [usize; 3],
}

impl Columns {
    /// The widths for `rows` under `head` in `room` columns.
    fn fitting(head: &Row, rows: &[Row], room: usize) -> Columns {
        let widest = |cell: fn(&Row) -> &str| {
            let cells = rows
                .iter()
                .chain([head])
                .map(|row| display_width(cell(row)));
            cells.max().unwrap_or(0)
        };
        let number = widest(|row| &row.number);
        let state = widest(|row| &row.state);
        let command = widest(|row| &row.command);
        let mut others = [
            widest(|row| &row.others[0]),
            widest(|row| &row.others[1]),
            widest(|row| &row.others[2]),
        ];
        let left = |others: &[usize; 3], state: usize| {
            let shown = others.iter().filter(|width| **width > 0);
            let taken: usize = shown.map(|width| GAP + width).sum();
            room.saturating_sub(number + GAP + GAP + state + taken)
        };
        let least = command.min(COMMAND_WIDTH);
        for dropped in [2, 0, 1] {
            if left(&others, state) >= least {
                break;
            }
            others[dropped] = 0;
        }
        let state = state.min(room.saturating_sub(number + GAP + GAP + least));
        Columns {
            number,
            command: command.min(left(&others, state)),
            state,
            others,
        }
    }

    /// The cells of `row`, with the styles of the number, the command and the rest.
    fn spans(&self, row: &Row, [number, command, rest]: [Style; 3]) -> Vec<Span<'static>> {
        let mut cells = vec![
            (&row.number, self.number, number),
            (&row.command, self.command, command),
            (&row.state, self.state, rest),
        ];
        let others = row.others.iter().zip(self.others);
        let shown = others.filter(|(_, width)| *width > 0);
        cells.extend(shown.map(|(cell, width)| (cell, width, rest)));
        let mut spans = Vec::new();
        for (index, (cell, width, style)) in cells.into_iter().enumerate() {
            if index > 0 {
                spans.push(Span::raw(" ".repeat(GAP)));
            }
            let cell = cut(cell, width);
            let empty = width.saturating_sub(display_width(&cell));
            spans.push(Span::styled(cell, style));
            spans.push(Span::raw(" ".repeat(empty)));
        }
        spans
    }
}

/// The first line of a command, with a mark where more follow.
fn first_line(command: &str) -> String {
    let mut lines = command.trim().lines();
    let first = in_one_row(lines.next().unwrap_or_default());
    match lines.next() {
        Some(_) => format!("{first} {}", marks::FOLDED),
        None => first,
    }
}

/// How long a job has run or ran, or none when nobody knows.
fn time(job: &ListedJob, now: Timestamp) -> Option<String> {
    let seconds = match &job.end {
        Some(end) => end.ran_ms? / 1000,
        None => u64::try_from(now.duration_since(job.started).as_secs()).unwrap_or(0),
    };
    Some(duration(seconds))
}

fn ports(job: &ListedJob) -> String {
    let ports: Vec<String> = job.ports.iter().map(u16::to_string).collect();
    ports.join(" ")
}

/// How a job ended, in words short enough for the table.
fn ended(ending: &JobEnding) -> String {
    match ending {
        JobEnding::Exited {
            exit_code: Some(code),
            ..
        } => format!("exit code {code}"),
        JobEnding::Exited {
            signal: Some(number),
            ..
        } => Signal::try_from(*number).map_or_else(
            |_| format!("signal {number}"),
            |signal| signal.as_str().to_owned(),
        ),
        JobEnding::Exited { .. } => "ended".to_owned(),
        JobEnding::StoppedByModel => "stopped by the model".to_owned(),
        JobEnding::StoppedByUser => "stopped by you".to_owned(),
        JobEnding::SessionClosed => "stopped at the close".to_owned(),
        JobEnding::Rewound => "stopped by a rewind".to_owned(),
        JobEnding::DiskLimit => "stopped, disk full".to_owned(),
        JobEnding::ClosedFileOpened { .. } | JobEnding::PausedJobMoved { .. } => {
            "stopped by Halter".to_owned()
        }
        JobEnding::FailedToStart { .. } => "did not start".to_owned(),
        JobEnding::CutOff => "cut off".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::ui::listed_jobs::JobEnd;
    use crate::ui::theme::DARK;

    fn at(second: i64) -> Timestamp {
        Timestamp::from_second(1_800_000_000 + second).unwrap()
    }

    fn job(number: u32, ending: Option<JobEnding>) -> ListedJob {
        ListedJob {
            number,
            command: "npm run dev".to_owned(),
            ports: Vec::new(),
            started: at(0),
            end: ending.map(|ending| JobEnd {
                ending,
                ran_ms: Some(192_000),
                output_bytes: Some(10),
            }),
        }
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let folder =
                std::env::temp_dir().join(format!("halter-jobs-{}-{name}", std::process::id()));
            fs::create_dir_all(&folder).unwrap();
            Scratch(folder)
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.0.join(name), text).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn text(page: &mut JobsPage, second: i64) -> String {
        let rows = page.lines(at(second), 100, &DARK);
        let rows = rows
            .lines
            .iter()
            .map(|row| row.to_string().trim().to_owned());
        rows.collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_page_starts_on_the_first_job_that_runs_or_on_the_last_one() {
        let ended = || Some(JobEnding::CutOff);
        let page = JobsPage::new(vec![job(1, ended()), job(2, None), job(3, None)]);
        assert_eq!(page.chosen, 1);
        let page = JobsPage::new(vec![job(1, ended()), job(2, ended())]);
        assert_eq!(page.chosen, 1);
    }

    #[test]
    fn a_command_hides_no_character_from_the_user() {
        let mut hiding = job(1, None);
        hiding.command = "echo \u{202e}txt".to_owned();
        let mut page = JobsPage::new(vec![hiding]);
        for _ in ["in the list", "above its output"] {
            assert!(text(&mut page, 0).contains("echo \\u{202e}txt"));
            page.take_key(KeyCode::Enter);
        }
    }

    #[test]
    fn the_keys_choose_a_job_stop_it_and_scroll_its_output() {
        let mut page = JobsPage::new(vec![job(1, None), job(2, None), job(3, None)]);
        let mut chosen = Vec::new();
        for code in [
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Down,
            KeyCode::Up,
        ] {
            assert_eq!(page.take_key(code), Asked::Nothing);
            chosen.push(page.chosen);
        }
        assert_eq!(chosen, [0, 1, 2, 2, 1]);
        let rows = page.lines(at(0), 100, &DARK);
        assert_eq!(rows.chosen, Some((4..5, 3)));
        assert!(rows.lines[4].to_string().contains(marks::CHOSEN));

        assert!(text(&mut page, 0).contains("running"));
        assert_eq!(page.take_key(KeyCode::Char('s')), Asked::Stop(2));
        assert_eq!(page.take_key(KeyCode::Char('s')), Asked::Nothing);
        assert_eq!(text(&mut page, 0).matches("stopping").count(), 1);

        assert_eq!(page.take_key(KeyCode::Enter), Asked::Turn);
        for (code, asked) in [
            (KeyCode::Up, Asked::Up(1)),
            (KeyCode::Down, Asked::Down(1)),
            (KeyCode::PageUp, Asked::Up(ROWS_AT_ONCE)),
            (KeyCode::PageDown, Asked::Down(ROWS_AT_ONCE)),
        ] {
            assert_eq!(page.take_key(code), asked);
        }
        assert_eq!(page.chosen, 1);
    }

    #[test]
    fn a_page_with_no_job_offers_no_key_for_one() {
        let mut page = JobsPage::new(Vec::new());
        for code in [KeyCode::Enter, KeyCode::Char('s'), KeyCode::Down] {
            assert_eq!(page.take_key(code), Asked::Nothing);
        }
        assert!(!page.shows_output());
        assert_eq!(page.keys(&crate::ui::key_names::MAC).len(), 1);
        assert!(text(&mut page, 0).contains("No background job has run"));
    }

    #[test]
    fn every_way_a_job_ends_has_its_words() {
        let exited = |exit_code, signal| JobEnding::Exited { exit_code, signal };
        for (ending, words) in [
            (exited(Some(1), None), "exit code 1"),
            (exited(None, Some(9)), "SIGKILL"),
            (exited(None, Some(99)), "signal 99"),
            (exited(None, None), "ended"),
            (JobEnding::StoppedByModel, "stopped by the model"),
            (JobEnding::StoppedByUser, "stopped by you"),
            (JobEnding::SessionClosed, "stopped at the close"),
            (JobEnding::Rewound, "stopped by a rewind"),
            (JobEnding::DiskLimit, "stopped, disk full"),
            (
                JobEnding::ClosedFileOpened {
                    path: ".env".to_owned(),
                },
                "stopped by Halter",
            ),
            (
                JobEnding::PausedJobMoved { paused_job: 1 },
                "stopped by Halter",
            ),
            (
                JobEnding::FailedToStart {
                    reason: "no shell".to_owned(),
                },
                "did not start",
            ),
            (JobEnding::CutOff, "cut off"),
        ] {
            assert_eq!(ended(&ending), words);
        }
    }

    #[test]
    fn output_is_read_again_only_after_a_moment_and_no_more_once_the_jobs_have_ended() {
        let scratch = Scratch::new("again");
        let quarter = Duration::from_millis(250);
        let mut page = JobsPage::new(vec![job(1, None)]);
        page.take_key(KeyCode::Enter);
        assert!(page.look(&scratch.0, &scratch.0, at(1)));
        assert!(text(&mut page, 1).contains("It has printed nothing so far."));
        scratch.write("job-1.txt", "10%\r20%\rready\n");
        assert!(!page.look(&scratch.0, &scratch.0, at(1)));
        assert!(page.look(&scratch.0, &scratch.0, at(1) + quarter));
        let shown = text(&mut page, 2);
        assert!(
            shown.contains("running for 2s, 14 bytes of output"),
            "{shown}"
        );
        assert!(shown.ends_with("\nready"), "{shown}");

        page.changed(vec![job(1, Some(JobEnding::StoppedByUser))]);
        scratch.write("job-1.txt", "bye\n");
        assert!(page.look(&scratch.0, &scratch.0, at(3)));
        let shown = text(&mut page, 9);
        assert!(
            shown.contains("stopped by you after 3m 12s, 10 bytes"),
            "{shown}"
        );
        assert!(shown.ends_with("\nbye"), "{shown}");
        assert!(!page.look(&scratch.0, &scratch.0, at(9)));
    }

    #[test]
    fn the_text_stands_still_while_the_user_reads_further_up() {
        let scratch = Scratch::new("still");
        scratch.write("job-1.txt", "one\n");
        let mut page = JobsPage::new(vec![job(1, None)]);
        page.take_key(KeyCode::Enter);
        page.look(&scratch.0, &scratch.0, at(1));
        assert!(page.follows_the_end());
        for up in [KeyCode::Up, KeyCode::PageUp] {
            page.take_key(KeyCode::End);
            assert!(matches!(page.take_key(up), Asked::Up(_)));
            assert!(!page.follows_the_end());
        }
        scratch.write("job-1.txt", "one\ntwo\n");
        page.look(&scratch.0, &scratch.0, at(2));
        assert!(text(&mut page, 2).ends_with("one"));
        page.drawn(false);
        assert!(!page.follows_the_end());
        page.drawn(true);
        assert!(page.follows_the_end(), "the user came back to the end");
        page.look(&scratch.0, &scratch.0, at(3));
        assert!(text(&mut page, 3).ends_with("two"));

        page.take_key(KeyCode::Up);
        scratch.write("job-1.txt", "one\ntwo\nthree\n");
        page.changed(vec![job(1, Some(JobEnding::CutOff))]);
        page.look(&scratch.0, &scratch.0, at(4));
        assert!(text(&mut page, 4).ends_with("two"));
        page.take_key(KeyCode::End);
        assert!(page.look(&scratch.0, &scratch.0, at(5)));
        assert!(text(&mut page, 5).ends_with("three"));
    }

    #[test]
    fn output_that_cannot_be_shown_whole_says_so() {
        let scratch = Scratch::new("whole");
        let mut page = JobsPage::new(vec![job(1, Some(JobEnding::CutOff))]);
        page.take_key(KeyCode::Enter);
        page.look(&scratch.0, &scratch.0, at(1));
        assert!(text(&mut page, 1).contains("No output was saved."));

        let mut silent = job(1, Some(JobEnding::CutOff));
        silent.end.as_mut().unwrap().output_bytes = Some(0);
        page.changed(vec![silent]);
        assert!(text(&mut page, 1).contains("It printed nothing."));

        fs::create_dir(scratch.0.join("job-1.txt")).unwrap();
        page.changed(vec![job(1, Some(JobEnding::CutOff))]);
        page.look(&scratch.0, &scratch.0, at(2));
        assert!(text(&mut page, 2).contains("Halter can't read the output: "));
        fs::remove_dir(scratch.0.join("job-1.txt")).unwrap();

        scratch.write("job-1.txt", &"a line\n".repeat(40_000));
        page.changed(vec![job(1, Some(JobEnding::CutOff))]);
        page.look(&scratch.0, &scratch.0, at(3));
        let shown = text(&mut page, 3);
        assert!(shown.contains("Only the newest part is shown here."));
        let lines = shown.matches("a line").count();
        assert!((37_000..38_000).contains(&lines), "{lines} lines of 256 KB");

        scratch.write("job-1.not-saved.txt", "the disk is nearly full");
        page.changed(vec![job(1, Some(JobEnding::CutOff))]);
        page.look(&scratch.0, &scratch.0, at(4));
        let shown = text(&mut page, 4);
        let why = "What it printed after this is not saved: the disk is nearly full.";
        assert!(shown.contains(why), "{shown}");
        fs::remove_file(scratch.0.join("job-1.txt")).unwrap();
        page.changed(vec![job(1, None)]);
        page.look(&scratch.0, &scratch.0, at(5));
        let shown = text(&mut page, 5);
        assert!(
            shown.contains("The output is not saved: the disk"),
            "{shown}"
        );
    }

    #[test]
    fn halters_empty_file_is_named_only_while_a_job_keeps_it() {
        let scratch = Scratch::new("stand-in");
        scratch.write(".halter", "");
        let mut page = JobsPage::new(vec![job(1, None)]);
        page.look(&scratch.0, &scratch.0, at(1));
        assert!(
            !text(&mut page, 1).contains(".halter"),
            "the user can write it"
        );
        let file = scratch.0.join(".halter");
        let mut permissions = file.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        page.look(&scratch.0, &scratch.0, at(2));
        assert!(text(&mut page, 2).contains("The empty file .halter"));
        page.changed(vec![job(1, Some(JobEnding::StoppedByUser))]);
        assert!(!text(&mut page, 2).contains(".halter"));
    }
}
