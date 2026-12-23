//! The page of Halter's settings: one list of rows on each of its sheets, what the chosen row
//! does, and the second screen that asks before the agent gets more freedom.

use std::ops::Range;
use std::path::Path;

use halter_core::checkpoints::CheckpointsOff;
use halter_core::policy::{CheckpointSettings, Policy, PolicyChange, PolicyError};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::unseen_characters::with_unseen_written_out;
use halter_core::when_asked::WhenAsked;
use jiff::Timestamp;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::checkpoint_words::{WHAT_THEY_DO, why_off};
use crate::ui::gate_question::{SETTLE, settled};
use crate::ui::item_lines::{MARGIN, TEXT_START, display_width, plain, wrap};
use crate::ui::key_hints::KeyHint;
use crate::ui::key_names::KeyNames;
use crate::ui::layout::{Spacing, View};
use crate::ui::settings::spacing_name;
use crate::ui::slash_command::{SlashCommand, Then, choices};
use crate::ui::step_lines::cut;
use crate::ui::theme::{Theme, ThemeName, marks};

/// The empty columns between two columns of a table.
const COLUMN_GAP: usize = 3;

/// The days of checkpoints the page offers to keep.
const DAYS_OFFERED: [u32; 5] = [7, 14, 30, 90, 365];

/// What a broken file means for sessions.
const STOPS_NEW_SESSIONS: &str = "This session keeps the settings it started with. New sessions \
    won't start until the error is fixed.";

/// What the page says once `change` is in the policy file. A flag Halter was started with wins
/// over the file in each session it starts.
pub(crate) fn saved(change: &PolicyChange, in_force: &InForce) -> String {
    let flag = match change {
        PolicyChange::WhenAsked(_) => in_force.when_asked_is_a_flag.then_some("--when-asked"),
        PolicyChange::Checkpoints(_) | PolicyChange::CheckpointDays(_) => {
            (in_force.checkpoints_off == Some(CheckpointsOff::Flag)).then_some("--no-checkpoints")
        }
        PolicyChange::Search(_) | PolicyChange::Server { .. } | PolicyChange::Tool { .. } => None,
    };
    match flag {
        None => "Saved to policy.toml. This session stays as it is, and /new starts one that \
                 uses it."
            .to_owned(),
        Some(flag) => format!(
            "Saved to policy.toml. Halter was started with {flag}, so this session and those \
             /new starts keep to that. Start Halter without it to use the change."
        ),
    }
}

/// What the page says when the file held another value than the page showed.
pub(crate) const CHANGED_MEANWHILE: &str = "policy.toml was changed while this page was open, so \
    nothing was saved. The page shows the file as it is now.";

/// What the page knows of the policy file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PolicyFile {
    /// The policy as a new session would read it, or what is wrong with the file.
    pub(crate) policy: Result<Policy, BrokenFile>,
    /// The file it leads to, when it is a link, with the home folder written as `~`.
    pub(crate) leads_to: Option<String>,
}

/// A policy file that stops new sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrokenFile {
    /// Whether it is the user's own file. The project's one may come with the project, so the
    /// page never opens it: a link there could lead the user's editor to any file of theirs.
    pub(crate) is_own: bool,
    /// The line with the error, where it is known.
    pub(crate) line: Option<usize>,
    /// What is wrong.
    pub(crate) problem: String,
    /// Whether the user's editor can open the file at a line.
    pub(crate) opens_at_line: bool,
}

/// What the open session goes by, whatever the file says now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InForce {
    /// What is around the session's commands.
    pub(crate) sandbox: SandboxSetting,
    /// Who answers a call that needs a decision.
    pub(crate) when_asked: WhenAsked,
    /// Whether that was given as a flag, which each session Halter starts goes by.
    pub(crate) when_asked_is_a_flag: bool,
    /// Why the session takes no checkpoints, when it doesn't.
    pub(crate) checkpoints_off: Option<CheckpointsOff>,
    /// How many days it keeps checkpoints.
    pub(crate) keep_days: u32,
}

/// How the screen looks now.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Appearance {
    /// The theme.
    pub(crate) theme: ThemeName,
    /// The spacing, or none while the window's height decides.
    pub(crate) spacing: Option<Spacing>,
    /// How much of each step is shown.
    pub(crate) view: View,
}

/// What a key asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Nothing outside the page.
    Nothing,
    /// To close the page.
    Close,
    /// To change this setting in the policy file, which held the policy given with it.
    Change(Box<Policy>, PolicyChange),
    /// To change how the screen looks.
    Look(SlashCommand),
    /// To open the user's policy file in their editor, at this line where one is wrong.
    OpenFile(Option<usize>),
    /// A yes to a question that the window has no room to show whole.
    NotInSight,
}

/// The page: the sheets the user went through to the one in sight, and the policy file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettingsPage {
    file: PolicyFile,
    in_force: InForce,
    /// The sheets, the one in sight last. Never empty.
    open: Vec<OpenSheet>,
    /// What the last change came to, in a sentence that stands where the chosen row's words do.
    said: Option<String>,
}

/// A sheet and where the user is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OpenSheet {
    sheet: Sheet,
    chosen: usize,
    /// Since when it is in sight, which the yes of a question is timed from.
    shown_at: Option<Timestamp>,
    /// Whether the last draw had room for all of it.
    whole_in_sight: bool,
}

impl OpenSheet {
    fn new(sheet: Sheet, chosen: usize) -> OpenSheet {
        OpenSheet {
            sheet,
            chosen,
            shown_at: None,
            whole_in_sight: false,
        }
    }
}

/// One screen of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sheet {
    /// Every setting.
    Settings,
    /// The settings of checkpoints.
    Checkpoints,
    /// How long checkpoints are kept.
    KeepDays,
    /// Who answers a call that needs approval.
    Approvals,
    /// The three choices of how the screen looks.
    Appearance,
    /// The choices of one of them, listed as after this command.
    Look(&'static str),
    /// The question before a change that gives the agent more freedom.
    Question(Question),
}

/// A question that only `y` says yes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    /// Whether checkpoints may be turned off.
    CheckpointsOff,
    /// Whether a model may answer approvals.
    ReviewerAnswers,
    /// Whether calls may be refused where no sandbox is around them, which also lets commands
    /// run that Halter can't read.
    UnreadableRuns,
}

/// A row of a sheet's table.
struct Row {
    name: String,
    value: String,
    /// What the row is or does, in full sentences.
    about: Vec<String>,
    /// What Return does on it.
    does: String,
    then: OnReturn,
}

/// What Return on a row does.
#[derive(Clone)]
enum OnReturn {
    Open(Sheet),
    Change(PolicyChange),
    Look(SlashCommand),
    /// Nothing, since the row is the choice that holds already.
    Stay,
}

impl Question {
    fn title(self) -> &'static str {
        match self {
            Question::CheckpointsOff => "Turn checkpoints off?",
            Question::ReviewerAnswers => "Let the reviewer model answer?",
            Question::UnreadableRuns => "Let commands run that Halter can't read?",
        }
    }

    fn words(self, policy: &Policy) -> String {
        match self {
            Question::CheckpointsOff => "New sessions won't save your files before they change \
                them, so /rewind can't bring files back in those sessions."
                .to_owned(),
            Question::ReviewerAnswers => {
                let profile = policy
                    .review
                    .as_ref()
                    .map(|review| review.profile.display());
                let model = profile.map_or_else(String::new, |path| format!(" in {path}"));
                let sent = match &policy.review {
                    Some(review) if review.send_files => {
                        " Its provider is sent the script files that such a call runs."
                    }
                    _ => "",
                };
                format!(
                    "In new sessions, the model{model} approves or refuses calls in your place. \
                     It can approve a command that you would refuse. You answer only when it \
                     can't decide.{sent}"
                )
            }
            Question::UnreadableRuns => "Your sandbox setting is outside, so Halter stops a \
                command it can't read, such as one put together while it runs. With this setting, \
                new sessions run it without asking. They refuse every other call that needs \
                approval."
                .to_owned(),
        }
    }

    fn yes(self) -> (&'static str, PolicyChange) {
        match self {
            Question::CheckpointsOff => ("turn them off", PolicyChange::Checkpoints(false)),
            Question::ReviewerAnswers => {
                ("let it answer", PolicyChange::WhenAsked(WhenAsked::Review))
            }
            Question::UnreadableRuns => {
                ("let them run", PolicyChange::WhenAsked(WhenAsked::Refuse))
            }
        }
    }

    /// What Esc does.
    fn no(self) -> &'static str {
        match self {
            Question::CheckpointsOff => "keep them on",
            Question::ReviewerAnswers | Question::UnreadableRuns => "keep it as it is",
        }
    }
}

impl SettingsPage {
    /// The page on its first row.
    pub(crate) fn new(file: PolicyFile, in_force: InForce) -> SettingsPage {
        SettingsPage {
            file,
            in_force,
            open: vec![OpenSheet::new(Sheet::Settings, 0)],
            said: None,
        }
    }

    /// Takes in the policy file as it is now, and says `said` about it. The user stays on the row
    /// they are on, wherever it is by now, unless the file can't be used any more.
    pub(crate) fn file_is(&mut self, file: PolicyFile, said: Option<String>, look: Appearance) {
        let name = self
            .rows(look)
            .into_iter()
            .nth(self.sheet().chosen)
            .map(|row| row.name);
        self.file = file;
        self.said = said;
        if self.is_broken() {
            self.open.truncate(1);
        }
        let rows = self.rows(look);
        let same_row = rows.iter().position(|row| Some(&row.name) == name.as_ref());
        let last = rows.len().saturating_sub(1);
        let sheet = self.sheet_mut();
        sheet.chosen = same_row.unwrap_or(sheet.chosen.min(last));
    }

    /// Whether the page shows only what is wrong with the policy file.
    pub(crate) fn is_broken(&self) -> bool {
        self.file.policy.is_err()
    }

    /// The rows of the sheet in sight, or none while the policy file can't be used.
    fn rows(&self, look: Appearance) -> Vec<Row> {
        self.file.policy.as_ref().map_or_else(
            |_| Vec::new(),
            |policy| rows(self.sheet().sheet, policy, &self.in_force, look),
        )
    }

    fn sheet(&self) -> &OpenSheet {
        self.open.last().expect("the first sheet is never closed")
    }

    fn sheet_mut(&mut self) -> &mut OpenSheet {
        self.open
            .last_mut()
            .expect("the first sheet is never closed")
    }

    /// Notes that the page is drawn at `now`, and whether all that counts was in sight.
    pub(crate) fn drawn_at(&mut self, now: Timestamp, whole_in_sight: bool) {
        let sheet = self.sheet_mut();
        sheet.shown_at.get_or_insert(now);
        sheet.whole_in_sight = whole_in_sight;
    }

    /// Whether the page takes a key pressed at `now`: the yes to a question waits until the
    /// question has been in sight a moment.
    pub(crate) fn takes_key_at(&self, code: KeyCode, now: Timestamp) -> bool {
        let sheet = self.sheet();
        !matches!(sheet.sheet, Sheet::Question(_))
            || code == KeyCode::Esc
            || settled(sheet.shown_at, SETTLE, now)
    }

    /// Takes a key.
    pub(crate) fn take_key(&mut self, code: KeyCode, look: Appearance) -> Asked {
        if code == KeyCode::Esc {
            if self.open.len() == 1 {
                return Asked::Close;
            }
            self.open.pop();
            self.said = None;
            return Asked::Nothing;
        }
        let policy = match &self.file.policy {
            Ok(policy) => policy.clone(),
            Err(broken) if broken.is_own && matches!(code, KeyCode::Char('e' | 'E')) => {
                return Asked::OpenFile(broken.line);
            }
            Err(_) => return Asked::Nothing,
        };
        if let Sheet::Question(question) = self.sheet().sheet {
            return self.answer(question, code, policy);
        }
        let rows = self.rows(look);
        let last = rows.len().saturating_sub(1);
        match code {
            KeyCode::Up => self.go_to(self.sheet().chosen.saturating_sub(1)),
            KeyCode::Down => self.go_to((self.sheet().chosen + 1).min(last)),
            KeyCode::Char('e' | 'E') => return Asked::OpenFile(None),
            KeyCode::Enter => {
                let row = rows.get(self.sheet().chosen);
                return self.enter(row.map(|row| row.then.clone()), policy, look);
            }
            _ => {}
        }
        Asked::Nothing
    }

    fn go_to(&mut self, row: usize) {
        self.sheet_mut().chosen = row;
        self.said = None;
    }

    fn enter(&mut self, then: Option<OnReturn>, policy: Policy, look: Appearance) -> Asked {
        match then {
            Some(OnReturn::Open(sheet)) => {
                // A list of choices opens on the one that holds.
                let current = rows(sheet, &policy, &self.in_force, look)
                    .iter()
                    .position(|row| matches!(row.then, OnReturn::Stay));
                self.open
                    .push(OpenSheet::new(sheet, current.unwrap_or_default()));
                self.said = None;
                Asked::Nothing
            }
            Some(OnReturn::Change(change)) => Asked::Change(Box::new(policy), change),
            Some(OnReturn::Look(command)) => Asked::Look(command),
            Some(OnReturn::Stay) | None => Asked::Nothing,
        }
    }

    fn answer(&mut self, question: Question, code: KeyCode, policy: Policy) -> Asked {
        if !matches!(code, KeyCode::Char('y' | 'Y')) {
            return Asked::Nothing;
        }
        if !self.sheet().whole_in_sight {
            return Asked::NotInSight;
        }
        self.open.pop();
        Asked::Change(Box::new(policy), question.yes().1)
    }

    /// What Esc does on the sheet in sight.
    pub(crate) fn escape(&self) -> &'static str {
        match self.sheet().sheet {
            Sheet::Question(question) => question.no(),
            _ if self.open.len() == 1 => "close",
            _ => "go back",
        }
    }

    /// The keys that act on the sheet in sight, each with what it does.
    pub(crate) fn keys(&self, names: &KeyNames, look: Appearance) -> Vec<KeyHint> {
        if let Err(broken) = &self.file.policy {
            let opens = broken.is_own.then(|| KeyHint::new("e", broken.opens()));
            return opens.into_iter().collect();
        }
        if let Sheet::Question(question) = self.sheet().sheet {
            return vec![KeyHint::new("y", question.yes().0)];
        }
        let rows = self.rows(look);
        let mut keys = vec![KeyHint::new("↑ ↓", "choose a row")];
        if let Some(row) = rows.get(self.sheet().chosen)
            && !matches!(row.then, OnReturn::Stay)
        {
            keys.push(KeyHint::new(names.send, row.does.clone()));
        }
        if !matches!(self.sheet().sheet, Sheet::Appearance | Sheet::Look(_)) {
            keys.push(KeyHint::new("e", "open policy.toml in your editor"));
        }
        keys
    }

    /// The sheet's lines for a window `width` columns wide, which of them have to be in sight
    /// together, and how many stand above the first row. What the last change came to is what
    /// has to be in sight, where there is something to say of one.
    pub(crate) fn lines(
        &self,
        look: Appearance,
        width: usize,
        theme: &Theme,
    ) -> (Vec<Line<'static>>, Range<usize>, usize) {
        let room = width.saturating_sub(TEXT_START + MARGIN).max(1);
        let policy = match &self.file.policy {
            Ok(policy) => policy,
            Err(broken) => {
                let mut lines = vec![title("Settings"), Line::default()];
                if let Some(said) = &self.said {
                    lines.extend(paragraph(said, room, theme.text));
                    lines.push(Line::default());
                }
                lines.extend(paragraph(&broken.heading(), room, theme.red));
                lines.push(Line::default());
                lines.extend(paragraph(&broken.problem, room, theme.quiet));
                lines.push(Line::default());
                lines.extend(paragraph(STOPS_NEW_SESSIONS, room, theme.quiet));
                let end = lines.len();
                return (lines, 0..end, 0);
            }
        };
        let sheet = self.sheet();
        if let Sheet::Question(question) = sheet.sheet {
            let mut lines = vec![title(question.title()), Line::default()];
            lines.extend(paragraph(&question.words(policy), room, theme.text));
            let end = lines.len();
            return (lines, 0..end, 0);
        }
        let rows = rows(sheet.sheet, policy, &self.in_force, look);
        let headings = sheet.sheet.headings();
        let names = rows.iter().map(|row| display_width(&row.name));
        let second = names.chain([display_width(headings[0])]).max().unwrap_or(0) + COLUMN_GAP;
        let mut lines = vec![title(sheet.sheet.title()), Line::default()];
        lines.push(cells(
            headings.map(str::to_owned),
            second,
            room,
            theme.faint,
            theme.faint,
        ));
        let first_row = lines.len();
        for (index, row) in rows.iter().enumerate() {
            let line = cells(
                [row.name.clone(), row.value.clone()],
                second,
                room,
                theme.text,
                theme.quiet,
            );
            lines.push(if index == sheet.chosen {
                marked(line, width, theme)
            } else {
                line
            });
        }
        lines.extend([Line::default(), Line::default()]);
        if let Some(said) = &self.said {
            let start = lines.len();
            lines.extend(paragraph(said, room, theme.quiet));
            let end = lines.len();
            return (lines, start..end, first_row);
        }
        let words = rows.get(sheet.chosen).map(|row| row.about.clone());
        let words = words.unwrap_or_default();
        for (index, words) in words.iter().enumerate() {
            if index > 0 {
                lines.push(Line::default());
            }
            lines.extend(paragraph(words, room, theme.quiet));
        }
        if let (Sheet::Settings, Some(target)) = (sheet.sheet, &self.file.leads_to) {
            lines.push(Line::default());
            let words = format!("policy.toml is a link, so changes go to {target}.");
            lines.extend(paragraph(&words, room, theme.quiet));
        }
        let end = lines.len();
        (lines, first_row + sheet.chosen..end, first_row)
    }
}

impl Sheet {
    fn title(self) -> &'static str {
        match self {
            Sheet::Settings => "Settings",
            Sheet::Checkpoints => "Checkpoints",
            Sheet::KeepDays => "How long to keep checkpoints",
            Sheet::Approvals => "Approvals",
            Sheet::Appearance => "Appearance",
            Sheet::Look("/theme") => "Theme",
            Sheet::Look("/spacing") => "Spacing",
            Sheet::Look(_) => "View",
            Sheet::Question(question) => question.title(),
        }
    }

    /// The headings of its two columns.
    fn headings(self) -> [&'static str; 2] {
        match self {
            Sheet::Settings => ["All projects", "Now"],
            Sheet::Checkpoints | Sheet::Appearance | Sheet::Question(_) => ["Setting", "Now"],
            Sheet::KeepDays => ["Time", "policy.toml"],
            Sheet::Approvals => ["Who answers", "policy.toml"],
            Sheet::Look(_) => ["Choice", "What it does"],
        }
    }
}

/// The rows of a sheet.
fn rows(sheet: Sheet, policy: &Policy, in_force: &InForce, look: Appearance) -> Vec<Row> {
    match sheet {
        Sheet::Settings => settings_rows(policy, in_force, look),
        Sheet::Checkpoints => checkpoint_rows(policy.checkpoints, in_force),
        Sheet::KeepDays => day_rows(policy.checkpoints.keep_days),
        Sheet::Approvals => approval_rows(policy, in_force),
        Sheet::Appearance => appearance_rows(look),
        Sheet::Look(command) => look_rows(command, look),
        Sheet::Question(_) => Vec::new(),
    }
}

fn settings_rows(policy: &Policy, in_force: &InForce, look: Appearance) -> Vec<Row> {
    let spacing = look
        .spacing
        .map_or("spacing by window height".to_owned(), |spacing| {
            format!("{} spacing", spacing_name(spacing))
        });
    vec![
        Row {
            name: "Checkpoints".to_owned(),
            value: checkpoints_now(policy.checkpoints, in_force),
            about: checkpoints_about(in_force),
            does: "open checkpoints".to_owned(),
            then: OnReturn::Open(Sheet::Checkpoints),
        },
        Row {
            name: "Approvals".to_owned(),
            value: approvals_now(new_sessions_ask(policy), in_force.when_asked),
            about: vec![
                "Halter stops some commands before they run, such as git push --force, and needs \
                 a yes. This sets who gives it."
                    .to_owned(),
            ],
            does: "choose who answers".to_owned(),
            then: OnReturn::Open(Sheet::Approvals),
        },
        Row {
            name: "Appearance".to_owned(),
            value: format!("{} theme, {spacing}", capitalized(look.theme.name())),
            about: vec![
                "The theme, the spacing and how much of each step you see. /theme, /spacing and \
                 /view change the same settings."
                    .to_owned(),
            ],
            does: "open appearance".to_owned(),
            then: OnReturn::Open(Sheet::Appearance),
        },
    ]
}

/// Whether checkpoints are on in the open session, and in new ones where they differ.
fn checkpoints_now(new: CheckpointSettings, in_force: &InForce) -> String {
    let here = in_force.checkpoints_off.is_none();
    let now = if here {
        format!("On, kept for {}", days(in_force.keep_days))
    } else {
        "Off".to_owned()
    };
    match (here, new.enabled) {
        (true, true) if new.keep_days != in_force.keep_days => {
            format!("{now}. New sessions keep them for {}.", days(new.keep_days))
        }
        (true, false) => format!("{now}. New sessions take none."),
        (false, true) if switched_off(in_force) => format!("{now}. New sessions take them."),
        (true, true) | (false, _) => now,
    }
}

/// Whether the user switched the open session's checkpoints off, so that a new session can take
/// them where the file says so.
fn switched_off(in_force: &InForce) -> bool {
    matches!(
        in_force.checkpoints_off,
        Some(CheckpointsOff::Flag | CheckpointsOff::Policy)
    )
}

fn checkpoints_about(in_force: &InForce) -> Vec<String> {
    let mut about = vec![WHAT_THEY_DO.to_owned()];
    if let Some(reason) = &in_force.checkpoints_off {
        about.push(format!("This session takes none. {}.", why_off(reason)));
    }
    about
}

fn checkpoint_rows(new: CheckpointSettings, in_force: &InForce) -> Vec<Row> {
    let (does, then) = if new.enabled {
        (
            "turn checkpoints off",
            OnReturn::Open(Sheet::Question(Question::CheckpointsOff)),
        )
    } else {
        (
            "turn checkpoints on",
            OnReturn::Change(PolicyChange::Checkpoints(true)),
        )
    };
    let here = in_force.checkpoints_off.is_none();
    let status = match (here, new.enabled) {
        (true, true) => "On",
        (true, false) => "On. New sessions take none.",
        (false, true) if switched_off(in_force) => "Off. New sessions take them.",
        (false, _) => "Off",
    };
    vec![
        Row {
            name: "Status".to_owned(),
            value: status.to_owned(),
            about: checkpoints_about(in_force),
            does: does.to_owned(),
            then,
        },
        Row {
            name: "Kept for".to_owned(),
            value: days(new.keep_days),
            about: vec![
                "Halter deletes a session's checkpoints this long after its last one.".to_owned(),
            ],
            does: "choose how long to keep them".to_owned(),
            then: OnReturn::Open(Sheet::KeepDays),
        },
    ]
}

fn day_rows(current: u32) -> Vec<Row> {
    let mut offered = DAYS_OFFERED.to_vec();
    if !offered.contains(&current) {
        offered.push(current);
        offered.sort_unstable();
    }
    offered
        .into_iter()
        .map(|kept| {
            let then = if kept == current {
                OnReturn::Stay
            } else {
                OnReturn::Change(PolicyChange::CheckpointDays(kept))
            };
            Row {
                name: days(kept),
                value: kept.to_string(),
                about: vec![format!(
                    "Halter deletes a session's checkpoints {} after its last one.",
                    days(kept)
                )],
                does: format!("keep checkpoints for {}", days(kept)),
                then,
            }
        })
        .map(marked_as_current)
        .collect()
}

/// Who answers in a new terminal session. Waiting and asking are the same there.
fn new_sessions_ask(policy: &Policy) -> WhenAsked {
    match policy.when_asked {
        None | Some(WhenAsked::Ask | WhenAsked::Wait) => WhenAsked::Ask,
        Some(other) => other,
    }
}

/// Who answers in the open session, and in new ones where they differ.
fn approvals_now(new: WhenAsked, here: WhenAsked) -> String {
    let now = match here {
        WhenAsked::Ask | WhenAsked::Wait => "Ask me",
        WhenAsked::Refuse => "Refuse the call",
        WhenAsked::Review => "Ask the reviewer model",
        WhenAsked::Allow => "Allow every call",
    };
    if new == here {
        return now.to_owned();
    }
    let later = match new {
        WhenAsked::Ask | WhenAsked::Wait => "ask you",
        WhenAsked::Refuse => "refuse the call",
        WhenAsked::Review => "ask the reviewer model",
        WhenAsked::Allow => "allow every call",
    };
    format!("{now}. New sessions {later}.")
}

fn approval_rows(policy: &Policy, in_force: &InForce) -> Vec<Row> {
    let current = new_sessions_ask(policy);
    let no_sandbox =
        [policy.sandbox, Some(in_force.sandbox)].contains(&Some(SandboxSetting::Outside));
    let refuse = if no_sandbox {
        (
            "A call that needs approval never runs. A command that Halter can't read runs without \
             a question, since your sandbox setting is outside.",
            OnReturn::Open(Sheet::Question(Question::UnreadableRuns)),
        )
    } else {
        (
            "The call never runs. The model gets the reason and can try something else.",
            OnReturn::Change(PolicyChange::WhenAsked(WhenAsked::Refuse)),
        )
    };
    let row = |who: WhenAsked, name: &str, value: &str, about: String, does: &str, then| Row {
        name: name.to_owned(),
        value: value.to_owned(),
        about: vec![about],
        does: does.to_owned(),
        then: if who == current { OnReturn::Stay } else { then },
    };
    let mut rows = vec![
        row(
            WhenAsked::Ask,
            "Ask me",
            "ask",
            "Halter asks you before the call runs. A headless run stops there and waits for your \
             answer."
                .to_owned(),
            "ask me",
            OnReturn::Change(PolicyChange::WhenAsked(WhenAsked::Ask)),
        ),
        row(
            WhenAsked::Refuse,
            "Refuse the call",
            "refuse",
            refuse.0.to_owned(),
            "refuse the call",
            refuse.1,
        ),
    ];
    if let Some(review) = &policy.review {
        let profile = review.profile.display();
        rows.push(row(
            WhenAsked::Review,
            "Ask the reviewer model",
            "review",
            format!("The model in {profile} answers. Halter asks you when it can't decide."),
            "let the reviewer model answer",
            OnReturn::Open(Sheet::Question(Question::ReviewerAnswers)),
        ));
    }
    rows.into_iter().map(marked_as_current).collect()
}

fn appearance_rows(look: Appearance) -> Vec<Row> {
    let row = |name: &str, value: String, about: &str, command| Row {
        name: name.to_owned(),
        value,
        about: vec![about.to_owned()],
        does: format!("choose the {}", name.to_lowercase()),
        then: OnReturn::Open(Sheet::Look(command)),
    };
    let spacing = look
        .spacing
        .map_or("By window height".to_owned(), |spacing| {
            capitalized(spacing_name(spacing))
        });
    vec![
        row(
            "Theme",
            capitalized(look.theme.name()),
            "The colours of the screen.",
            "/theme",
        ),
        row(
            "Spacing",
            spacing,
            "Whether empty rows part the steps.",
            "/spacing",
        ),
        row(
            "View",
            capitalized(look.view.name()),
            "How much of each step the conversation shows.",
            "/view",
        ),
    ]
}

/// The choices that stand after a command such as `/theme`.
fn look_rows(command: &str, look: Appearance) -> Vec<Row> {
    choices(&format!("{command} "), &[])
        .into_iter()
        .filter_map(|choice| {
            let Then::Run(run) = choice.then else {
                return None;
            };
            let holds = run == SlashCommand::Theme(look.theme)
                || run == SlashCommand::View(look.view)
                || look.spacing.map(SlashCommand::Spacing).as_ref() == Some(&run);
            Some(Row {
                name: capitalized(&choice.label),
                value: capitalized(&choice.about),
                about: if holds {
                    Vec::new()
                } else {
                    vec!["It changes at once, and new sessions start with it.".to_owned()]
                },
                does: format!("use {}", choice.label),
                then: if holds {
                    OnReturn::Stay
                } else {
                    OnReturn::Look(run)
                },
            })
        })
        .map(marked_as_current)
        .collect()
}

/// Says on the choice that holds that it does.
fn marked_as_current(mut row: Row) -> Row {
    if matches!(row.then, OnReturn::Stay) {
        row.about.push("This is the current setting.".to_owned());
    }
    row
}

fn days(count: u32) -> String {
    match count {
        1 => "1 day".to_owned(),
        more => format!("{more} days"),
    }
}

/// `words` with a capital first letter.
pub(crate) fn capitalized(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

impl BrokenFile {
    /// What `error` says of the policy, where the user's own file is `own` and `opens_at_line`
    /// says whether their editor can open a file at a line.
    pub(crate) fn new(error: &PolicyError, own: &Path, opens_at_line: bool) -> BrokenFile {
        let problem = match error {
            PolicyError::NotValid { problem, .. } => problem.clone(),
            PolicyError::Unreadable { error, .. } => error.to_string(),
            PolicyError::BadValue { key, problem, .. } => format!("{key}: {problem}"),
            PolicyError::ProjectFileAllows { key, .. } => {
                format!("It may hold only the [rules] table, and it holds {key:?}.")
            }
        };
        BrokenFile {
            is_own: error.path() == own,
            line: error.line(),
            problem: with_unseen_written_out(&problem),
            opens_at_line,
        }
    }

    fn heading(&self) -> String {
        let name = if self.is_own {
            "policy.toml"
        } else {
            "The project's .halter/policy.toml"
        };
        match self.line {
            Some(line) => {
                format!("{name} has an error on line {line}, so Halter can't change your settings.")
            }
            None => format!("{name} can't be used, so Halter can't change your settings."),
        }
    }

    /// What the key that opens the user's own file does.
    fn opens(&self) -> String {
        match self.line {
            Some(line) if self.opens_at_line => format!("open policy.toml at line {line}"),
            _ => "open policy.toml in your editor".to_owned(),
        }
    }
}

fn title(words: &str) -> Line<'static> {
    Line::from(vec![
        Span::raw(" ".repeat(TEXT_START)),
        Span::styled(words.to_owned(), Style::new().add_modifier(Modifier::BOLD)),
    ])
}

/// `words` in as many lines of `room` columns as they take.
fn paragraph(words: &str, room: usize, colour: Color) -> Vec<Line<'static>> {
    wrap(&plain(words), room)
        .into_iter()
        .map(|row| {
            Line::from(vec![
                Span::raw(" ".repeat(TEXT_START)),
                Span::styled(row, Style::new().fg(colour)),
            ])
        })
        .collect()
}

/// A table's row, with its second cell `second` columns after the first, and cut where the
/// window ends.
fn cells(
    [first, value]: [String; 2],
    second: usize,
    room: usize,
    first_colour: Color,
    value_colour: Color,
) -> Line<'static> {
    let second = second.min(room);
    let first = cut(&first, second.saturating_sub(COLUMN_GAP));
    let gap = " ".repeat(second - display_width(&first));
    Line::from(vec![
        Span::raw(" ".repeat(TEXT_START)),
        Span::styled(first, Style::new().fg(first_colour)),
        Span::raw(gap),
        Span::styled(cut(&value, room - second), Style::new().fg(value_colour)),
    ])
}

/// The chosen row, with its mark and a fill to the edge of the window.
fn marked(mut line: Line<'static>, width: usize, theme: &Theme) -> Line<'static> {
    let mark = format!("{}{}", " ".repeat(MARGIN), marks::CHOSEN);
    let gap = " ".repeat(TEXT_START - display_width(&mark));
    line.spans[0] = Span::styled(mark + &gap, Style::new().fg(theme.amber));
    let rest = " ".repeat(width.saturating_sub(line.width()));
    line.push_span(Span::raw(rest));
    line.style(Style::new().bg(theme.chosen_fill))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use halter_core::policy::read_policy;

    use super::*;
    use crate::ui::key_names::MAC;
    use crate::ui::theme::DARK;

    /// What the page knows of a policy file that holds `text`.
    pub(crate) fn file(text: &str) -> PolicyFile {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!(
            "halter-settings-page-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("policy.toml");
        fs::write(&path, text).unwrap();
        let policy = read_policy(
            Some(&path),
            Path::new("/project"),
            Some(Path::new("/home/dev")),
        );
        fs::remove_dir_all(&folder).unwrap();
        PolicyFile {
            policy: policy.map_err(|error| BrokenFile::new(&error, &path, true)),
            leads_to: None,
        }
    }

    /// What a session goes by that nobody set up.
    pub(crate) fn in_force() -> InForce {
        InForce {
            sandbox: SandboxSetting::Os,
            when_asked: WhenAsked::Ask,
            when_asked_is_a_flag: false,
            checkpoints_off: None,
            keep_days: 30,
        }
    }

    const LOOK: Appearance = Appearance {
        theme: ThemeName::Dark,
        spacing: None,
        view: View::Folded,
    };

    fn at(milliseconds: i64) -> Timestamp {
        let opened: Timestamp = "2026-12-23T07:05:00Z".parse().unwrap();
        opened + jiff::SignedDuration::from_millis(milliseconds)
    }

    /// Presses a key long after the page was drawn whole.
    fn press(page: &mut SettingsPage, code: KeyCode) -> Asked {
        page.drawn_at(at(0), true);
        assert!(page.takes_key_at(code, at(500)));
        page.take_key(code, LOOK)
    }

    fn press_all(page: &mut SettingsPage, codes: &[KeyCode]) -> Asked {
        codes.iter().map(|code| press(page, *code)).last().unwrap()
    }

    fn text(page: &SettingsPage) -> String {
        let (lines, _, _) = page.lines(LOOK, 100, &DARK);
        let lines: Vec<String> = lines.iter().map(ToString::to_string).collect();
        lines.join("\n")
    }

    const DOWN: KeyCode = KeyCode::Down;
    const RETURN: KeyCode = KeyCode::Enter;
    const Y: KeyCode = KeyCode::Char('y');

    #[test]
    fn turning_checkpoints_off_needs_a_yes_on_a_second_screen_and_turning_them_on_does_not() {
        let mut page = SettingsPage::new(file(""), in_force());
        assert_eq!(press_all(&mut page, &[RETURN, RETURN]), Asked::Nothing);
        assert!(text(&page).contains("Turn checkpoints off?"));
        assert_eq!(page.escape(), "keep them on");
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        let shown = Box::new(file("").policy.unwrap());
        assert!(
            matches!(press(&mut page, Y), Asked::Change(policy, PolicyChange::Checkpoints(false)) if policy.when_asked == shown.when_asked)
        );

        let mut page = SettingsPage::new(file("[checkpoints]\nenabled = false\n"), in_force());
        assert!(matches!(
            press_all(&mut page, &[RETURN, RETURN]),
            Asked::Change(_, PolicyChange::Checkpoints(true))
        ));
    }

    #[test]
    fn esc_on_the_second_screen_changes_nothing() {
        let mut page = SettingsPage::new(file(""), in_force());
        let asked = press_all(&mut page, &[RETURN, RETURN, KeyCode::Esc]);
        assert_eq!(asked, Asked::Nothing);
        assert!(text(&page).contains("Status"));
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Nothing);
        assert_eq!(page.escape(), "close");
        assert_eq!(press(&mut page, KeyCode::Esc), Asked::Close);
    }

    #[test]
    fn a_yes_counts_once_the_whole_question_was_in_sight_a_moment() {
        let mut page = SettingsPage::new(file(""), in_force());
        press_all(&mut page, &[RETURN, RETURN]);
        assert!(!page.takes_key_at(Y, at(0)));
        page.drawn_at(at(0), false);
        assert!(!page.takes_key_at(Y, at(499)));
        assert!(page.takes_key_at(KeyCode::Esc, at(0)));
        assert!(page.takes_key_at(Y, at(500)));
        assert_eq!(page.take_key(Y, LOOK), Asked::NotInSight);
        page.drawn_at(at(600), true);
        assert!(matches!(page.take_key(Y, LOOK), Asked::Change(..)));
    }

    #[test]
    fn a_list_opens_on_the_choice_that_holds_and_return_there_changes_nothing() {
        let text_of = "when_asked = \"refuse\"\n[checkpoints]\nkeep_days = 45\n";
        let mut page = SettingsPage::new(file(text_of), in_force());
        press_all(&mut page, &[DOWN, RETURN]);
        assert!(text(&page).contains("This is the current setting."));
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert_eq!(page.keys(&MAC, LOOK).len(), 2, "return does nothing here");
        assert!(matches!(
            press_all(&mut page, &[KeyCode::Up, RETURN]),
            Asked::Change(_, PolicyChange::WhenAsked(WhenAsked::Ask))
        ));

        let mut page = SettingsPage::new(file(text_of), in_force());
        press_all(&mut page, &[RETURN, DOWN, RETURN]);
        assert!(text(&page).contains("45 days"));
        assert!(matches!(
            press_all(&mut page, &[DOWN, RETURN]),
            Asked::Change(_, PolicyChange::CheckpointDays(90))
        ));
    }

    #[test]
    fn a_reviewer_model_is_offered_once_the_file_names_one_and_needs_a_yes() {
        let mut page = SettingsPage::new(file(""), in_force());
        press_all(&mut page, &[DOWN, RETURN]);
        assert!(!text(&page).contains("reviewer"));

        let named = file("[review]\nprofile = \"/home/dev/reviewer.toml\"\n");
        let mut page = SettingsPage::new(named, in_force());
        press_all(&mut page, &[DOWN, RETURN, DOWN, DOWN, DOWN, RETURN]);
        assert!(text(&page).contains("the model in /home/dev/reviewer.toml approves or refuses"));
        assert!(text(&page).contains("is sent the script files"));
        assert!(matches!(
            press(&mut page, Y),
            Asked::Change(_, PolicyChange::WhenAsked(WhenAsked::Review))
        ));

        let named = file("[review]\nprofile = \"/home/dev/reviewer.toml\"\nsend_files = false\n");
        let mut page = SettingsPage::new(named, in_force());
        press_all(&mut page, &[DOWN, RETURN, DOWN, DOWN, RETURN]);
        assert!(!text(&page).contains("is sent the script files"));
    }

    #[test]
    fn a_row_says_what_holds_here_and_what_new_sessions_do_where_they_differ() {
        let off = |reason| InForce {
            checkpoints_off: Some(reason),
            ..in_force()
        };
        for (text_of, here, words) in [
            ("", in_force(), "On, kept for 30 days"),
            (
                "[checkpoints]\nkeep_days = 1\n",
                in_force(),
                "On, kept for 30 days. New sessions keep them for 1 day.",
            ),
            (
                "[checkpoints]\nenabled = false\nkeep_days = 1\n",
                in_force(),
                "On, kept for 30 days. New sessions take none.",
            ),
            (
                "",
                off(CheckpointsOff::Flag),
                "Off. New sessions take them.",
            ),
            ("", off(CheckpointsOff::GitMissing), "Off"),
            (
                "[checkpoints]\nenabled = false\n",
                off(CheckpointsOff::Policy),
                "Off",
            ),
            ("when_asked = \"wait\"\n", in_force(), "Ask me"),
            (
                "when_asked = \"refuse\"\n",
                in_force(),
                "Ask me. New sessions refuse the call.",
            ),
            (
                "",
                InForce {
                    when_asked: WhenAsked::Allow,
                    ..in_force()
                },
                "Allow every call. New sessions ask you.",
            ),
        ] {
            let page = SettingsPage::new(file(text_of), here);
            let shown = text(&page);
            let is_there = shown
                .lines()
                .any(|line| line.split_once("   ").is_some() && line.trim_end().ends_with(words));
            assert!(is_there, "{words:?} is not in:\n{shown}");
        }
    }

    #[test]
    fn the_status_of_checkpoints_says_what_new_sessions_do_where_that_differs() {
        for (text_of, reason, words) in [
            ("", CheckpointsOff::Policy, "Off. New sessions take them."),
            ("", CheckpointsOff::GitMissing, "Off"),
            (
                "[checkpoints]\nenabled = false\n",
                CheckpointsOff::Policy,
                "Off",
            ),
        ] {
            let here = InForce {
                checkpoints_off: Some(reason),
                ..in_force()
            };
            let mut page = SettingsPage::new(file(text_of), here);
            press(&mut page, RETURN);
            let shown = text(&page);
            let status = shown.lines().find(|line| line.contains("Status "));
            let status = status.unwrap_or_else(|| panic!("no status in:\n{shown}"));
            assert!(
                status.trim_end().ends_with(&format!("  {words}")),
                "{status:?}"
            );
        }
    }

    #[test]
    fn the_look_that_holds_is_marked_in_each_list_and_return_on_it_changes_nothing() {
        let compact = Appearance {
            spacing: Some(Spacing::Compact),
            view: View::Full,
            ..LOOK
        };
        // Each list opens on the choice that holds, and the one above it can be asked for.
        for (row, above) in [
            (0, SlashCommand::Theme(ThemeName::Auto)),
            (1, SlashCommand::Spacing(Spacing::Roomy)),
            (2, SlashCommand::View(View::Folded)),
        ] {
            let mut page = SettingsPage::new(file(""), in_force());
            let mut press = |code| page.take_key(code, compact);
            for code in [DOWN, DOWN, RETURN] {
                press(code);
            }
            for _ in 0..row {
                press(DOWN);
            }
            press(RETURN);
            assert_eq!(press(RETURN), Asked::Nothing, "{above:?}");
            press(KeyCode::Up);
            assert_eq!(press(RETURN), Asked::Look(above));
        }
    }

    #[test]
    fn a_change_that_a_flag_overrules_is_said_to_wait_for_a_start_without_it() {
        let plain = in_force();
        let flags = InForce {
            when_asked_is_a_flag: true,
            checkpoints_off: Some(CheckpointsOff::Flag),
            ..in_force()
        };
        for (change, flag) in [
            (PolicyChange::WhenAsked(WhenAsked::Ask), "--when-asked,"),
            (PolicyChange::Checkpoints(true), "--no-checkpoints,"),
            (PolicyChange::CheckpointDays(7), "--no-checkpoints,"),
        ] {
            assert!(saved(&change, &plain).ends_with("/new starts one that uses it."));
            let held = saved(&change, &flags);
            assert!(held.contains(flag), "{held}");
            assert!(!held.contains("uses it"), "{held}");
        }
        assert!(saved(&PolicyChange::Search(true), &flags).ends_with("uses it."));
    }

    #[test]
    fn e_opens_the_file_whether_or_not_the_editor_takes_a_line() {
        let mut page = SettingsPage::new(file(""), in_force());
        let asked = press(&mut page, KeyCode::Char('e'));
        assert_eq!(asked, Asked::OpenFile(None));

        let mut broken = file("wrong\n").policy.unwrap_err();
        broken.opens_at_line = false;
        let policy = Err(broken);
        let page = SettingsPage::new(
            PolicyFile {
                policy,
                leads_to: None,
            },
            in_force(),
        );
        assert_eq!(
            page.keys(&MAC, LOOK),
            [KeyHint::new("e", "open policy.toml in your editor")]
        );
    }

    #[test]
    fn a_choice_of_looks_asks_for_the_command_that_sets_it() {
        let mut page = SettingsPage::new(file(""), in_force());
        let asked = press_all(&mut page, &[DOWN, DOWN, RETURN, RETURN, DOWN, RETURN]);
        assert_eq!(asked, Asked::Look(SlashCommand::Theme(ThemeName::Light)));
    }

    #[test]
    fn a_file_with_an_error_shows_only_the_error_and_opens_at_its_line() {
        let mut page = SettingsPage::new(file(""), in_force());
        press(&mut page, RETURN);
        page.file_is(file("[network]\nalowed_hosts = []\n"), None, LOOK);
        let shown = text(&page);
        assert!(
            shown.contains("policy.toml has an error on line 2"),
            "{shown}"
        );
        assert!(shown.contains("unknown field `alowed_hosts`"), "{shown}");
        assert!(!shown.contains("Checkpoints"), "{shown}");
        assert_eq!(page.escape(), "close");
        assert_eq!(
            page.keys(&MAC, LOOK),
            [KeyHint::new("e", "open policy.toml at line 2")]
        );
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        let asked = press(&mut page, KeyCode::Char('e'));
        assert_eq!(asked, Asked::OpenFile(Some(2)));

        let why = "Your editor could not start.";
        page.file_is(page.file.clone(), Some(why.to_owned()), LOOK);
        assert!(text(&page).contains(why));
    }

    #[test]
    fn an_error_shows_the_characters_that_would_turn_its_text_around() {
        let page = SettingsPage::new(file("\"a\u{202e}b\" = 1\n"), in_force());
        let shown = text(&page);
        assert!(shown.contains("unknown field"), "{shown}");
        assert!(!shown.contains('\u{202e}'), "{shown}");
    }

    #[test]
    fn the_projects_own_file_is_never_opened_from_the_page() {
        let mut broken = file("wrong\n").policy.unwrap_err();
        broken.is_own = false;
        let policy = Err(broken);
        let mut page = SettingsPage::new(
            PolicyFile {
                policy,
                leads_to: None,
            },
            in_force(),
        );
        assert!(text(&page).contains("The project's .halter/policy.toml has an error on line 1"));
        assert_eq!(page.keys(&MAC, LOOK), []);
        assert_eq!(press(&mut page, KeyCode::Char('e')), Asked::Nothing);
    }

    #[test]
    fn after_a_change_the_same_row_is_still_chosen() {
        let days = |kept: u32| file(&format!("[checkpoints]\nkeep_days = {kept}\n"));
        let mut page = SettingsPage::new(days(45), in_force());
        let asked = press_all(&mut page, &[RETURN, DOWN, RETURN, DOWN, DOWN, RETURN]);
        assert!(matches!(
            asked,
            Asked::Change(_, PolicyChange::CheckpointDays(365))
        ));
        page.file_is(days(365), None, LOOK);
        assert_eq!(press(&mut page, RETURN), Asked::Nothing);
        assert!(text(&page).contains("This is the current setting."));

        // The row the user was on is gone, so the last one is chosen.
        let review = file("[review]\nprofile = \"/home/dev/reviewer.toml\"\n");
        let mut page = SettingsPage::new(review, in_force());
        press_all(&mut page, &[DOWN, RETURN, DOWN, DOWN]);
        page.file_is(file(""), None, LOOK);
        assert!(text(&page).contains("The call never runs."));
    }

    #[test]
    fn refusing_calls_needs_a_yes_where_it_lets_unreadable_commands_run() {
        let outside = InForce {
            sandbox: SandboxSetting::Outside,
            ..in_force()
        };
        for (policy, here) in [
            ("sandbox = \"outside\"\n", in_force()),
            ("sandbox = \"os\"\n", outside),
        ] {
            let mut page = SettingsPage::new(file(policy), here);
            assert_eq!(
                press_all(&mut page, &[DOWN, RETURN, DOWN, RETURN]),
                Asked::Nothing
            );
            assert!(text(&page).contains("new sessions run it without asking"));
            assert_eq!(page.escape(), "keep it as it is");
            assert!(matches!(
                press(&mut page, Y),
                Asked::Change(_, PolicyChange::WhenAsked(WhenAsked::Refuse))
            ));
        }
    }

    #[test]
    fn what_a_change_came_to_is_said_until_the_user_moves_on() {
        let mut page = SettingsPage::new(file(""), in_force());
        page.file_is(
            file(""),
            Some(saved(&PolicyChange::Checkpoints(true), &in_force())),
            LOOK,
        );
        let (lines, in_sight, _) = page.lines(LOOK, 40, &DARK);
        let seen: String = lines[in_sight].iter().map(ToString::to_string).collect();
        assert!(seen.contains("Saved to policy.toml."), "{seen}");
        press(&mut page, KeyCode::Up);
        assert!(!text(&page).contains("Saved to policy.toml."));
    }
}
