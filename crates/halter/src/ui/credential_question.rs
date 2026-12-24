//! The question that comes before a session: whether commands may read the project's files that
//! usually hold credentials.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::credential_files::{CredentialFiles, MOST_ENTRIES_SEARCHED};
use halter_core::policy::{ChangeOutcome, Policy, PolicyChange};
use halter_core::sandbox_setting::SandboxSetting;
use halter_core::unseen_characters::with_unseen_written_out;
use jiff::Timestamp;
use ratatui::Frame;
use ratatui::crossterm::event::{
    self, Event as TerminalEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::credential_warning::readable_files;
use crate::policy_settings::PolicySettings;
use crate::sandbox_choice::{SandboxChoice, sandbox_setting};
use crate::ui::driver::{FRAME, wait_for_the_terminal};
use crate::ui::gate_question::{SETTLE, settled};
use crate::ui::item_lines::{MARGIN, display_width, wrap};
use crate::ui::key_hints::{KeyHint, one_to_a_row, side_by_side};
use crate::ui::session_picker::Look;
use crate::ui::step_lines::cut_front;
use crate::ui::terminal::Screen;
use crate::ui::theme::Theme;

/// What the screen asks.
const TITLE: &str = "Hide files with credentials from commands?";

/// Why it asks, and what hiding a file takes away.
const WHY: &str = "Text in a file, a picture or a web page can trick the model into copying these \
    values into your code. No command can read a hidden file, so an app that needs one won't start \
    inside Halter. To give a command one credential, start Halter with --grant and its name.";

/// What hiding a file that Git tracks doesn't do, and what it breaks.
const TRACKED: &str = "Git keeps its own copy of a file it tracks. Commands can still read that \
    copy, and git add -A and git commit -a can fail while the file is hidden.";

/// What to do when there are more files than `y` can hide.
const TOO_MANY: &str = "These are too many to hide one by one. Press e and add the folders they are \
    in to the project's hidden list.";

/// Where the answer goes and when the question comes back.
const SAVED: &str = "Your answer is saved in policy.toml. Halter asks again only when a new file \
    like these appears.";

/// The most files that have a row of their own.
const MOST_ROWS: usize = 8;

/// The most paths that a policy can hide with an answer here. Linux's sandbox takes 9,000 arguments,
/// and a hidden file can cost it 6.
const MOST_HIDDEN: usize = 500;

/// The columns between a file's name and what stands about it.
const GAP: usize = 3;

/// The fewest columns a window needs for whole sentences about each file.
const ROOMY_WIDTH: usize = 70;

/// The fewest rows a window needs for each key to have one of its own.
const ROOMY_HEIGHT: usize = 12;

/// The question, and the files it is about.
#[derive(Debug)]
pub(crate) struct CredentialQuestion {
    /// What the search found in the workspace.
    found: CredentialFiles,
    /// The project's folder, with its links followed.
    workspace: PathBuf,
    /// The user's policy file, where the answer goes.
    settings: PolicySettings,
    /// The sandbox that Halter was started with, if it was named.
    sandbox: Option<SandboxChoice>,
    /// The policy that the files below were picked by.
    policy: Policy,
    /// The files that commands can read and that the user has not answered for. At least one
    /// can be hidden.
    files: Vec<AskedFile>,
    /// What went wrong with the last answer.
    failure: Option<String>,
    /// When the question came into sight, or none until it is drawn after a change.
    shown_at: Option<Timestamp>,
}

/// A file the question is about.
#[derive(Debug, PartialEq, Eq)]
struct AskedFile {
    /// Its path relative to the workspace.
    name: String,
    /// Whether it is a link, which no policy can hide.
    is_link: bool,
}

/// What a key asks for.
#[derive(Debug, PartialEq, Eq)]
enum Asked {
    Hide,
    LeaveReadable,
    OpenPolicy,
    NotNow,
    Quit,
}

/// How the question ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answered {
    /// The session can start, under what the policy file says now.
    GoOn,
    /// The user left Halter.
    Quit,
}

impl CredentialQuestion {
    /// The question about what the search `found` in `workspace`, for a session under `policy` with
    /// `sandbox` as its flag. None when there is no file to hide that the user has not answered
    /// for, and when no sandbox of Halter's own could hide one.
    pub(crate) fn new(
        found: CredentialFiles,
        workspace: PathBuf,
        settings: PolicySettings,
        sandbox: Option<SandboxChoice>,
        policy: Policy,
    ) -> Option<CredentialQuestion> {
        let mut question = CredentialQuestion {
            found,
            workspace,
            settings,
            sandbox,
            policy: Policy::default(),
            files: Vec::new(),
            failure: None,
            shown_at: None,
        };
        question.is_open_under(policy).then_some(question)
    }

    /// Takes `policy` as the one the file holds now, and says whether a file that can be hidden
    /// still waits for an answer.
    fn is_open_under(&mut self, policy: Policy) -> bool {
        match sandbox_setting(self.sandbox, &policy) {
            Ok(SandboxSetting::Os) => {}
            // The session says itself why it can't start.
            Ok(SandboxSetting::Outside) | Err(_) => return false,
        }
        let (os, home) = (SandboxSetting::Os, self.settings.home());
        let readable = readable_files(&self.found, &self.workspace, &policy, os, home);
        let asked = readable.into_iter().map(|name| AskedFile {
            is_link: fs::symlink_metadata(self.workspace.join(name))
                .is_ok_and(|file| file.is_symlink()),
            name: name.to_owned(),
        });
        self.files = asked.collect();
        self.policy = policy;
        self.files.iter().any(|file| !file.is_link)
    }

    /// How many files `y` hides, or none when they are too many.
    fn hides(&self) -> Option<usize> {
        let count = self.files.iter().filter(|file| !file.is_link).count();
        (self.policy.hidden.len() + count <= MOST_HIDDEN).then_some(count)
    }

    /// Shows the question until the user answers it or leaves, or `stop` is set. `edit` opens a
    /// file in the user's editor on this screen and says what went wrong, if anything. An answer
    /// that can't be saved is no answer: the screen says why and asks again. Fails when the
    /// terminal does.
    pub(crate) fn run(
        &mut self,
        screen: &mut Screen,
        look: &Look,
        clock: &impl Clock,
        mut edit: impl FnMut(&mut Screen, &Path) -> io::Result<Option<String>>,
        stop: &AtomicBool,
    ) -> io::Result<Answered> {
        let mut changed = true;
        while !stop.load(Ordering::Relaxed) {
            if changed {
                screen.draw(|frame| self.draw(frame, look))?;
                self.shown_at.get_or_insert_with(|| clock.now());
                changed = false;
            }
            wait_for_the_terminal(io::stdin().as_fd(), FRAME)?;
            while event::poll(Duration::ZERO)? {
                changed = true;
                if let TerminalEvent::Key(key) = event::read()?
                    && let Some(asked) = self.take_key(key, clock.now())
                    && let Some(ended) =
                        self.follow(&asked, clock, |file| edit(&mut *screen, file))?
                {
                    return Ok(ended);
                }
            }
        }
        Ok(Answered::Quit)
    }

    /// What a key that came at `now` asks for. A key typed ahead, before the question was in sight
    /// for a moment, answers nothing.
    fn take_key(&self, key: KeyEvent, now: Timestamp) -> Option<Asked> {
        if key.kind != KeyEventKind::Press {
            return None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return matches!(key.code, KeyCode::Char('c' | 'd')).then_some(Asked::Quit);
        }
        if !key.modifiers.is_empty() || !settled(self.shown_at, SETTLE, now) {
            return None;
        }
        match key.code {
            KeyCode::Char('y') => self.hides().map(|_| Asked::Hide),
            KeyCode::Char('n') => Some(Asked::LeaveReadable),
            KeyCode::Char('e') => Some(Asked::OpenPolicy),
            KeyCode::Esc => Some(Asked::NotNow),
            _ => None,
        }
    }

    /// Does what a key asked for, and says how the question ended, or none when it stays.
    fn follow(
        &mut self,
        asked: &Asked,
        clock: &impl Clock,
        edit: impl FnOnce(&Path) -> io::Result<Option<String>>,
    ) -> io::Result<Option<Answered>> {
        let names = |wanted: fn(&AskedFile) -> bool| {
            let wanted = self.files.iter().filter(|file| wanted(file));
            wanted.map(|file| file.name.clone()).collect()
        };
        let change = match asked {
            Asked::Hide => PolicyChange::HideFiles {
                files: names(|file| !file.is_link),
            },
            Asked::LeaveReadable => PolicyChange::LeaveReadable {
                files: names(|_| true),
            },
            Asked::OpenPolicy => return self.edit_policy(edit),
            Asked::NotNow => return Ok(Some(Answered::GoOn)),
            Asked::Quit => return Ok(Some(Answered::Quit)),
        };
        self.shown_at = None;
        self.failure = match self.settings.change(&self.policy, &change, clock) {
            Ok(ChangeOutcome::Written(_)) => return Ok(Some(Answered::GoOn)),
            Ok(ChangeOutcome::NotWritten(policy)) => {
                if !self.is_open_under(policy) {
                    return Ok(Some(Answered::GoOn));
                }
                Some(
                    "policy.toml changed since this question was drawn, so nothing was saved. \
                      Answer again for the files that are left."
                        .to_owned(),
                )
            }
            Err(why) => Some(format!("Your answer was not saved: {why}.")),
        };
        Ok(None)
    }

    /// Lets the user change the policy file themselves, and asks again only about what is left.
    fn edit_policy(
        &mut self,
        edit: impl FnOnce(&Path) -> io::Result<Option<String>>,
    ) -> io::Result<Option<Answered>> {
        // An editor can't save a new file into a folder that is not there. One that can't be made
        // is the editor's to report.
        if let Some(folder) = self.settings.file.parent() {
            let _ = DirBuilder::new().recursive(true).mode(0o700).create(folder);
        }
        self.failure = edit(&self.settings.file)?;
        self.shown_at = None;
        match self.settings.read() {
            Ok(policy) => {
                if !self.is_open_under(policy) {
                    return Ok(Some(Answered::GoOn));
                }
            }
            Err(why) => self.failure = Some(format!("policy.toml can't be used: {why}.")),
        }
        Ok(None)
    }

    fn draw(&self, frame: &mut Frame, look: &Look) {
        let area = frame.area();
        let theme = &look.theme;
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        let keys = self.keys(width, height, look);
        // An empty row on top, and one above the keys.
        let room = height.saturating_sub(keys.len() + 2);
        let mut body = shapes()
            .map(|shape| self.body(&shape, width, theme))
            .find(|body| body.len() <= room)
            .unwrap_or_else(|| self.body(&SMALLEST, width, theme));
        body.truncate(room);
        let lines = [Line::default()]
            .into_iter()
            .chain(body)
            .chain([Line::default()])
            .chain(keys);
        let buffer = frame.buffer_mut();
        buffer.set_style(area, Style::new().bg(theme.background).fg(theme.text));
        for (row, line) in (0..area.height).zip(lines) {
            buffer.set_line(0, row, &line, area.width);
        }
        look.glyphs.cells(buffer);
    }

    /// Everything above the keys, laid out as `shape` says.
    fn body(&self, shape: &Shape, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let room = width.saturating_sub(2 * MARGIN).max(1);
        let paragraph = |text: &str, style: Style| {
            wrap(text, room)
                .into_iter()
                .map(move |line| in_the_margin([Span::styled(line, style)]))
        };
        let gap = || vec![Line::default(); shape.gap];
        let quiet = Style::new().fg(theme.quiet);
        let mut lines: Vec<Line> =
            paragraph(TITLE, Style::new().add_modifier(Modifier::BOLD)).collect();
        lines.extend(gap());
        if let Some(failure) = &self.failure {
            lines.extend(paragraph(failure, Style::new().fg(theme.red)));
            lines.extend(gap());
        }
        lines.extend(self.table(shape.files, width, theme));
        if self.found.search_stopped && shape.says_why {
            lines.push(Line::default());
            let stopped = format!(
                "Halter stopped looking after {MOST_ENTRIES_SEARCHED} files and folders, so there \
                 may be more."
            );
            lines.extend(paragraph(&stopped, Style::new().fg(theme.amber)));
        }
        if self.hides().is_none() {
            lines.extend(gap());
            lines.extend(paragraph(TOO_MANY, Style::new().fg(theme.amber)));
        }
        if shape.says_why {
            lines.extend(gap());
            lines.extend(paragraph(WHY, quiet));
            lines.extend(gap());
            lines.extend(paragraph(TRACKED, quiet));
        }
        if shape.says_where_saved {
            lines.extend(gap());
            lines.extend(paragraph(SAVED, quiet));
        }
        // The empty row above the keys is there already.
        lines.extend(gap().into_iter().skip(1));
        lines
    }

    /// The files with what commands can do with each, at most `most` of them.
    fn table(&self, most: usize, width: usize, theme: &Theme) -> Vec<Line<'static>> {
        let (readable, link) = if width >= ROOMY_WIDTH {
            (
                "Commands can read it",
                "This is a link, so it can't be hidden",
            )
        } else {
            ("Readable", "Link, can't be hidden")
        };
        let state = |file: &AskedFile| if file.is_link { link } else { readable };
        let shown = &self.files[..most.min(self.files.len())];
        let widest = |words: &dyn Fn(&AskedFile) -> usize| shown.iter().map(words).max();
        let states = widest(&|file| display_width(state(file))).unwrap_or(0);
        let room = width.saturating_sub(2 * MARGIN + GAP + states).max(1);
        let names = widest(&|file| display_width(&as_shown(file)));
        let names = names.unwrap_or(0).max("File".len()).min(room);
        let row = |name: &str, state: &str, colours: (Color, Color)| {
            let name = cut_front(name, names);
            let gap = " ".repeat(names.saturating_sub(display_width(&name)) + GAP);
            in_the_margin([
                Span::styled(name, Style::new().fg(colours.0)),
                Span::raw(gap),
                Span::styled(state.to_owned(), Style::new().fg(colours.1)),
            ])
        };
        let mut lines = vec![row("File", "Now", (theme.faint, theme.faint))];
        lines.extend(
            shown
                .iter()
                .map(|file| row(&as_shown(file), state(file), (theme.text, theme.amber))),
        );
        let more = match (self.files.len() - shown.len(), self.found.search_stopped) {
            (0, false) => None,
            (0, true) => Some("and maybe more".to_owned()),
            (more, false) => Some(format!("and {more} more")),
            (more, true) => Some(format!("and at least {more} more")),
        };
        if let Some(more) = more {
            lines.push(in_the_margin([Span::styled(
                more,
                Style::new().fg(theme.quiet),
            )]));
        }
        lines
    }

    /// The keys, one to a row with what each does, or side by side in a low window.
    fn keys(&self, width: usize, height: usize, look: &Look) -> Vec<Line<'static>> {
        let room = width.saturating_sub(2 * MARGIN);
        let has_links = self.files.iter().any(|file| file.is_link);
        let hide = self.hides().map(|count| match (count, has_links) {
            (1, false) => "hide it in this project".to_owned(),
            (2, false) => "hide both in this project".to_owned(),
            (count, false) => format!("hide all {count} in this project"),
            (1, true) => "hide the one that isn't a link".to_owned(),
            (count, true) => format!("hide the {count} that aren't links"),
        });
        let short_hide = hide.as_ref().map(|_| KeyHint::new("y", "hide"));
        let leave = match self.files.len() {
            1 => "leave it readable",
            _ => "leave them readable",
        };
        let mut hints: Vec<KeyHint> = hide
            .map(|hide| KeyHint::new("y", hide))
            .into_iter()
            .collect();
        hints.extend([
            KeyHint::new("n", leave),
            KeyHint::new("e", "open policy.toml in your editor and choose yourself"),
            KeyHint::new(look.keys.escape, "ask next time"),
        ]);
        let rows = one_to_a_row(&hints, &look.theme);
        let fits = |row: &Vec<Span>| row.iter().map(Span::width).sum::<usize>() <= room;
        let rows = if height >= ROOMY_HEIGHT && rows.iter().all(fits) {
            rows
        } else {
            let mut short: Vec<KeyHint> = short_hide.into_iter().collect();
            short.extend([
                KeyHint::new("n", "leave readable"),
                KeyHint::new("e", "open policy.toml"),
                KeyHint::new(look.keys.escape, "ask next time"),
            ]);
            if height >= ROOMY_HEIGHT {
                one_to_a_row(&short, &look.theme)
            } else {
                side_by_side(&short, room, &look.theme)
            }
        };
        rows.into_iter().map(in_the_margin).collect()
    }
}

/// How much of the question a window has room for.
struct Shape {
    /// The most files with a row of their own.
    files: usize,
    says_why: bool,
    says_where_saved: bool,
    /// The empty rows between two parts.
    gap: usize,
}

/// The least that still names a file.
const SMALLEST: Shape = Shape {
    files: 1,
    says_why: false,
    says_where_saved: false,
    gap: 1,
};

/// The shapes from the fullest to the smallest. The explanation goes before a file does.
fn shapes() -> impl Iterator<Item = Shape> {
    let full = |gap| Shape {
        files: MOST_ROWS,
        says_why: true,
        says_where_saved: true,
        gap,
    };
    let unsaid = Shape {
        says_where_saved: false,
        ..full(1)
    };
    let files_alone = (1..=MOST_ROWS)
        .rev()
        .map(|files| Shape { files, ..SMALLEST });
    [full(2), full(1), unsaid].into_iter().chain(files_alone)
}

/// A file's name with every character that hides or moves text written out.
fn as_shown(file: &AskedFile) -> String {
    with_unseen_written_out(&file.name).replace('\n', "\\n")
}

fn in_the_margin(spans: impl IntoIterator<Item = Span<'static>>) -> Line<'static> {
    let mut line = Line::raw(" ".repeat(MARGIN));
    line.extend(spans);
    line
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use halter_core::clock::SystemClock;
    use jiff::tz::TimeZone;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use super::*;
    use crate::ui::glyphs::Glyphs;
    use crate::ui::key_names::MAC;
    use crate::ui::screen_fixture::{assert_fixture, text};
    use crate::ui::theme::DARK;

    /// A home folder with a project in it, removed at the end of the test.
    struct Scratch {
        home: PathBuf,
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A folder that stays in the temporary folder harms nothing.
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let home =
                std::env::temp_dir().join(format!("halter-question-{name}-{}", std::process::id()));
            fs::create_dir_all(home.join("shop")).expect("the temporary folder is writable");
            let home = home.canonicalize().expect("the folder was just made");
            Scratch { home }
        }

        fn policy_file(&self) -> PathBuf {
            self.home.join(".halter/policy.toml")
        }

        fn write_policy(&self, text: &str) {
            fs::create_dir_all(self.home.join(".halter")).expect("the home folder is writable");
            fs::write(self.policy_file(), text).expect("the home folder is writable");
        }

        fn policy(&self) -> String {
            fs::read_to_string(self.policy_file()).unwrap_or_default()
        }

        fn link(&self, name: &str) {
            symlink("elsewhere", self.home.join("shop").join(name)).expect("the name is free");
        }

        fn question(&self, files: &[&str]) -> Option<CredentialQuestion> {
            self.question_about(CredentialFiles {
                found: files.iter().map(|file| (*file).to_owned()).collect(),
                search_stopped: false,
            })
        }

        fn question_about(&self, found: CredentialFiles) -> Option<CredentialQuestion> {
            let shop = self.home.join("shop");
            let settings = PolicySettings::at(&self.policy_file(), &shop, &self.home);
            let policy = settings.read().expect("the policy is written right");
            CredentialQuestion::new(found, shop, settings, None, policy)
        }
    }

    fn drawn(question: &CredentialQuestion, width: u16, height: u16) -> Buffer {
        let look = Look {
            theme: DARK,
            glyphs: Glyphs::Unicode,
            keys: MAC,
            time_zone: TimeZone::UTC,
        };
        let mut terminal =
            Terminal::new(TestBackend::new(width, height)).expect("a test backend never fails");
        terminal
            .draw(|frame| question.draw(frame, &look))
            .expect("a test backend never fails");
        terminal.backend().buffer().clone()
    }

    /// Follows `asked` with an editor that must not open.
    fn follow(question: &mut CredentialQuestion, asked: &Asked) -> Option<Answered> {
        question
            .follow(asked, &SystemClock, |_| panic!("no editor was asked for"))
            .expect("no terminal is used")
    }

    fn names(question: &CredentialQuestion) -> Vec<&str> {
        let files = question.files.iter();
        files.map(|file| file.name.as_str()).collect()
    }

    #[test]
    fn the_question_names_the_files_and_what_each_key_does() {
        let scratch = Scratch::new("drawn");
        let question = scratch.question(&[".env", ".env.local", "deploy/server.pem"]);
        let question = question.unwrap();
        for (width, height) in [(100, 30), (80, 24), (40, 12)] {
            assert_fixture(
                &format!("credential-question-{width}"),
                &drawn(&question, width, height),
            );
        }
    }

    #[test]
    fn a_link_says_that_it_can_not_be_hidden_and_a_stopped_search_says_so() {
        let scratch = Scratch::new("links");
        scratch.link("b.env.pem");
        let mut found: Vec<String> = (0..11).map(|at| format!("services/{at}/.env")).collect();
        found.insert(0, "b.env.pem".to_owned());
        found[1] = "a\u{1b}[2J\n.pem".to_owned();
        let question = scratch.question_about(CredentialFiles {
            found,
            search_stopped: true,
        });
        let question = question.unwrap();
        for (width, height) in [(100, 30), (40, 12)] {
            assert_fixture(
                &format!("credential-question-links-{width}"),
                &drawn(&question, width, height),
            );
        }
    }

    #[test]
    fn no_key_is_cut_off_in_a_window_of_any_size() {
        let scratch = Scratch::new("sizes");
        let files: Vec<String> = (0..20).map(|at| format!("{at}/.env")).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let mut question = scratch.question(&files).unwrap();
        question.failure = Some("Your answer was not saved: the disk is full.".to_owned());
        for height in 6..40 {
            for width in [40, 60, 80, 120] {
                let text = text(&drawn(&question, width, height));
                let words = ["hide", "leave", "open policy.toml", "ask next time"];
                for (key, does) in ["y", "n", "e", "esc"].into_iter().zip(words) {
                    let has_it = (1..6).any(|gap| {
                        let gap = " ".repeat(gap);
                        text.contains(&format!(" {key}{gap}{does}"))
                    });
                    assert!(has_it, "{key:?} at {width}x{height}:\n{text}");
                }
                assert!(height < 12 || text.contains("not saved"), "{text}");
                assert!(height < 16 || text.contains("0/.env"), "{text}");
            }
        }
    }

    #[test]
    fn a_long_name_and_the_keys_use_the_window_up_to_its_margins() {
        let scratch = Scratch::new("margins");
        let long = format!("{}/.env", "deep/".repeat(40));
        let question = scratch.question(&[&long]).unwrap();
        for width in 40..100 {
            let text = text(&drawn(&question, width, 40));
            let widest = |row: &&str| row.trim_end().chars().count();
            let limit = usize::from(width) - MARGIN;
            let too_long = text.lines().find(|row| widest(row) > limit);
            assert_eq!(too_long, None, "at {width}");
            let name = text.lines().find(|row| row.contains("deep/")).unwrap();
            assert_eq!(widest(&name), limit, "at {width}:\n{text}");
        }
    }

    #[test]
    fn one_file_is_not_spoken_of_as_several() {
        let scratch = Scratch::new("one");
        let question = scratch.question(&[".env"]).unwrap();
        let text = text(&drawn(&question, 100, 30));
        assert!(text.contains("leave it readable"), "{text}");
    }

    #[test]
    fn a_lower_window_loses_first_where_the_answer_goes_then_why_then_file_by_file() {
        let scratch = Scratch::new("lower");
        let files: Vec<String> = (0..MOST_ROWS).map(|at| format!("{at}/.env")).collect();
        let files: Vec<&str> = files.iter().map(String::as_str).collect();
        let question = scratch.question(&files).unwrap();
        let mut seen: Vec<(bool, bool, usize)> = (12..50)
            .rev()
            .map(|height| {
                let text = text(&drawn(&question, 100, height));
                (
                    text.contains("Your answer is saved"),
                    text.contains("Text in a file"),
                    text.matches("/.env").count(),
                )
            })
            .collect();
        seen.dedup();
        let all = MOST_ROWS;
        // The row that counts the others takes the place of one more file at first.
        assert_eq!(
            seen[..5],
            [
                (true, true, all),
                (false, true, all),
                (false, false, all),
                (false, false, all - 2),
                (false, false, all - 3),
            ]
        );
    }

    #[test]
    fn the_first_key_hides_the_files_in_this_project_for_good() {
        let scratch = Scratch::new("hide");
        scratch.write_policy("# mine\n");
        scratch.link("a.pem");
        let files = [".env", "a.pem", "web/.env"];
        let mut question = scratch.question(&files).unwrap();

        assert_eq!(follow(&mut question, &Asked::Hide), Some(Answered::GoOn));

        assert_eq!(
            scratch.policy(),
            "# mine\n\n[[project]]\npath = \"~/shop\"\nhidden = [\".env\", \"web/.env\"]\n"
        );
        // The link is left, and it can't be hidden, so there is nothing to ask.
        assert!(scratch.question(&files).is_none());
        let with_a_new_one = scratch.question(&[".env", "new.key"]).unwrap();
        assert_eq!(names(&with_a_new_one), ["new.key"]);
    }

    #[test]
    fn files_that_halter_hides_itself_bring_no_question() {
        let scratch = Scratch::new("built-in");
        let keys = scratch.home.join(".ssh");
        let settings = PolicySettings::at(&scratch.policy_file(), &keys, &scratch.home);
        let found = CredentialFiles {
            found: vec!["shop.pem".to_owned()],
            search_stopped: false,
        };
        let question = CredentialQuestion::new(found, keys, settings, None, Policy::default());
        assert!(question.is_none());
    }

    #[test]
    fn files_left_readable_are_not_asked_about_again() {
        let scratch = Scratch::new("leave");
        scratch.link("a.pem");
        let files = [".env", "a.pem"];
        let mut question = scratch.question(&files).unwrap();

        assert_eq!(
            follow(&mut question, &Asked::LeaveReadable),
            Some(Answered::GoOn)
        );

        assert_eq!(
            scratch.policy(),
            "[[project]]\npath = \"~/shop\"\nleft_readable = [\".env\", \"a.pem\"]\n"
        );
        assert!(scratch.question(&files).is_none());
    }

    #[test]
    fn more_files_than_the_sandbox_takes_can_not_be_hidden_one_by_one() {
        let scratch = Scratch::new("many");
        let files: Vec<String> = (0..500).map(|at| format!("certs/{at}.pem")).collect();
        let mut names: Vec<&str> = files.iter().map(String::as_str).collect();
        let asked = |question: &mut CredentialQuestion| {
            question.shown_at = Some(at("2027-01-10T09:00:00Z"));
            let later = at("2027-01-10T09:00:01Z");
            question.take_key(KeyEvent::from(KeyCode::Char('y')), later)
        };
        let mut all = scratch.question(&names).unwrap();
        assert_eq!(asked(&mut all), Some(Asked::Hide));

        names.push("one-more.pem");
        let mut one_more = scratch.question(&names).unwrap();
        assert_eq!(asked(&mut one_more), None);
        assert_fixture("credential-question-many", &drawn(&one_more, 100, 40));

        // What is hidden already counts too.
        scratch.write_policy("[files]\nhidden = [\"~/notes\"]\n");
        let mut with_another = scratch.question(&names[..500]).unwrap();
        assert_eq!(asked(&mut with_another), None);
    }

    #[test]
    fn a_policy_that_turns_the_sandbox_off_ends_the_question() {
        let scratch = Scratch::new("outside");
        let mut question = scratch.question(&[".env"]).unwrap();

        let ended = question.follow(&Asked::OpenPolicy, &SystemClock, |file| {
            fs::write(file, "sandbox = \"outside\"\n").unwrap();
            Ok(None)
        });

        assert_eq!(ended.unwrap(), Some(Answered::GoOn));
        assert!(scratch.question(&[".env"]).is_none());
        question.sandbox = Some(SandboxChoice::Os);
        let policy = question.settings.read().unwrap();
        assert!(question.is_open_under(policy), "the flag wins");
    }

    #[test]
    fn leaving_the_question_writes_nothing() {
        let scratch = Scratch::new("later");
        let mut question = scratch.question(&[".env"]).unwrap();
        assert_eq!(follow(&mut question, &Asked::NotNow), Some(Answered::GoOn));
        assert_eq!(follow(&mut question, &Asked::Quit), Some(Answered::Quit));
        assert!(!scratch.policy_file().exists());
        assert!(scratch.question(&[".env"]).is_some());
    }

    #[test]
    fn an_answer_that_can_not_be_saved_is_asked_for_again() {
        let scratch = Scratch::new("refused");
        let mut question = scratch.question(&[".env"]).unwrap();
        // The table on one line has no place for the list.
        scratch.write_policy("project = [{ path = \"~/shop\" }]\n");
        question.shown_at = Some(at("2027-01-10T09:00:00Z"));

        assert_eq!(follow(&mut question, &Asked::Hide), None);

        let failure = question.failure.clone().unwrap();
        assert!(
            failure.starts_with("Your answer was not saved: "),
            "{failure}"
        );
        assert_eq!(question.shown_at, None);
        assert_eq!(names(&question), [".env"]);
        assert_eq!(scratch.policy(), "project = [{ path = \"~/shop\" }]\n");
    }

    #[test]
    fn an_answer_given_elsewhere_meanwhile_counts() {
        let scratch = Scratch::new("meanwhile");
        let mut both = scratch.question(&[".env", "a.pem"]).unwrap();
        let mut one = scratch.question(&[".env"]).unwrap();
        scratch.write_policy("[[project]]\npath = \"~/shop\"\nhidden = [\".env\"]\n");

        assert_eq!(follow(&mut one, &Asked::Hide), Some(Answered::GoOn));
        assert_eq!(follow(&mut both, &Asked::Hide), None);

        let failure = both.failure.clone().unwrap();
        assert!(failure.contains("changed since"), "{failure}");
        assert_eq!(names(&both), ["a.pem"]);
        assert_eq!(follow(&mut both, &Asked::Hide), Some(Answered::GoOn));
        assert!(scratch.policy().contains("[\".env\", \"a.pem\"]"));
    }

    #[test]
    fn the_editor_opens_the_policy_file_and_what_it_leaves_open_is_asked_again() {
        let scratch = Scratch::new("editor");
        let mut question = scratch.question(&[".env", "a.pem"]).unwrap();
        let mut edited = |text: &str, said: Option<&str>| {
            question.shown_at = Some(at("2027-01-10T09:00:00Z"));
            let ended = question
                .follow(&Asked::OpenPolicy, &SystemClock, |file| {
                    assert_eq!(file, scratch.policy_file());
                    // The folder is there by now.
                    fs::write(file, text).unwrap();
                    Ok(said.map(str::to_owned))
                })
                .unwrap();
            assert_eq!(question.shown_at, None);
            let names = question.files.iter().map(|file| file.name.clone());
            (ended, question.failure.clone(), names.collect::<Vec<_>>())
        };

        let (ended, failure, _) = edited("", Some("Your editor could not start."));
        assert_eq!(ended, None);
        assert_eq!(failure.unwrap(), "Your editor could not start.");

        let (ended, failure, _) = edited("wrong = true\n", None);
        assert_eq!(ended, None);
        assert!(failure.unwrap().starts_with("policy.toml can't be used: "));

        let table = "[[project]]\npath = \"~/shop\"\n";
        let (ended, failure, left) = edited(&format!("{table}hidden = [\".env\"]\n"), None);
        assert_eq!((ended, failure), (None, None));
        assert_eq!(left, ["a.pem"]);

        let done = format!("{table}hidden = [\".env\"]\nleft_readable = [\"a.pem\"]\n");
        assert_eq!(edited(&done, None).0, Some(Answered::GoOn));
    }

    #[test]
    fn a_key_counts_once_the_question_was_in_sight_for_a_moment() {
        let scratch = Scratch::new("keys");
        let mut question = scratch.question(&[".env"]).unwrap();
        let key = |code: KeyCode| KeyEvent::from(code);
        let control = |code| KeyEvent::new(KeyCode::Char(code), KeyModifiers::CONTROL);
        let (early, later) = (at("2027-01-10T09:00:00.499Z"), at("2027-01-10T09:00:00.5Z"));
        assert_eq!(question.take_key(key(KeyCode::Char('n')), later), None);
        question.shown_at = Some(at("2027-01-10T09:00:00Z"));

        for (code, asked) in [
            (KeyCode::Char('y'), Asked::Hide),
            (KeyCode::Char('n'), Asked::LeaveReadable),
            (KeyCode::Char('e'), Asked::OpenPolicy),
            (KeyCode::Esc, Asked::NotNow),
        ] {
            assert_eq!(question.take_key(key(code), early), None);
            assert_eq!(question.take_key(key(code), later), Some(asked));
        }
        assert_eq!(question.take_key(control('c'), early), Some(Asked::Quit));
        assert_eq!(question.take_key(control('d'), early), Some(Asked::Quit));
        assert_eq!(question.take_key(control('n'), later), None);
        assert_eq!(question.take_key(key(KeyCode::Enter), later), None);
        let alt = KeyEvent::new(KeyCode::Char('n'), KeyModifiers::ALT);
        assert_eq!(question.take_key(alt, later), None);
        let held =
            KeyEvent::new_with_kind(KeyCode::Char('n'), KeyModifiers::NONE, KeyEventKind::Repeat);
        assert_eq!(question.take_key(held, later), None);
    }

    fn at(time: &str) -> Timestamp {
        time.parse().expect("the time is written right")
    }
}
