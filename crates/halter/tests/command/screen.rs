//! `halter` with no command, on a pseudo-terminal: the screen comes up, takes a prompt, and gives
//! the terminal back on every way out.

use std::collections::BTreeMap;
use std::fs;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::process::{Child, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::checkpoints_off::{off, recorded};
use crate::hooks;
use crate::mcp_review::wait_until;
use crate::mcp_servers::{ALL_TOOLS, TOKEN, TOKEN_NAME, approve, results, set_up, write_script};
use crate::model_server::{ModelServer, text, tool_call};
use crate::notes::{keep, notes_file, propose, user_texts};
use crate::scratch::{Scratch, TITLES_BY_HALTER, finish, last_error_line, output, statuses};
use crate::skills::{LIST, PDF, approve_all, put_pdf};
use crate::web_search::{offered, set_policy};
use halter_core::called_skill::with_skill;
use halter_core::checkpoints::CheckpointsOff;
use halter_core::event::{EndReason, Entry, Line, SessionChange, ToolStatus};
use halter_core::notes::{Note, Writer};
use halter_core::tool_word::ToolWord;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::pty::{Winsize, openpty};
use nix::sys::signal::{Signal, kill};
use nix::sys::termios::{LocalFlags, tcgetattr};
use nix::unistd::Pid;
use serde_json::json;

/// Leaves the alternate screen.
const LEAVE_ALTERNATE_SCREEN: &str = "\u{1b}[?1049l";

/// Enters the alternate screen.
const ENTER_ALTERNATE_SCREEN: &str = "\u{1b}[?1049h";

/// Shows the cursor.
const SHOW_CURSOR: &str = "\u{1b}[?25h";

/// Takes the mouse, so the wheel comes to halter. The other mouse modes come with it.
const TAKE_MOUSE: &str = "\u{1b}[?1000h";

/// Gives the mouse back to the terminal.
const GIVE_MOUSE_BACK: &str = "\u{1b}[?1000l";

/// One turn of the mouse wheel away from the user, as a terminal reports it once the mouse is
/// taken.
const WHEEL_UP: &str = "\u{1b}[<64;10;10M";

/// Asks the terminal to tell keys apart, as Shift with Enter from Enter.
const TELL_KEYS_APART: &str = "\u{1b}[>1u";

/// Undoes the latest request to tell keys apart.
const STOP_TELLING_KEYS_APART: &str = "\u{1b}[<1u";

/// Ctrl+C and Ctrl+D: Halter quits only with an empty message box, where the answer to a question
/// stands when it was typed once too often.
const EMPTY_THE_BOX_AND_QUIT: &str = "\u{3}\u{4}";

/// Clears the whole screen.
pub(crate) const CLEAR_SCREEN: &str = "\u{1b}[2J";

/// Wipes every line of the screen below the top one, then the top one.
const WIPE_SCREEN: &str = "\u{1b}[2;1H\u{1b}[J\u{1b}[1;1H\u{1b}[2K";

/// Begins a frame the terminal shows all at once.
const BEGIN_FRAME: &str = "\u{1b}[?2026h";

/// Ends such a frame.
const END_FRAME: &str = "\u{1b}[?2026l";

/// Asks the terminal to say when its window gains and loses focus.
const REPORT_FOCUS: &str = "\u{1b}[?1004h";

/// Stops the reports of focus.
const STOP_REPORTING_FOCUS: &str = "\u{1b}[?1004l";

/// What a terminal sends when its window loses focus, once asked to report it.
const FOCUS_LOST: &str = "\u{1b}[O";

/// The terminal's bell.
const BELL: &str = "\u{7}";

/// What the terminal shows while the first session is made ready.
const GETTING_READY: &str = "Getting the session ready";

/// Halter's question for the terminal's background colour.
const ASK_BACKGROUND: &str = "\u{1b}]11;?";

/// A dark terminal's answers about its background and its kind.
const DARK_BACKGROUND: &str = "\u{1b}]11;rgb:1414/1818/1b1b\u{1b}\\\u{1b}[?62;22c";

/// A light terminal's answers about its background and its kind.
const LIGHT_BACKGROUND: &str = "\u{1b}]11;rgb:f3f3/f5f5/f2f2\u{7}\u{1b}[?62;22c";

/// The light theme's background, as halter writes it after a text colour.
const LIGHT_THEME_FILL: &str = "48;2;243;245;242m";

/// How many milliseconds to wait between two returns that lead to a choice. Halter takes one
/// only after a second without an early one, counted from the frame it drew after that. The rest
/// is for a slow machine, where that frame comes late.
pub(crate) const RETURN_PAUSE: u16 = 1500;

/// What the test writes to mark the end of halter's output.
const END_MARK: &str = "[end of the test's output]";

/// What halter has written to its terminal so far, read through the terminal's other end.
pub(crate) struct Written {
    screen: File,
    pub(crate) seen: Vec<u8>,
    /// What the terminal answers when halter asks about its background, until it has.
    background: Option<&'static str>,
}

impl Written {
    /// Waits until halter has written `wanted`, or some row of the screen shows it.
    ///
    /// The screen library moves the cursor past the cells that already show the right character,
    /// so words that are whole on the screen can be written in pieces. Words above the screen, or
    /// written once it has closed, are in no row. Words that have gone from the screen since they
    /// were written count too: use `wait_for_a_row` for what it has to show now.
    pub(crate) fn wait_for(&mut self, wanted: &str) {
        self.wait_until(wanted, || false);
    }

    /// Waits as `wait_for` does, or until `done` holds.
    pub(crate) fn wait_until(&mut self, wanted: &str, done: impl Fn() -> bool) {
        let mut last_wrote = Instant::now();
        while !(written_or_shown(&self.seen, wanted) || done()) {
            // What `done` looks at can come true while halter writes nothing.
            if self.read_within(50) {
                last_wrote = Instant::now();
            }
            assert!(
                last_wrote.elapsed() < Duration::from_secs(3),
                "halter did not get to {wanted:?} within 3 seconds: {:?}",
                self.text()
            );
        }
    }

    /// Waits until row `row` of the screen, counted from 1, shows `wanted`. Unlike the written
    /// text, this holds when the screen library skipped cells that already showed the right
    /// character and moved the cursor past them.
    fn wait_for_row(&mut self, row: usize, wanted: &str) {
        self.wait_for_seen(wanted, |seen| shown_row(seen, row).contains(wanted));
    }

    /// Waits until some row of the screen shows `wanted` now. Unlike `wait_for`, this does not
    /// hold for words that were written before and have gone.
    pub(crate) fn wait_for_a_row(&mut self, wanted: &str) {
        self.wait_for_seen(wanted, |seen| shows(seen, wanted));
    }

    /// Waits until some row of the screen shows one of `wanted`.
    pub(crate) fn wait_for_a_row_with_any(&mut self, wanted: &[&str]) {
        let is_there = |seen: &[u8]| wanted.iter().any(|wanted| shows(seen, wanted));
        self.wait_for_seen(&wanted.join(" or "), is_there);
    }

    /// Whether some row of the screen shows `wanted` now.
    pub(crate) fn has_a_row(&self, wanted: &str) -> bool {
        shows(&self.seen, wanted)
    }

    /// Waits until halter has written `wanted` after the first `from` bytes.
    pub(crate) fn wait_for_after(&mut self, wanted: &str, from: usize) {
        self.wait_for_seen(wanted, |seen| {
            String::from_utf8_lossy(&seen[from..]).contains(wanted)
        });
    }

    /// Reads until `done` holds for what halter has written. Fails after 3 seconds with no
    /// output instead of hanging, naming `wanted`.
    fn wait_for_seen(&mut self, wanted: &str, done: impl Fn(&[u8]) -> bool) {
        while !done(&self.seen) {
            assert!(
                self.read_within(3_000),
                "halter did not get to {wanted:?} within 3 seconds: {:?}",
                self.text()
            );
        }
    }

    /// Reads what halter writes next. Says whether it wrote anything within `milliseconds`.
    fn read_within(&mut self, milliseconds: u16) -> bool {
        let mut ready = [PollFd::new(self.screen.as_fd(), PollFlags::POLLIN)];
        if poll(&mut ready, PollTimeout::from(milliseconds)).expect("the terminal can be polled")
            == 0
        {
            return false;
        }
        let mut chunk = [0; 4096];
        let read = self
            .screen
            .read(&mut chunk)
            .expect("the terminal can be read");
        // macOS gives nothing, again and again, once every other end has closed.
        assert_ne!(read, 0, "the terminal has gone: {:?}", self.text());
        self.seen.extend(&chunk[..read]);
        if let Some(answer) = self.background
            && String::from_utf8_lossy(&self.seen).contains(ASK_BACKGROUND)
        {
            self.screen
                .write_all(answer.as_bytes())
                .expect("the terminal takes its answer");
            self.background = None;
        }
        true
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.seen).into_owned()
    }

    /// Reads on a thread of its own until the test's end mark arrives.
    fn read_to_the_end(mut self) -> thread::JoinHandle<Written> {
        thread::spawn(move || {
            self.wait_for(END_MARK);
            self
        })
    }
}

/// Whether `wanted` is in what was `written`, or some row of the screen shows it.
fn written_or_shown(written: &[u8], wanted: &str) -> bool {
    String::from_utf8_lossy(written).contains(wanted) || shows(written, wanted)
}

/// Whether some row of the screen shows `wanted` once all that is `written` has arrived.
fn shows(written: &[u8], wanted: &str) -> bool {
    (1..=STATUS_ROW).any(|row| shown_row(written, row).contains(wanted))
}

/// The part of `text` that a terminal shows: all but a frame whose end has not come yet.
fn without_a_half_frame(text: &str) -> &str {
    match text.rfind(BEGIN_FRAME) {
        Some(begin) if !text[begin..].contains(END_FRAME) => &text[..begin],
        _ => text,
    }
}

/// The text that `written` leaves on row `row` of the screen, counted from 1. Follows cursor
/// moves, carriage returns, new lines and whole-screen clears, and skips every other escape
/// code. Each character takes one cell, which holds for the narrow text the tests look for.
fn shown_row(written: &[u8], row: usize) -> String {
    let text = String::from_utf8_lossy(written);
    let text = without_a_half_frame(&text);
    let mut chars = text.chars().peekable();
    let (mut at_row, mut at_column) = (1, 1);
    let mut cells: Vec<char> = Vec::new();
    while let Some(next) = chars.next() {
        match next {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut code = String::new();
                    while let Some(part) = chars.next_if(|part| !part.is_ascii_alphabetic()) {
                        code.push(part);
                    }
                    let end = chars.next();
                    if end == Some('H') {
                        let mut numbers = code.split(';').map(|n| n.parse().unwrap_or(1));
                        at_row = numbers.next().unwrap_or(1);
                        at_column = numbers.next().unwrap_or(1);
                    } else if end == Some('J') && code == "2" {
                        cells.clear();
                    }
                }
                // Text codes end with BEL or with ESC and a backslash.
                Some(']') => {
                    while let Some(part) = chars.next() {
                        if part == '\u{7}'
                            || (part == '\u{1b}' && chars.next_if_eq(&'\\').is_some())
                        {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => at_column = 1,
            '\n' => at_row += 1,
            shown => {
                if at_row == row {
                    if cells.len() < at_column {
                        cells.resize(at_column, ' ');
                    }
                    cells[at_column - 1] = shown;
                }
                at_column += 1;
            }
        }
    }
    cells.into_iter().collect()
}

/// `halter` running on a pseudo-terminal of 100 by 38.
pub(crate) struct OnTerminal {
    child: Child,
    // The terminal's own end, kept open to read its settings after halter has gone.
    terminal: OwnedFd,
    keyboard: File,
    pub(crate) written: Written,
}

impl OnTerminal {
    pub(crate) fn start(scratch: &Scratch) -> OnTerminal {
        let profile = scratch.path().join("profile.toml");
        OnTerminal::start_with(scratch, &["--profile", profile.to_str().unwrap()])
    }

    /// Starts halter with `flags` and this folder's sessions folder.
    fn start_with(scratch: &Scratch, flags: &[&str]) -> OnTerminal {
        OnTerminal::start_with_env(scratch, flags, &[])
    }

    /// Starts halter with `flags`, this folder's sessions folder and the environment variables
    /// in `env` added.
    pub(crate) fn start_with_env(
        scratch: &Scratch,
        flags: &[&str],
        env: &[(&str, &str)],
    ) -> OnTerminal {
        let sessions = scratch.sessions();
        let mut args = vec!["--session-dir", sessions.to_str().unwrap()];
        args.extend_from_slice(flags);
        OnTerminal::run(scratch, &args, env)
    }

    /// Kills halter and waits until a resume can take its session.
    fn kill(&mut self, scratch: &Scratch) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        // A program that halter was just starting holds the socket of its proxy a moment longer.
        // Only Linux has that socket and this list.
        let temp = scratch.path().join("home/.halter/temp");
        let names: Vec<String> = fs::read_dir(temp)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        let is_held = || {
            let open = fs::read_to_string("/proc/net/unix").unwrap_or_default();
            names.iter().any(|name| open.contains(name))
        };
        wait_until("the proxy's socket is let go", || !is_held());
    }

    /// Runs halter with `args` and the environment variables in `env` added.
    pub(crate) fn run(scratch: &Scratch, args: &[&str], env: &[(&str, &str)]) -> OnTerminal {
        let size = Winsize {
            ws_row: 38,
            ws_col: 100,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let pty = openpty(&size, None).unwrap();
        // Halter must not get a copy of the other end, or closing it would close nothing.
        fcntl(&pty.master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
        let mut command = scratch.halter(args);
        let child = command
            .env("TERM", "xterm-256color")
            // Every colour, as most terminals announce. With the terminal's own colours a blank
            // cell matches an empty one, so the library skips writing it and words come apart.
            .env("COLORTERM", "truecolor")
            // A UTF-8 locale, as terminals set, so the marks are drawn as themselves.
            .env("LANG", "C.UTF-8")
            // Seen as a remote session, so copies go only to the terminal and never reach the
            // clipboard of the machine the tests run on.
            .env("SSH_CONNECTION", "192.0.2.1 50000 192.0.2.2 22")
            .envs(env.iter().copied())
            .stdin(Stdio::from(pty.slave.try_clone().unwrap()))
            .stdout(Stdio::from(pty.slave.try_clone().unwrap()))
            .stderr(Stdio::from(pty.slave.try_clone().unwrap()))
            .spawn()
            .unwrap();
        OnTerminal {
            child,
            terminal: pty.slave,
            keyboard: File::from(pty.master.try_clone().unwrap()),
            written: Written {
                screen: File::from(pty.master),
                seen: Vec::new(),
                background: Some(DARK_BACKGROUND),
            },
        }
    }

    pub(crate) fn pid(&self) -> u32 {
        self.child.id()
    }

    pub(crate) fn press(&mut self, keys: &str) {
        self.keyboard.write_all(keys.as_bytes()).unwrap();
    }

    /// Presses `keys` until `done` holds, since the bar about a cut-off prompt drops the keys
    /// pressed in its first moment. Fails after 6 seconds.
    pub(crate) fn press_until(&mut self, keys: &str, done: impl Fn() -> bool) {
        self.press_every(50, keys, done);
    }

    /// Presses `keys` as `press_until` does, until some row of the screen shows `wanted`.
    pub(crate) fn press_until_a_row(&mut self, keys: &str, wanted: &str) {
        self.press_until_seen(50, keys, |written| written.has_a_row(wanted));
    }

    /// Presses `keys` until some row of the screen shows `wanted`, for a key that counts only once
    /// what is on the screen now was there a second with no early press.
    pub(crate) fn press_slowly_until_a_row(&mut self, keys: &str, wanted: &str) {
        self.reads_until(1_050, |_| false);
        self.press_until_seen(1_500, keys, |written| written.has_a_row(wanted));
    }

    /// Presses `keys` every `pause` milliseconds until `done` holds. Fails after 6 seconds.
    pub(crate) fn press_every(&mut self, pause: u16, keys: &str, done: impl Fn() -> bool) {
        self.press_until_seen(pause, keys, |_| done());
    }

    /// Reads what Halter writes until `done` holds, for `most` milliseconds at most, and returns
    /// whether it does.
    fn reads_until(&mut self, most: u16, done: impl Fn(&Written) -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(most.into());
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            self.written
                .read_within(u16::try_from(left.as_millis()).unwrap() + 1);
            if done(&self.written) {
                return true;
            }
        }
        false
    }

    pub(crate) fn press_until_seen(
        &mut self,
        pause: u16,
        keys: &str,
        done: impl Fn(&Written) -> bool,
    ) {
        for _ in 0..6000 / pause {
            self.press(keys);
            if self.reads_until(pause, &done) {
                return;
            }
        }
        panic!(
            "{keys:?} did nothing within 6 seconds: {:?}",
            self.written.text()
        );
    }

    /// Opens the first session of the list that `/resume` shows, and waits until a row says
    /// `wanted`.
    fn open_the_first(&mut self, wanted: &str) {
        self.press_once_in_sight("\r", wanted);
    }

    /// Presses `keys` on a list or a question, which takes a key once it was in sight a second with
    /// no early press, and waits until a row says `wanted`.
    pub(crate) fn press_once_in_sight(&mut self, keys: &str, wanted: &str) {
        for _ in 0..3 {
            let before = self.written.text().len();
            self.press(keys);
            while self.written.read_within(1050) {
                if self.written.has_a_row(wanted) {
                    return;
                }
                // The key was taken, and another one would go to the session's own screen.
                if self.written.text()[before..].contains(GETTING_READY) {
                    self.written.wait_for_a_row(wanted);
                    return;
                }
            }
        }
        panic!("no row said {wanted:?}: {:?}", self.written.text());
    }

    /// Closes the terminal, as closing its window does, and waits for halter to end.
    pub(crate) fn close_the_window(self) {
        let OnTerminal {
            child,
            terminal,
            keyboard,
            written,
        } = self;
        drop((terminal, keyboard, written));
        finish(child);
    }

    /// Does `last`, which ends halter, and waits for halter to end while what it writes is
    /// read. Then checks the terminal is back in its normal mode, and returns how halter ended
    /// with everything it wrote.
    ///
    /// A terminal holds only a few kilobytes that nobody has read, 4 KiB on Linux and less on
    /// macOS, and a full one makes halter's writes wait. So the reading starts before `last`.
    pub(crate) fn end_with(self, last: Last) -> (Output, String) {
        let OnTerminal {
            child,
            terminal,
            mut keyboard,
            written,
        } = self;
        let reader = written.read_to_the_end();
        match last {
            Last::Signal(signal) => {
                kill(Pid::from_raw(child.id().cast_signed()), signal).unwrap();
            }
            Last::Keys(keys) => keyboard.write_all(keys.as_bytes()).unwrap(),
        }
        let ended = finish(child);
        let settings = tcgetattr(&terminal).unwrap();
        assert!(
            settings
                .local_flags
                .contains(LocalFlags::ICANON | LocalFlags::ECHO),
            "the terminal is still in raw mode"
        );
        // Halter has gone, so everything it wrote is on its way already, and a mark written
        // from the terminal's own end arrives after all of it.
        let mut terminal = File::from(terminal);
        terminal.write_all(END_MARK.as_bytes()).unwrap();
        let written = reader.join().expect("the reader saw the end mark");
        // Open until here, since macOS can drop what nobody has read when the last one closes it.
        drop((terminal, keyboard));
        (ended, written.text().replace(END_MARK, ""))
    }
}

/// What ends halter in a test.
#[derive(Clone, Copy)]
pub(crate) enum Last {
    Signal(Signal),
    Keys(&'static str),
}

/// Checks that the last things halter did to the screen were to give the mouse back, stop
/// telling keys apart, leave the alternate screen and show the cursor.
fn assert_terminal_given_back(written: &str) {
    let entered = written
        .rfind(ENTER_ALTERNATE_SCREEN)
        .expect("the screen was taken over");
    let keys_apart = written
        .rfind(TELL_KEYS_APART)
        .expect("keys were told apart");
    let keys_together = written
        .rfind(STOP_TELLING_KEYS_APART)
        .expect("keys were no longer told apart");
    let mouse_taken = written.rfind(TAKE_MOUSE).expect("the mouse was taken");
    let mouse_back = written
        .rfind(GIVE_MOUSE_BACK)
        .expect("the mouse was given back");
    let left = written
        .rfind(LEAVE_ALTERNATE_SCREEN)
        .expect("the alternate screen was left");
    let shown = written.rfind(SHOW_CURSOR).expect("the cursor was shown");
    let last_frame = written[..left].rfind(END_FRAME).expect("a frame was drawn");
    // Wiped after the last frame, so a terminal that draws the alternate screen on the normal
    // one keeps nothing of it.
    let cleared = written[..left]
        .rfind(WIPE_SCREEN)
        .expect("the screen was wiped");
    assert!(last_frame < cleared, "{written:?}");
    assert!(
        entered < keys_apart
            && entered < mouse_taken
            && mouse_taken < mouse_back
            && keys_apart < keys_together
            && keys_together < left
            && mouse_back < left
            && left < shown,
        "{written:?}"
    );
}

/// What halter wrote after it gave the terminal back, with the escape codes for colours taken
/// out.
fn printed_after_the_screen(written: &str) -> String {
    let shown = written.rfind(SHOW_CURSOR).expect("the cursor was shown");
    let mut out = String::new();
    let mut in_escape = false;
    for character in written[shown + SHOW_CURSOR.len()..].chars() {
        match (in_escape, character) {
            (false, '\u{1b}') => in_escape = true,
            (false, other) => out.push(other),
            (true, 'm') => in_escape = false,
            (true, _) => {}
        }
    }
    out
}

#[test]
fn a_frame_counts_only_once_all_of_it_has_come() {
    let first = format!("{BEGIN_FRAME}\u{1b}[1;1Hold{END_FRAME}");
    let half = format!("{first}{BEGIN_FRAME}\u{1b}[1;1Hnew");
    assert!(shows(half.as_bytes(), "old"));
    let whole = format!("{half}{END_FRAME}");
    assert!(shows(whole.as_bytes(), "new"));
    assert!(shows(format!("{whole}\nafter").as_bytes(), "after"));
}

#[test]
#[should_panic(expected = "the terminal has gone: \"all it wrote\"")]
fn a_wait_ends_when_the_terminal_has_gone() {
    // A pipe ends the way a terminal does on macOS.
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"all it wrote").unwrap();
    drop(writer);
    let mut written = Written {
        screen: File::from(OwnedFd::from(reader)),
        seen: Vec::new(),
        background: None,
    };

    written.wait_for("words that never come");
}

#[test]
fn words_written_in_pieces_are_found_where_the_screen_shows_them_whole() {
    let pieces = b"\x1b[7;5Hnote and\x1b[7;1HThe \x1b[7;10His here";
    assert!(!String::from_utf8_lossy(pieces).contains("The note is here"));
    assert!(written_or_shown(pieces, "The note is here"));
    assert!(!written_or_shown(pieces, "The note and"));

    let gone = b"\x1b[7;1HThe note is here\x1b[2J";
    assert!(written_or_shown(gone, "The note is here"));
    assert!(!shows(gone, "The note is here"));
}

#[test]
fn a_prompt_typed_on_the_screen_runs_and_control_d_quits() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    // With no --profile, the profile comes from Halter's home folder.
    let home = scratch.path().join("home/.halter");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::copy(
        scratch.path().join("profile.toml"),
        home.join("profile.toml"),
    )
    .unwrap();
    let mut halter = OnTerminal::start_with(&scratch, &[]);

    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    let printed = printed_after_the_screen(&written);
    let session = scratch.session_id();
    for wanted in [
        "fix the dates",
        "The dates are fixed.",
        &format!("Session {} ran for ", &session[session.len() - 8..]),
        ", with 1 prompt and 1 turn.",
        &format!("To carry on, run  halter resume {session} \"...\" --session-dir "),
        "halter: session closed",
    ] {
        assert!(printed.contains(wanted), "{wanted:?} in {printed:?}");
    }
    assert!(!printed.contains("with no prompt"), "{printed:?}");
    let lines = scratch.lines();
    assert!(matches!(
        &lines.last().unwrap().entry,
        Entry::PromptEnded {
            end: EndReason::Completed,
            ..
        }
    ));
}

#[test]
fn the_terminal_says_that_the_session_is_made_ready_until_the_screen_opens() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let said = format!("\u{1b}7{GETTING_READY}");
    let wiped = "\u{1b}8\u{1b}[J";
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let before_the_screen = written.split(ASK_BACKGROUND).next().unwrap();
    assert_eq!(before_the_screen, format!("{said}{wiped}"));

    // A start that fails takes the words away too, and then says why.
    let refused = OnTerminal::run(&scratch, &["--profile", "no-such-profile.toml"], &[]);
    let (ended, written) = refused.end_with(Last::Keys(""));
    assert_ne!(ended.status.code(), Some(0));
    assert!(
        written.starts_with(&format!("{said}{wiped}halter: ")),
        "{written:?}"
    );
}

#[test]
fn a_light_terminal_gets_the_light_theme() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.background = Some(LIGHT_BACKGROUND);

    halter.written.wait_for("Type what you want done");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(written.contains(LIGHT_THEME_FILL), "{written:?}");
    // Asked before the mouse is taken, so no mouse report comes between the answers.
    assert!(
        written.find(ASK_BACKGROUND) < written.find(TAKE_MOUSE),
        "{written:?}"
    );
}

#[test]
fn a_prompt_that_ends_while_the_window_is_out_of_focus_rings_the_bell() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");

    halter.press(FOCUS_LOST);
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let reported = written.find(REPORT_FOCUS).expect("focus was reported");
    let bell = written.find(BELL).expect("the bell rang");
    let stopped = written
        .rfind(STOP_REPORTING_FOCUS)
        .expect("focus reports stopped");
    assert!(reported < bell && bell < stopped, "{written:?}");
    assert_eq!(written.matches(BELL).count(), 1, "{written:?}");
}

#[test]
fn a_check_named_on_the_screen_runs_before_the_work_and_when_it_is_done() {
    let server = ModelServer::start(vec![
        tool_call("c1", "shell", &json!({ "command": "touch ready" })),
        text("The file is there."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");

    halter.press("/check test -f ready\r");
    halter.written.wait_for_a_row("│ test -f ready");
    halter.press("make the file\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.written.wait_for_a_row("check passed");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let codes: Vec<Option<i32>> = scratch
        .lines()
        .iter()
        .filter_map(|line| match &line.entry {
            Entry::CheckFinished { exit_code, .. } => Some(*exit_code),
            _ => None,
        })
        .collect();
    assert_eq!(codes, [Some(1), Some(0)]);
}

#[test]
fn a_terminal_with_a_plain_locale_gets_only_ascii() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::start_with_env(
        &scratch,
        &["--profile", profile.to_str().unwrap()],
        &[("LANG", "C")],
    );

    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter.written.wait_for("`-");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(written.is_ascii(), "{written:?}");
    assert!(printed_after_the_screen(&written).contains("The dates are fixed."));
}

#[test]
fn a_signal_ends_halter_while_a_terminal_that_stopped_reading_holds_the_print() {
    // Far more than a terminal holds unread, which is about 16 KiB on Linux and less on macOS.
    let reply = (1..=1_000)
        .map(|line| format!("Line {line} of a reply too long to print."))
        .collect::<Vec<_>>()
        .join("\n");
    let server = ModelServer::start(vec![text(&reply)]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("write a thousand lines\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press("\u{4}");

    // Nothing reads the terminal once the screen is left, so printing the conversation stops
    // part way.
    halter.written.wait_for(LEAVE_ALTERNATE_SCREEN);
    let OnTerminal {
        child, terminal, ..
    } = halter;
    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGTERM).unwrap();
    let ended = finish(child);

    // The session had closed before the signal, so it ends as a closed session does.
    assert_eq!(ended.status.code(), Some(0));
    let settings = tcgetattr(&terminal).unwrap();
    assert!(
        settings
            .local_flags
            .contains(LocalFlags::ICANON | LocalFlags::ECHO),
        "the terminal is still in raw mode"
    );
}

#[test]
fn the_mouse_wheel_scrolls_back_through_a_long_reply() {
    let reply = (1..=60)
        .map(|line| format!("Line {line} of the reply."))
        .collect::<Vec<_>>()
        .join("\n");
    let server = ModelServer::start(vec![text(&reply)]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("write sixty lines\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press(WHEEL_UP);
    halter
        .written
        .wait_for_row(STATUS_ROW, "go to the newest line");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    // The print holds the whole conversation, however little of it fitted on the screen.
    let printed = printed_after_the_screen(&written);
    for wanted in ["Line 1 of the reply.", "Line 60 of the reply."] {
        assert!(printed.contains(wanted), "{wanted:?} in {printed:?}");
    }
}

/// The mark at the end of a prompt on the screen.
pub(crate) const PROMPT_END_MARK: &str = "╰─";

/// Waits until the record says the prompt has ended and the screen has drawn its end.
///
/// The screen redraws only the cells that change, so a reply's words can arrive in pieces, and
/// the record is what says the prompt has ended. But the record says so before the screen has
/// heard of it, and a key that acts on the conversation, such as the pager's or the copy key,
/// acts on what the screen has heard.
pub(crate) fn wait_for_the_prompts_end(halter: &mut OnTerminal, scratch: &Scratch) {
    halter.written.wait_until("the prompt's end", || {
        scratch.record().contains("prompt_ended")
    });
    halter.written.wait_for(PROMPT_END_MARK);
}

/// What the test's pager writes once it has saved what it was shown.
pub(crate) const PAGER_READY: &str = "[the pager has the text]";

/// A pager that saves what it is shown to `shown.txt` in the scratch folder, then waits for one
/// key from the terminal, as a person reading it would.
pub(crate) fn saving_pager(scratch: &Scratch) -> String {
    let shown = scratch.path().join("shown.txt");
    // The pager's standard input is the text, so it reads its key from standard error, which
    // is the terminal, as a pager reads from the terminal.
    format!(
        "cat > '{}'; printf '{PAGER_READY}' >&2; head -c 1 <&2 > /dev/null",
        shown.display()
    )
}

/// Starts halter with a [`saving_pager`].
pub(crate) fn start_with_saving_pager(scratch: &Scratch) -> OnTerminal {
    let profile = scratch.path().join("profile.toml");
    let pager = saving_pager(scratch);
    OnTerminal::start_with_env(
        scratch,
        &["--profile", profile.to_str().unwrap()],
        &[("PAGER", &pager)],
    )
}

#[test]
fn control_t_shows_the_conversation_in_the_pager_and_the_screen_comes_back() {
    let server = ModelServer::start(vec![text("The dates are fixed."), text("Test added.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let before_the_pager = halter.written.seen.len();

    halter.press("\u{14}");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);
    let after_the_pager = halter.written.seen.len();
    // The terminal is back in its normal mode for the pager, so a key reaches it with Enter.
    halter.press("\r");
    halter
        .written
        .wait_for_after(ENTER_ALTERNATE_SCREEN, after_the_pager);
    // The pager left anything on the alternate screen, so it is cleared and drawn again.
    halter.written.wait_for_after(CLEAR_SCREEN, after_the_pager);
    halter.press("add a test\r");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    let shown = std::fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    for wanted in ["fix the dates", "The dates are fixed."] {
        assert!(shown.contains(wanted), "{wanted:?} in {shown:?}");
    }
}

#[test]
fn control_g_writes_the_prompt_in_the_editor_and_return_sends_what_it_left() {
    let server = ModelServer::start(vec![text("The dates and times are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let temporary = scratch.path().join("tmp");
    std::fs::create_dir_all(&temporary).unwrap();
    // The editor checks it was given the text typed so far, then writes the new text.
    let editor =
        "test \"$(cat \"$1\")\" = 'fix the' && printf 'fix the dates\\nand the times\\n' >";
    let mut halter = OnTerminal::start_with_env(
        &scratch,
        &["--profile", profile.to_str().unwrap()],
        &[("VISUAL", editor), ("TMPDIR", temporary.to_str().unwrap())],
    );
    halter.written.wait_for("Type what you want done");
    halter.press("fix the");
    halter.written.wait_for("fix the");
    let before_the_editor = halter.written.seen.len();

    halter.press("\u{7}");
    halter
        .written
        .wait_for_after(ENTER_ALTERNATE_SCREEN, before_the_editor);
    halter
        .written
        .wait_for_after("and the times", before_the_editor);
    halter.press("\r");
    halter.written.wait_until("the prompt's end", || {
        scratch.record().contains("prompt_ended")
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    let prompt = scratch
        .lines()
        .into_iter()
        .find_map(|line| match line.entry {
            Entry::PromptStarted { text, .. } => Some(text),
            _ => None,
        });
    assert_eq!(prompt.as_deref(), Some("fix the dates\nand the times"));
    assert_eq!(
        std::fs::read_dir(&temporary).unwrap().count(),
        0,
        "the editor's file is gone"
    );
}

#[test]
fn a_terminate_signal_while_the_pager_is_open_ends_it_and_gives_the_terminal_back() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let before_the_pager = halter.written.seen.len();
    halter.press("\u{14}");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);

    // The pager waits for a key that never comes, so only Halter can end it.
    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
}

#[test]
fn control_y_sends_the_latest_reply_to_the_clipboard() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press("\u{19}");
    // OSC 52 with "The dates are fixed." in base64.
    halter
        .written
        .wait_for("\u{1b}]52;c;VGhlIGRhdGVzIGFyZSBmaXhlZC4=\u{7}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_copy_on_a_terminal_that_ignores_it_says_nothing_was_copied() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::start_with_env(
        &scratch,
        &["--profile", profile.to_str().unwrap()],
        &[("TERM_PROGRAM", "Apple_Terminal")],
    );
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    halter.press("\u{19}");
    // The status line, at the bottom.
    halter
        .written
        .wait_for_row(STATUS_ROW, "Nothing was copied, because this terminal");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_drag_over_a_reply_sends_the_selection_to_the_clipboard() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    // A press at the top left, a drag to the bottom right and a release: everything shown is
    // selected, the reply with it.
    halter.press("\u{1b}[<0;1;1M\u{1b}[<32;100;38M\u{1b}[<0;100;38m");
    // The selection goes to the clipboard with OSC 52; which text it holds is tested on the
    // screen state, where the cells are known.
    halter.written.wait_for("\u{1b}]52;c;");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_click_on_a_code_blocks_icon_sends_its_code_to_the_clipboard() {
    let server = ModelServer::start(vec![text("Run this:\n```sh\ncargo test\n```")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("how do I test\r");
    wait_for_the_prompts_end(&mut halter, &scratch);

    // A left click on every row in the column of the code block's icon, which in a window 100
    // columns wide is the 93rd: only the block's label row copies anything there.
    let clicks = (1..=38)
        .map(|row| format!("\u{1b}[<0;93;{row}M\u{1b}[<0;93;{row}m"))
        .collect::<Vec<_>>()
        .concat();
    halter.press(&clicks);
    // OSC 52 with "cargo test" in base64.
    halter.written.wait_for("\u{1b}]52;c;Y2FyZ28gdGVzdA==\u{7}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_detail_level_chosen_on_the_settings_page_opens_the_next_session() {
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &json!({"command": "make"})),
        text("It is built."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);

    halter.written.wait_for("Type what you want done");
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Step display");
    // The row is nine below the first one, and the steps are one below the summary.
    halter.press(&format!("{}\r", "\u{1b}[B".repeat(9)));
    halter.written.wait_for_a_row("How it looks");
    halter.press("\u{1b}[B\r");
    // Only the cells that changed are written, so the status line's words come in pieces that
    // differ from one machine to the next. The setting is saved before the screen redraws, so
    // the redraw that follows is the moment to look for the file.
    let ui_toml = scratch.path().join("home/.halter/ui.toml");
    let is_saved = || {
        let kept = std::fs::read_to_string(&ui_toml);
        kept.is_ok_and(|kept| kept == format!("{TITLES_BY_HALTER}view = \"steps\"\n"))
    };
    halter.written.wait_until("ui.toml to be saved", is_saved);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let mut again = OnTerminal::start(&scratch);
    again.written.wait_for("Type what you want done");
    again.press("build it\r");
    again.written.wait_for_a_row("▾ ✗  Ran make");
    let (ended, written) = again.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_title_tells_what_a_command_changed_as_the_snapshots_around_it_show() {
    let makes = json!({"command": "printf 'one\\ntwo\\n' > made.txt"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &makes),
        text("The file is there."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("make a file\r");
    halter.written.wait_for_a_row("Changed made.txt");
    halter.written.wait_for_a_row("+2 −0");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    // The session opened again reads the same from its record.
    let mut again = OnTerminal::start_with(&scratch, &["--resume", &scratch.session_id()]);
    again.written.wait_for_a_row("Changed made.txt");
    again.written.wait_for_a_row("+2 −0");
    // So does the command, once its title is open.
    again.press("\u{f}");
    again.written.wait_for_a_row("changed made.txt +2 −0");
    let (ended, written) = again.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_list_that_the_prompt_names_is_shown_at_the_end_with_what_was_ticked() {
    let tick = "sed 's/\\[ \\] Write/[x] Write/' todo.md > new && mv new todo.md";
    let ticks = json!({"command": tick});
    let title = r#"{"new_part_from": 1, "title": "Write it", "line": ""}"#;
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &ticks),
        text("It is written."),
        text(title),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let list = scratch.workspace().join("todo.md");
    std::fs::write(list, "- [x] Plan it\n- [ ] Write it\n- [ ] Ship it\n").unwrap();
    std::fs::remove_file(scratch.path().join("home/.halter/ui.toml")).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("work through todo.md\r");
    halter.written.wait_for_a_row("[x] Write it");
    halter
        .written
        .wait_for_a_row("no test run after the last change");
    halter.written.wait_for_a_row("[ ] Ship it");
    halter.written.wait_for_a_row("▪  Write it");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    // The model that writes the titles gets the open items, and the one that works does not.
    let asked = server.finish();
    let asked = asked.iter().map(|request| request.body.to_string());
    let asked = asked.map(|body| {
        ["the list in todo.md", "- Write it", "- Plan it"].map(|words| body.contains(words))
    });
    let of_the_work = [false; 3];
    assert_eq!(
        asked.collect::<Vec<_>>(),
        [of_the_work, of_the_work, [true, true, false]]
    );
}

#[test]
fn the_model_writes_the_title_of_a_part_in_a_request_of_its_own() {
    let touches = json!({"command": "touch made.txt"});
    let title = r#"{"new_part_from": 1, "title": "Start the list", "line": "It is empty."}"#;
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &touches),
        text("The file is there."),
        text(title),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let ui_toml = scratch.path().join("home/.halter/ui.toml");
    std::fs::remove_file(&ui_toml).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("make a file\r");
    halter.written.wait_for_a_row("Start the list");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let requests = server.finish();
    let asked = &requests[2].body;
    assert_eq!(asked["reasoning_effort"], "low", "{asked}");
    assert_eq!(asked["messages"].as_array().map(Vec::len), Some(2));
    let told = asked["messages"][1]["content"].as_str().unwrap();
    assert!(told.ends_with("1. $ touch made.txt"), "{told}");

    // The session opened again shows the title from its record and asks for none.
    let mut again = OnTerminal::start_with(&scratch, &["--resume", &scratch.session_id()]);
    again.written.wait_for_a_row("Start the list");
    let (ended, written) = again.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn with_no_mouse_the_mouse_stays_with_the_terminal() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::start_with(
        &scratch,
        &["--profile", profile.to_str().unwrap(), "--no-mouse"],
    );

    halter.written.wait_for("Type what you want done");
    halter.press("/status\r");
    halter.written.wait_for("to copy it.");
    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!written.contains(TAKE_MOUSE), "{written:?}");
    assert!(!written.contains("Click "), "{written:?}");
    assert!(written.contains(LEAVE_ALTERNATE_SCREEN), "{written:?}");
}

#[test]
fn a_terminate_signal_gives_the_terminal_back() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);

    halter.written.wait_for("Type what you want done");
    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    assert!(
        written.contains("session closed with no prompt"),
        "{written:?}"
    );
}

#[test]
fn a_hang_up_gives_the_terminal_back() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);

    halter.written.wait_for("Type what you want done");
    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGHUP));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
}

#[test]
fn a_hang_up_after_the_window_has_gone_still_closes_the_session_cleanly() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");

    // Closing the terminal's other end is what closing its window does: every read and write
    // on halter's end fails from then on.
    let OnTerminal {
        child,
        terminal,
        keyboard,
        written,
    } = halter;
    drop(keyboard);
    drop(written);
    kill(Pid::from_raw(child.id().cast_signed()), Signal::SIGHUP).unwrap();
    let ended = finish(child);
    drop(terminal);

    assert_eq!(ended.status.code(), Some(0));
    assert!(matches!(
        scratch.lines().last().unwrap().entry,
        Entry::SessionStarted(_)
    ));
}

#[test]
fn input_that_is_not_a_terminal_is_refused_even_with_a_terminal_for_output() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let pty = openpty(None, None).unwrap();
    fcntl(&pty.master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)).unwrap();
    let child = scratch
        .halter(&[])
        .env("TERM", "xterm-256color")
        .stdin(Stdio::null())
        .stdout(Stdio::from(pty.slave))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let ended = finish(child);

    assert_eq!(ended.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&ended.stderr).contains("for scripts, use halter run"));
}

#[test]
fn a_bad_policy_file_stops_halter_before_the_screen_or_a_session() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    std::fs::create_dir_all(policy.parent().unwrap()).unwrap();
    std::fs::write(&policy, "[network]\nallow_hosts = [\"pypi.org\"]\n").unwrap();

    let halter = OnTerminal::start(&scratch);
    let (ended, written) = halter.end_with(Last::Keys(""));

    assert_eq!(ended.status.code(), Some(2), "{written:?}");
    assert!(written.contains("allow_hosts"), "{written:?}");
    assert!(!written.contains(ENTER_ALTERNATE_SCREEN), "{written:?}");
    assert!(!scratch.sessions().exists());
}

#[test]
fn a_read_only_session_outside_the_sandbox_does_not_open() {
    let scratch = Scratch::new("http://127.0.0.1:9/v1");
    let profile = scratch.path().join("profile.toml");
    let halter = OnTerminal::start_with(
        &scratch,
        &[
            "--profile",
            profile.to_str().unwrap(),
            "--sandbox",
            "outside",
            "--read-only",
        ],
    );

    let (ended, written) = halter.end_with(Last::Keys(""));

    assert_eq!(ended.status.code(), Some(2), "{written}");
    assert!(
        written.contains("--read-only needs --sandbox os"),
        "{written}"
    );
}

/// A folder with one session that a headless run made, whose prompt was `fix the dates`.
fn with_one_session(server: &ModelServer) -> Scratch {
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("fix the dates", &[]));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    scratch
}

/// The row of the screen that says what the keys do.
const STATUS_ROW: usize = 38;

/// The row of the screen a page starts on, below its heading.
const PAGE_ROW: usize = 7;

/// The row of the screen that the first line being written is on.
const WRITING_ROW: usize = 35;

/// The row of the screen the list's first session is on.
const FIRST_SESSION_ROW: usize = 5;

#[test]
fn a_session_picked_from_the_list_opens_as_it_was_and_takes_its_next_prompt() {
    let server = ModelServer::start(vec![text("The dates are fixed."), text("Test added.")]);
    let scratch = with_one_session(&server);
    let mut halter = OnTerminal::start_with(&scratch, &["--resume"]);

    halter
        .written
        .wait_for_row(FIRST_SESSION_ROW, "fix the dates");
    halter.press("\r");
    halter.written.wait_for("The dates are fixed.");
    let shown_so_far = halter.written.seen.len();
    halter.press("add a test\r");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    halter.written.wait_for_after(PROMPT_END_MARK, shown_so_far);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    let printed = printed_after_the_screen(&written);
    for wanted in [
        "fix the dates",
        "The dates are fixed.",
        "add a test",
        "Test added.",
        "with 2 prompts and 2 turns.",
    ] {
        assert!(printed.contains(wanted), "{wanted:?} in {printed:?}");
    }
    // The second request holds the first prompt, so the model has the conversation so far.
    assert!(
        server.requests()[1]
            .body
            .to_string()
            .contains("fix the dates")
    );
}

/// Each session's record as text, the oldest first.
fn records(scratch: &Scratch) -> Vec<String> {
    let mut folders: Vec<_> = fs::read_dir(scratch.sessions())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    folders.sort();
    let read = |folder: &std::path::PathBuf| fs::read_to_string(folder.join("record.jsonl"));
    folders.iter().map(|folder| read(folder).unwrap()).collect()
}

#[test]
fn a_new_session_reads_the_files_again_and_starts_on_the_same_screen() {
    let server = ModelServer::start(vec![text("The dates are fixed."), text("Test added.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    scratch.cap_turns_in_profile(7);

    halter.press("/new\r");
    halter.written.wait_for_a_row("saved, and /resume opens it");
    let shown_so_far = halter.written.seen.len();
    halter.press("add a test\r");
    halter.written.wait_until("the second session's end", || {
        records(&scratch)[1].contains("prompt_ended")
    });
    halter.written.wait_for_after(PROMPT_END_MARK, shown_so_far);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    assert_eq!(written.matches(ENTER_ALTERNATE_SCREEN).count(), 1);
    let printed = printed_after_the_screen(&written);
    assert!(printed.contains("Test added."), "{printed:?}");
    assert!(!printed.contains("The dates are fixed."), "{printed:?}");
    let records = records(&scratch);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].matches("prompt_ended").count(), 1);
    assert!(!records[0].contains("\"max_turns\":7"));
    assert!(records[1].contains("\"max_turns\":7"));
    let second = server.requests()[1].body.to_string();
    assert!(!second.contains("fix the dates"), "{second}");
}

#[test]
fn a_branch_switched_while_a_session_is_open_shows_on_the_screen() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    let head = scratch.workspace().join(".git/HEAD");
    fs::create_dir_all(head.parent().unwrap()).unwrap();
    fs::write(&head, "ref: refs/heads/main\n").unwrap();
    let mut halter = OnTerminal::start(&scratch);
    // Read in the start table, since a long temporary folder leaves the header no room for it.
    halter.written.wait_for_a_row("On branch main.");

    fs::write(&head, "ref: refs/heads/new-look\n").unwrap();
    halter.written.wait_for_a_row("On branch new-look.");

    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_new_session_that_cannot_start_leaves_the_user_in_the_one_they_had() {
    let server = ModelServer::start(vec![text("The dates are fixed."), text("Test added.")]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::write(&policy, "wrong = true\n").unwrap();

    halter.press("/clear\r");
    halter
        .written
        .wait_for_a_row("The new session could not start");
    halter.press("add a test\r");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let second = server.requests()[1].body.to_string();
    assert!(second.contains("fix the dates"), "{second}");
}

#[test]
fn a_new_session_that_cannot_start_leaves_no_folder_behind() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let usual_profile = scratch.path().join("home/.halter/profile.toml");
    fs::create_dir_all(usual_profile.parent().unwrap()).unwrap();
    fs::copy(scratch.path().join("profile.toml"), usual_profile).unwrap();
    let mut halter = OnTerminal::start_with(&scratch, &[]);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    // Commands that could write there could change what the next session may do.
    let project = scratch.workspace();
    let writable = format!("[[project]]\npath = {project:?}\nwritable = [\"~/.halter\"]\n");
    set_policy(&scratch, &writable);

    halter.press("/new\r");
    halter
        .written
        .wait_for_a_row("The new session could not start");

    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(scratch.temporary_folders(), Vec::<String>::new());
}

#[test]
fn a_new_session_after_a_read_only_one_says_that_it_can_change_files() {
    let server = ModelServer::start(vec![text("The dates are wrong.")]);
    let scratch = Scratch::new(&server.base_url);
    let ran = output(scratch.run("check the dates", &["--read-only"]));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let usual_profile = scratch.path().join("home/.halter/profile.toml");
    fs::copy(scratch.path().join("profile.toml"), usual_profile).unwrap();
    let id = scratch.session_id();
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id]);
    halter.written.wait_for("The dates are wrong.");

    halter.press("/new\r");
    halter
        .written
        .wait_for_a_row("The session before this one was read-only.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let read_only = |record: &String| record.contains("\"read_only\":true");
    assert_eq!(
        records(&scratch).iter().map(read_only).collect::<Vec<_>>(),
        [true, false]
    );
}

#[test]
fn a_project_with_no_earlier_session_to_open_says_why() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let none = Scratch::new(&server.base_url);
    let damaged = with_one_session(&server);
    let record = damaged.sessions().join(damaged.session_id());
    let lines = damaged
        .record()
        .replacen('\n', "\nnot a line of a record\n", 1);
    fs::write(record.join("record.jsonl"), lines).unwrap();

    for (scratch, said) in [
        (none, "This project has no earlier session."),
        (damaged, "can't read the project's earlier sessions."),
    ] {
        let mut halter = OnTerminal::start(&scratch);
        halter.written.wait_for("Type what you want done");
        halter.press("/resume\r");
        halter.written.wait_for_row(STATUS_ROW, said);
        let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
        assert_eq!(ended.status.code(), Some(0), "{written:?}");
    }
}

#[test]
fn an_earlier_session_picked_over_the_open_one_takes_its_place() {
    let server = ModelServer::start(vec![
        text("The dates are fixed."),
        text("The time zones are fixed."),
        text("Test added."),
    ]);
    let scratch = with_one_session(&server);
    let profile = scratch.path().join("profile.toml");
    // The earlier session began without this credential, so it goes without it.
    let flags = [
        "--profile",
        profile.to_str().unwrap(),
        "--hand-over",
        "EXAMPLE_TOKEN",
    ];
    let env = [("EXAMPLE_TOKEN", "example-token-not-real")];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &env);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the time zones\r");
    halter.written.wait_for("The time zones are fixed.");
    halter.written.wait_for(PROMPT_END_MARK);

    halter.press("/resume\r");
    halter
        .written
        .wait_for_row(FIRST_SESSION_ROW, "fix the dates");
    let list = shown_row(&halter.written.seen, FIRST_SESSION_ROW + 1);
    assert!(!list.contains("fix the time zones"), "{list}");
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("Type what you want done next");
    halter.press("/resume\r");
    halter
        .written
        .wait_for_row(FIRST_SESSION_ROW, "fix the dates");
    halter.open_the_first("The dates are fixed.");
    let shown_so_far = halter.written.seen.len();
    halter.press("add a test\r");
    halter.written.wait_until("the second prompt's end", || {
        records(&scratch)[0].matches("prompt_ended").count() == 2
    });
    halter.written.wait_for_after(PROMPT_END_MARK, shown_so_far);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    assert_eq!(written.matches(ENTER_ALTERNATE_SCREEN).count(), 1);
    let records = records(&scratch);
    assert_eq!(records.len(), 2);
    assert_eq!(records[1].matches("prompt_ended").count(), 1);
    let third = server.requests()[2].body.to_string();
    assert!(third.contains("fix the dates"), "{third}");
    assert!(!third.contains("fix the time zones"), "{third}");
}

#[test]
fn halter_started_read_only_opens_no_earlier_session_that_can_change_files() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = with_one_session(&server);
    let id = scratch.session_id();
    let before = scratch.record();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap(), "--read-only"];
    let mut halter = OnTerminal::start_with(&scratch, &flags);
    halter.written.wait_for("Type what you want done");

    halter.press("/resume\r");
    halter
        .written
        .wait_for_row(FIRST_SESSION_ROW, "fix the dates");
    halter.open_the_first("can change files");
    // The command may be cut over two rows, but an id never is.
    halter.written.wait_for_a_row(&id);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(records(&scratch)[0], before);
}

#[test]
fn a_terminate_signal_while_the_list_is_over_a_session_ends_both() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = with_one_session(&server);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("/resume\r");
    halter
        .written
        .wait_for_row(FIRST_SESSION_ROW, "fix the dates");

    let (ended, written) = halter.end_with(Last::Signal(Signal::SIGTERM));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
}

#[test]
fn a_quit_while_a_new_session_is_got_ready_leaves_halter() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = with_one_session(&server);
    let id = scratch.session_id();
    let usual_profile = scratch.path().join("home/.halter/profile.toml");
    fs::copy(scratch.path().join("profile.toml"), usual_profile).unwrap();
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id]);
    halter.written.wait_for("The dates are fixed.");

    let (ended, written) = halter.end_with(Last::Keys("/new\r\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_terminal_given_back(&written);
    let printed = printed_after_the_screen(&written);
    assert!(printed.contains("The dates are fixed."), "{printed:?}");
    assert_eq!(scratch.temporary_folders(), Vec::<String>::new());
}

#[test]
fn a_quit_while_an_earlier_session_is_opened_keeps_count_of_the_torn_line_it_cut() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = with_one_session(&server);
    let torn = "{\"seq\":9";
    let earlier = scratch.sessions().join(scratch.session_id());
    let record = earlier.join("record.jsonl");
    let whole = scratch.record();
    fs::write(&record, format!("{whole}{torn}")).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("/resume\r");
    halter
        .written
        .wait_for_row(FIRST_SESSION_ROW, "fix the dates");
    // The list takes return once it was in sight a second.
    while halter.written.read_within(1050) {}

    let (ended, written) = halter.end_with(Last::Keys("\r\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let now = fs::read_to_string(&record).unwrap();
    let added = now.strip_prefix(&whole).unwrap();
    let first: Line = serde_json::from_str(added.lines().next().unwrap()).unwrap();
    let Entry::SessionResumed { bytes_cut, .. } = first.entry else {
        panic!("the record goes on with {first:?}");
    };
    assert_eq!(bytes_cut, torn.len() as u64);
    assert_eq!(scratch.temporary_folders(), Vec::<String>::new());
}

#[test]
fn a_session_opened_and_opened_again_with_checkpoints_switched_off_says_so() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::new(&server.base_url);
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::start_with(
        &scratch,
        &["--profile", profile.to_str().unwrap(), "--no-checkpoints"],
    );
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let id = scratch.session_id();
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id, "--no-checkpoints"]);
    halter.written.wait_for("The dates are fixed.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(
        recorded(&scratch),
        [
            Some(off(CheckpointsOff::Flag)),
            Some(off(CheckpointsOff::Flag))
        ]
    );
}

/// Cuts the folder's only session off before the reply to its prompt, and returns its id.
fn cut_off_before_the_reply(scratch: &Scratch) -> String {
    let id = scratch.session_id();
    let record = scratch.record();
    let cut: String = record
        .split_inclusive('\n')
        .take_while(|line| !line.contains("assistant_message"))
        .collect();
    std::fs::write(scratch.sessions().join(&id).join("record.jsonl"), cut)
        .expect("the record is writable");
    id
}

#[test]
fn a_cut_off_session_keeps_its_commands_temporary_files_until_its_prompt_ends() {
    let server = ModelServer::start(vec![text("Never seen."), text("The dates are fixed.")]);
    let scratch = with_one_session(&server);
    let id = cut_off_before_the_reply(&scratch);
    let left = scratch
        .path()
        .join("home/.halter/temp")
        .join(&id)
        .join("notes.txt");
    std::fs::create_dir_all(left.parent().unwrap()).unwrap();
    std::fs::write(&left, "left by a command").unwrap();

    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id]);
    halter.written.wait_for("Prompt 1 was cut off");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let printed = printed_after_the_screen(&written);
    let command = format!("To carry on, run  halter --resume {id} --session-dir ");
    assert!(printed.contains(&command), "{printed:?}");
    assert!(left.exists());

    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id]);
    halter.written.wait_for("Prompt 1 was cut off");
    halter.press_every(RETURN_PAUSE, "\r", || {
        scratch.record().contains("prompt_ended")
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!left.exists());
}

#[test]
fn a_cut_off_session_opened_by_its_id_is_carried_on_with_the_send_key() {
    let server = ModelServer::start(vec![text("Never seen."), text("The dates are fixed.")]);
    let scratch = with_one_session(&server);
    let id = cut_off_before_the_reply(&scratch);
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id]);

    halter.written.wait_for("Prompt 1 was cut off");
    halter.press_every(RETURN_PAUSE, "\r", || {
        scratch.record().contains("prompt_ended")
    });
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let printed = printed_after_the_screen(&written);
    for wanted in [
        "fix the dates",
        "The dates are fixed.",
        "with 1 prompt and ",
    ] {
        assert!(printed.contains(wanted), "{wanted:?} in {printed:?}");
    }
    let started = |line: &&Line| matches!(line.entry, Entry::PromptStarted { .. });
    assert_eq!(scratch.lines().iter().filter(started).count(), 1);
}

#[test]
fn leaving_the_list_opens_nothing_and_gives_the_terminal_back() {
    for last in [Last::Keys("\u{1b}"), Last::Signal(Signal::SIGTERM)] {
        let server = ModelServer::start(vec![text("The dates are fixed.")]);
        let scratch = with_one_session(&server);
        let before = scratch.record();
        let mut halter = OnTerminal::start_with(&scratch, &["--resume"]);
        halter
            .written
            .wait_for_row(FIRST_SESSION_ROW, "fix the dates");

        let (ended, written) = halter.end_with(last);

        assert_eq!(ended.status.code(), Some(0), "{written:?}");
        let left = written
            .rfind(LEAVE_ALTERNATE_SCREEN)
            .expect("the alternate screen was left");
        let said = written
            .rfind("halter: no session opened")
            .expect("the last line says so");
        assert!(left < said, "{written:?}");
        assert_eq!(scratch.record(), before);
    }
}

#[test]
fn a_folder_with_no_session_says_so_instead_of_an_empty_list() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    let halter = OnTerminal::start_with(&scratch, &["--resume"]);

    let (ended, written) = halter.end_with(Last::Keys(""));

    assert_eq!(ended.status.code(), Some(2), "{written:?}");
    assert!(
        written.contains("halter: there is no earlier session in "),
        "{written:?}"
    );
    assert!(!written.contains(ENTER_ALTERNATE_SCREEN), "{written:?}");
}

#[test]
fn a_flag_that_would_change_an_earlier_session_is_refused_with_resume() {
    let server = ModelServer::start(vec![]);
    let scratch = Scratch::new(&server.base_url);
    for flags in [
        &["--resume", "--profile", "profile.toml"][..],
        &["--resume", "--model", "example-model-2"],
        &["--resume", "--base-url", "http://127.0.0.1:9"],
        &["--resume", "--sandbox", "outside"],
        &["--resume", "--read-only"],
    ] {
        let refused = output(scratch.halter(flags));

        assert_eq!(refused.status.code(), Some(2), "{flags:?}");
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(said.contains("cannot be used with"), "{said}");
    }
}

#[test]
fn the_first_screen_and_status_say_what_checkpoints_cover() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    fs::write(scratch.workspace().join(".gitignore"), "/made/\n").expect("it is writable");
    let made = scratch.workspace().join("made");
    fs::create_dir(&made).expect("the workspace is writable");
    fs::write(made.join("output"), "text").expect("the workspace is writable");

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for_a_row("Checkpoints  │ On");
    halter
        .written
        .wait_for_a_row("It can't undo changes in made/.");
    halter.press("/status\r");
    halter
        .written
        .wait_for_a_row("Checkpoints are on and cover 3 files.");
    halter.written.wait_for_a_row("They don't cover made/.");
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_session_on_the_screen_sends_the_notes_counts_them_and_says_which_are_left_out() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    keep(&scratch, "2027-01-10T09:00:00Z", "Use tabs.");
    keep(
        &scratch,
        "2027-01-11T09:00:00Z",
        "Log in with made-up-token-01.",
    );
    let profile = scratch.path().join("profile.toml");
    let flags = [
        "--profile",
        profile.to_str().unwrap(),
        "--hand-over",
        "CI_TOKEN",
    ];

    let mut halter =
        OnTerminal::start_with_env(&scratch, &flags, &[("CI_TOKEN", "made-up-token-01")]);
    halter
        .written
        .wait_for_a_row("Halter sends your note about it");
    halter.press("say hello\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let printed = printed_after_the_screen(&written);
    assert!(
        printed.contains("Notes left out since they hold a credential"),
        "{printed}"
    );
    let sent = user_texts(&server.requests()[0].body);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].ends_with("since.\n- 2027-01-10: Use tabs.\n</project_notes>\n\nsay hello"));
}

#[test]
fn notes_are_kept_edited_deleted_and_typed_on_the_screen_and_a_credential_is_refused() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    keep(&scratch, "2027-01-10T09:00:00Z", "Use tabs.");
    propose(
        &scratch,
        "2027-01-11T09:00:00Z",
        "The tests need a data base.",
    );
    propose(&scratch, "2027-01-12T09:00:00Z", "Nobody answered this.");
    let texts = || {
        let notes = notes_file(&scratch).read().unwrap();
        let of = |notes: Vec<Note>| -> Vec<String> {
            notes.into_iter().map(|note| note.text.into()).collect()
        };
        (of(notes.waiting), of(notes.kept))
    };
    let unanswered = || vec!["Nobody answered this.".to_owned()];
    let kept = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
    let profile = scratch.path().join("profile.toml");
    // The editor checks it was given the note, then writes the new text.
    let editor = "test \"$(cat \"$1\")\" = 'The tests need a data base.' && \
        printf 'The tests need a database.\\n' >";
    let mut halter = OnTerminal::start_with_env(
        &scratch,
        &[
            "--profile",
            profile.to_str().unwrap(),
            "--hand-over",
            "CI_TOKEN",
        ],
        &[("VISUAL", editor), ("CI_TOKEN", "made-up-token-01")],
    );
    halter.written.wait_for("Type what you want done");

    halter.press("/notes\r");
    halter
        .written
        .wait_for_row(PAGE_ROW + 2, "The tests need a data base.");
    halter.press("y");
    halter.written.wait_until("the yes", || {
        texts()
            == (
                unanswered(),
                kept(&["Use tabs.", "The tests need a data base."]),
            )
    });
    // The note just kept is now under the one that still waits.
    halter.press("\u{1b}[Be");
    halter.written.wait_until("the edited note", || {
        texts()
            == (
                unanswered(),
                kept(&["Use tabs.", "The tests need a database."]),
            )
    });
    halter.press("\u{1b}[Bx");
    halter.written.wait_until("the deleted note", || {
        texts() == (unanswered(), kept(&["The tests need a database."]))
    });
    halter.press("q/remember Log in with made-up-token-01.\r");
    halter
        .written
        .wait_for_row(STATUS_ROW, "The note was not kept: it holds a credential");
    // Esc empties the writing area, which had the refused note back.
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_row(WRITING_ROW, "Type what you want done");
    halter.press("/remember  Run make before a commit. \r");
    halter
        .written
        .wait_until("the typed note", || texts().1.len() == 2);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let last = ["The tests need a database.", "Run make before a commit."];
    assert_eq!(texts(), (unanswered(), kept(&last)));
    assert_eq!(server.requests().len(), 0);
}

/// Leaves the settings page and has `/new` start a session, though this one has no prompt.
fn start_one_with_the_new_settings(halter: &mut OnTerminal) {
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    halter.press("/new\r");
    // The list has no session without a prompt, so its own command is named.
    halter.written.wait_for_a_row("and halter --resume");
}

#[test]
fn the_first_search_asks_and_a_no_holds_in_later_sessions_too() {
    let query = json!({"query": "rust 1.100 release notes"});
    let server = ModelServer::start(vec![
        tool_call("c1", "web_search", &query),
        text("I can't look it up."),
        text("I don't know."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("When was it released?\r");
    halter
        .written
        .wait_for_a_row("Halter wants to search the web for:");
    // An answer counts only once the question has been in sight for half a second, and a second
    // key would be written as text.
    halter.press_every(700, "n", || scratch.record().contains("approval_decided"));
    halter
        .written
        .wait_for_a_row("Your answer is saved to policy.toml");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys(EMPTY_THE_BOX_AND_QUIT));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let policy = fs::read_to_string(scratch.path().join("home/.halter/policy.toml")).unwrap();
    assert!(policy.contains("[search]\nenabled = false"), "{policy}");
    let with_both = [
        "shell",
        "edit",
        "job",
        "view",
        "show",
        "copy_out",
        "web_search",
        "web_fetch",
        "propose_note",
    ];
    assert_eq!(offered(&server.requests()[0].body), with_both);

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("And the one before?\r");
    halter.written.wait_for_a_row("I don't know.");
    halter.written.wait_for(PROMPT_END_MARK);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let without = [
        "shell",
        "edit",
        "job",
        "view",
        "show",
        "copy_out",
        "propose_note",
    ];
    assert_eq!(offered(&server.requests()[2].body), without);
}

#[test]
fn proposed_notes_switched_off_on_the_settings_page_are_refused_in_the_open_session() {
    let note = "The tests need a database.";
    let server = ModelServer::start(vec![
        tool_call("c1", "propose_note", &json!({ "text": note })),
        text("I can't propose it."),
        tool_call("c2", "propose_note", &json!({ "text": note })),
        text("I proposed it."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    let policy = scratch.path().join("home/.halter/policy.toml");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    let switch = |halter: &mut OnTerminal, said: &str| {
        halter.press("/settings\r");
        halter.written.wait_for_a_row("Approvals");
        halter.press(&"\u{1b}[B".repeat(5));
        halter
            .written
            .wait_for_a_row("Lets the model propose notes");
        halter.press("\r");
        halter.written.wait_for_a_row(said);
        halter.press("\u{1b}");
        halter.written.wait_for_a_row("Type what you want done");
    };
    let ended = || scratch.record().matches("prompt_ended").count();

    switch(&mut halter, "The model can't propose notes in this session");
    let with_it_off = fs::read_to_string(&policy).unwrap();
    halter.press("Remember what the tests need.\r");
    halter
        .written
        .wait_until("the first answer", || ended() == 1);
    switch(&mut halter, "The model can propose notes in this session");
    halter.press("Remember it now.\r");
    halter
        .written
        .wait_until("the second answer", || ended() == 2);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(
        with_it_off.contains("[notes]\npropose = false"),
        "{with_it_off}"
    );
    let requests = server.requests();
    let refused = &results(&requests[1].body)[0];
    let why = "the user switched the tool propose_note off";
    assert!(refused.contains(why), "{refused}");
    let proposed = results(&requests[3].body);
    let last = proposed.last().unwrap();
    assert!(last.contains("The note waits for the user"), "{last}");
}

#[test]
fn the_search_switched_on_the_settings_page_holds_in_the_open_session_without_a_question() {
    let server = ModelServer::start(vec![
        tool_call(
            "c1",
            "web_search",
            &json!({"query": "rust 1.100 release notes"}),
        ),
        text("I can't look it up."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    let policy = scratch.path().join("home/.halter/policy.toml");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");

    let open_the_search = |halter: &mut OnTerminal| {
        halter.press("/settings\r");
        halter.written.wait_for_a_row("Approvals");
        halter.press(&"\u{1b}[B".repeat(4));
        halter.written.wait_for_a_row("Gives the model web_search");
    };
    let close = |halter: &mut OnTerminal| {
        halter.press("\u{1b}");
        halter.written.wait_for_a_row("Type what you want done");
    };
    open_the_search(&mut halter);
    halter.written.wait_for_a_row("Asks first");
    halter.press("\r");
    halter.written.wait_for_a_row("Turn the web search on?");
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until("y", || {
        fs::read_to_string(&policy).unwrap().contains("[search]")
    });
    halter
        .written
        .wait_for_a_row("The web search is on in this session");
    halter.press("\r");
    halter
        .written
        .wait_for_a_row("The web search is off in this session");
    let written_off = fs::read_to_string(&policy).unwrap();
    close(&mut halter);
    halter.press("When was it released?\r");
    halter.written.wait_for_a_row("I can't look it up.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    // Another Halter turns it on for new sessions, and this one keeps it off until it is told.
    set_policy(&scratch, "[search]\nenabled = true");
    open_the_search(&mut halter);
    halter
        .written
        .wait_for_a_row("Off here. On in new sessions.");
    halter.press("\r");
    halter.written.wait_for_a_row("Turn the web search on?");
    let count_changes = || {
        let lines = scratch.lines().into_iter();
        let changes = lines.filter(|line| matches!(line.entry, Entry::SessionChanged(_)));
        changes.count()
    };
    halter.press_until("y", || count_changes() == 3);
    halter.written.wait_for_a_row("on in this session now");
    // Halter changes no file whose lines end in two ways, since it could not keep them.
    let mixed = "# mine\r\n[search]\nenabled = true\n";
    fs::write(&policy, mixed).unwrap();
    close(&mut halter);
    open_the_search(&mut halter);
    halter.press("\r");
    halter.written.wait_for_a_row("Off in this session only");
    close(&mut halter);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(
        written_off.contains("[search]\nenabled = false"),
        "{written_off}"
    );
    let requests = server.requests();
    let read = results(&requests[1].body);
    let refused = "the user switched the tool web_search off";
    assert!(read[0].contains(refused), "{}", read[0]);
    let lines = scratch.lines();
    let asked = |line: &Line| matches!(line.entry, Entry::ApprovalRequested { .. });
    assert!(!lines.iter().any(asked));
    let given: Vec<_> = lines
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionChanged(change) => Some(change.tools),
            _ => None,
        })
        .collect();
    let both = |word| {
        let names = ["web_search", "web_fetch"].map(str::to_owned);
        BTreeMap::from(names.map(|name| (name, word)))
    };
    let (on, off) = (both(ToolWord::Read), both(ToolWord::Off));
    assert_eq!(given, [on.clone(), off.clone(), on, off]);
    assert_eq!(fs::read_to_string(&policy).unwrap(), mixed);
}

#[test]
fn a_yes_to_the_search_can_be_given_to_a_resume_that_asks_nobody() {
    let query = json!({"query": "rust 1.100 release notes"});
    let server = ModelServer::start(vec![
        tool_call("c1", "web_search", &query),
        text("I can't look it up."),
        text("I still can't."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("When was it released?\r");
    halter
        .written
        .wait_for_a_row("Halter wants to search the web for:");
    halter.kill(&scratch);

    // Halter gets as far as looking for the service, and the refused host keeps the test off it.
    set_policy(&scratch, "[rules]\nrefused_hosts = [\"*.parallel.ai\"]");
    let resumed = output(scratch.resume(&["--allow", "c1"]));

    let said = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{said}");
    assert!(
        said.contains("The web search is off in this session: "),
        "{said}"
    );
    assert!(said.contains("parallel.ai"), "{said}");

    // The yes held in this session, until the policy file said no.
    set_policy(&scratch, "[search]\nenabled = false");
    let turned_off = output(scratch.resume(&["Try again."]));
    let said = String::from_utf8_lossy(&turned_off.stderr);
    assert_eq!(turned_off.status.code(), Some(0), "{said}");
    assert!(
        said.contains("the policy file doesn't turn it on"),
        "{said}"
    );
}

#[test]
fn a_yes_to_a_copy_can_be_given_to_a_resume_that_asks_nobody() {
    let copy = json!({"from": "report.txt", "to": "~/Desktop/report.txt"});
    let server = ModelServer::start(vec![tool_call("c1", "copy_out", &copy), text("Done.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    fs::write(scratch.path().join("workspace/report.txt"), "the report").unwrap();
    let desktop = scratch.path().join("home/Desktop");
    fs::create_dir(&desktop).unwrap();
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("Put the report on my Desktop.\r");
    halter
        .written
        .wait_for_a_row("Halter wants to copy a file out of the project:");
    halter.kill(&scratch);
    assert!(!desktop.join("report.txt").exists());

    let resumed = output(scratch.resume(&["--allow", "c1"]));

    let said = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{said}");
    let copied = fs::read_to_string(desktop.join("report.txt"));
    assert_eq!(copied.unwrap(), "the report");
}

#[test]
fn a_homebrew_that_the_project_can_change_is_not_offered() {
    let server = ModelServer::start(vec![text("Done.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let brew = scratch.workspace().join("homebrew/bin/brew");
    fs::create_dir_all(brew.parent().unwrap()).unwrap();
    fs::write(&brew, "").unwrap();
    fs::create_dir_all(scratch.path().join("home/.halter")).unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let env = [("HALTER_BREW", brew.to_str().unwrap())];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &env);
    halter.written.wait_for("Type what you want done");
    halter.press("Find the dates.\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    let offered = offered(&requests[0].body);
    assert!(!offered.contains(&"brew_install"), "{offered:?}");
}

#[test]
fn a_yes_to_an_install_starts_the_homebrew_of_the_machine() {
    let asked = json!({"formula": "ripgrep"});
    let install = tool_call("c1", "brew_install", &asked);
    let server = ModelServer::start(vec![install, text("Done.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    let homebrew = scratch.path().join("homebrew/bin");
    fs::create_dir_all(&homebrew).unwrap();
    let brew = homebrew.join("brew");
    // It writes down what it finds in Halter's two folders.
    let stand_in = r#"#!/bin/sh
here=${0%/*}
case "$*" in
*--dry-run*) echo '==> Would install 1 formula:'; echo 'ripgrep 1.0' ;;
*) { cat "$HOME/.halter/keys.json"; ls "$here/../../sessions"; echo end; } > "$here/found" 2> /dev/null ;;
esac
"#;
    fs::write(&brew, stand_in).unwrap();
    fs::set_permissions(&brew, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let halter_home = scratch.path().join("home/.halter");
    fs::create_dir_all(&halter_home).unwrap();
    fs::write(halter_home.join("keys.json"), "{}").unwrap();

    let brew = brew.to_str().unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[("HALTER_BREW", brew)]);
    halter.written.wait_for("Type what you want done");
    halter.press("Find the dates with ripgrep.\r");
    halter.written.wait_for_a_row("ripgrep 1.0");
    halter.kill(&scratch);
    assert!(!homebrew.join("found").exists());

    let mut resume = scratch.resume(&["--allow", "c1"]);
    resume.env("HALTER_BREW", brew);
    let resumed = output(resume);

    let said = String::from_utf8_lossy(&resumed.stderr);
    assert_eq!(resumed.status.code(), Some(0), "{said}");
    let found = fs::read_to_string(homebrew.join("found")).unwrap();
    // On a Mac, Homebrew itself is behind no wall.
    if cfg!(target_os = "linux") {
        assert_eq!(found, "end\n");
    } else {
        assert!(
            found.starts_with("{}") && found.ends_with("end\n"),
            "{found}"
        );
    }
}

#[test]
fn a_skill_is_approved_at_the_terminal_and_then_called_by_its_name() {
    let server = ModelServer::start(vec![text("Filled in."), text("Done.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    let workspace = scratch.workspace();
    let review = [
        "skills",
        "review",
        "--workspace",
        workspace.to_str().unwrap(),
    ];

    let mut halter = OnTerminal::run(&scratch, &review, &[]);
    halter.written.wait_for("Type a letter and press return: ");
    let (ended, written) = halter.end_with(Last::Keys("y\r"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(
        written.contains("  | Run scripts/fill.py.\r\n"),
        "{written}"
    );
    assert!(written.contains("1 approved, 0 left out."), "{written}");

    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("/pd");
    halter.written.wait_for("skill: Fills in PDF forms.");
    halter.press("\t");
    halter.press("fill in form.pdf\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let printed = printed_after_the_screen(&written);
    assert!(printed.contains("/pdf fill in form.pdf"), "{printed}");
    assert!(!printed.contains("scripts/fill.py"), "{printed}");
    let sent = user_texts(&server.requests()[0].body);
    let called = with_skill("/pdf fill in form.pdf", "pdf", PDF);
    assert_eq!(sent, [format!("{LIST}{called}")]);
    let Entry::PromptStarted { text, .. } = &scratch.lines()[1].entry else {
        panic!("the prompt's line follows the manifest");
    };
    assert_eq!(*text, called);

    // A session opened again reads its own copy, whatever became of the project's skill.
    fs::remove_dir_all(scratch.workspace().join(".agents")).unwrap();
    let session = scratch.session_id();
    let profile = scratch.path().join("home/.halter/profile.toml");
    fs::copy(scratch.path().join("profile.toml"), profile).unwrap();
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &session]);
    halter.written.wait_for("Filled in.");
    halter.written.wait_for(PROMPT_END_MARK);
    let shown_so_far = halter.written.seen.len();
    halter.press("/pdf again\r");
    halter
        .written
        .wait_until("the second request", || server.requests().len() == 2);
    halter.written.wait_for("Done.");
    halter.written.wait_until("the second prompt's end", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    halter.written.wait_for_after(PROMPT_END_MARK, shown_so_far);
    // One that takes its place looks at the project again.
    halter.press("/new\r");
    halter.written.wait_for_a_row("This is a new session.");
    halter.press("/pdf again\r");
    halter.written.wait_for_a_row("/pdf is not a command.");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    halter.end_with(Last::Keys("\u{4}"));
    let sent = user_texts(&server.requests()[1].body);
    assert_eq!(sent.last(), Some(&with_skill("/pdf again", "pdf", PDF)));
}

#[test]
fn a_skill_whose_yes_is_gone_is_no_command_in_a_session_opened_again() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::new(&server.base_url);
    put_pdf(&scratch, "workspace");
    approve_all(&scratch);
    let run = output(scratch.run("Say hello.", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0), "{}", last_error_line(&run));
    fs::remove_file(scratch.path().join("home/.halter/pins.json")).unwrap();

    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &scratch.session_id()]);
    let why = "Halter leaves out the skill pdf, because you no longer approve it.";
    halter.written.wait_for_a_row(why);
    halter.press("/pdf again\r");
    halter.written.wait_for_a_row("/pdf is not a command.");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn a_servers_tool_marked_ask_runs_once_the_user_says_yes_and_not_after_a_no() {
    let call = |id, about| tool_call(id, "tracker__look", &json!({ "a": about }));
    let calls = vec![call("c1", "dates"), call("c2", "prices"), text("I looked.")];
    let server = ModelServer::start(calls);
    let scratch = Scratch::on_disk(&server.base_url);
    set_up(&scratch, "");
    let policy = scratch.path().join("home/.halter/policy.toml");
    let marked = fs::read_to_string(&policy).unwrap();
    let marked = marked.replace("look = \"read\"", "look = \"ask\"");
    fs::write(&policy, marked).unwrap();
    approve(&scratch, &["look", "fetch", "end"]);
    let profile = scratch.path().join("profile.toml");
    let mut halter = OnTerminal::start_with_env(
        &scratch,
        &["--profile", profile.to_str().unwrap()],
        &[(TOKEN_NAME, TOKEN)],
    );
    halter.written.wait_for("Type what you want done");
    halter.press("look at both\r");

    for (answers, (about, key)) in [("dates", "y"), ("prices", "n")].into_iter().enumerate() {
        halter.written.wait_for_a_row("tracker wants to run look:");
        // The first question can still be there when the second is waited for.
        halter.written.wait_for_a_row(about);
        halter.press_every(700, key, || {
            scratch.record().matches("approval_decided").count() == answers + 1
        });
    }
    wait_for_the_prompts_end(&mut halter, &scratch);
    let (ended, written) = halter.end_with(Last::Keys(EMPTY_THE_BOX_AND_QUIT));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let requests = server.requests();
    let result = |request: usize| {
        let messages = requests[request].body["messages"].as_array().unwrap();
        messages.last().unwrap()["content"].to_string()
    };
    assert!(result(1).contains("the key is "), "{}", result(1));
    assert!(result(2).contains("refused"), "{}", result(2));
}

#[test]
fn a_setting_changed_on_the_page_is_in_the_policy_file_with_the_rest_kept() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    let before = "# mine\nwhen_asked = \"refuse\" # for now\n";
    fs::write(&policy, before).unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);
    halter.written.wait_for("Type what you want done");

    halter.press("/settings\r");
    halter.written.wait_for_a_row("On, kept for 30 days");
    halter.press(&"\u{1b}[B".repeat(6));
    halter.press("\r\r");
    halter
        .written
        .wait_for_row(PAGE_ROW - 2, "Turn checkpoints off?");
    // A yes counts only once the question has been in sight for a moment.
    let changed = || fs::read_to_string(&policy).unwrap() != before;
    halter.press_until("y", changed);
    halter
        .written
        .wait_for_row(PAGE_ROW + 1, "On. New sessions take none.");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Approvals");
    start_one_with_the_new_settings(&mut halter);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(
        fs::read_to_string(&policy).unwrap(),
        format!("{before}\n[checkpoints]\nenabled = false\n")
    );
    assert_eq!(server.requests().len(), 0);
}

#[test]
fn a_host_added_on_the_page_is_reached_in_the_open_session_until_it_is_removed() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(&policy, "").unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[]);
    halter.written.wait_for("Type what you want done");

    halter.press("/settings\r");
    halter.written.wait_for_a_row("On, kept for");
    halter.press("\u{1b}[B\u{1b}[B\u{1b}[B\r\r");
    halter.written.wait_for_a_row("Type one host name");
    halter.press("api.example\r");
    halter.written.wait_for_a_row("Allow this host");
    // A yes counts only once the question has been in sight for a moment.
    let text = || fs::read_to_string(&policy).unwrap();
    halter.press_until("y", || text().contains("api.example"));
    halter.written.wait_for_a_row("in this session");
    assert!(text().ends_with("\npublic_hosts = [\"api.example\"]\n"));
    halter.press("\u{1b}[Ax");
    halter.written.wait_for_a_row("Removed from policy.toml.");
    assert!(text().ends_with("\npublic_hosts = []\n"));
    halter.written.wait_until("both changes in the record", || {
        scratch.record().matches("session_changed").count() == 2
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(
        !written.contains("can still"),
        "the session still reached it"
    );
    let lists: Vec<_> = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionChanged(change) => change.public_hosts,
            _ => None,
        })
        .collect();
    assert_eq!(lists, [vec!["api.example".to_owned()], Vec::new()]);
}

#[test]
fn a_host_allowed_for_the_session_is_taken_back_on_the_page() {
    // The proxy refuses the host before anything leaves this machine.
    let command = json!({"command": "curl -sS http://files.example/"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &command),
        text("The page is closed to me."),
    ]);
    let scratch = Scratch::new(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fetch the page\r");
    halter.written.wait_for_a_row("files.example");
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until("y", || scratch.record().contains("approval_decided"));
    wait_for_the_prompts_end(&mut halter, &scratch);

    // A `y` pressed after the one that counted went to the writing area.
    let erased = "\u{7f}".repeat(60);
    halter.press(&format!("{erased}/settings\r"));
    halter.written.wait_for_a_row("Allowed hosts");
    halter.press("\u{1b}[B\u{1b}[B\u{1b}[B\r");
    halter.written.wait_for_a_row("You allowed files.example");
    halter.press("x");
    halter.written.wait_for_a_row("without asking any more.");
    halter.written.wait_until("the change in the record", || {
        scratch.record().contains("session_changed")
    });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let lines = scratch.lines();
    let last = lines.last().expect("the record has lines");
    assert_eq!(
        last.entry,
        Entry::SessionChanged(Box::new(SessionChange {
            hosts_taken_back: vec!["files.example".to_owned()],
            ..SessionChange::default()
        }))
    );
}

/// Opens the settings page at the server tracker and presses return on its switch.
fn switch_the_tracker(halter: &mut OnTerminal, before: &str, said: &str) {
    halter.press("/settings\r");
    halter.written.wait_for_a_row("MCP servers");
    halter.press("\r");
    halter.written.wait_for_a_row("Tool definitions");
    halter.press("\r");
    halter.written.wait_for_a_row(before);
    halter.press("\r");
    halter.written.wait_for_a_row(said);
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Tool definitions");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Approvals");
    halter.press("\u{1b}");
    // An escape and a letter in one read are one key.
    halter.written.wait_for_a_row("Type what you want done");
}

#[test]
fn a_server_switched_off_on_the_page_gets_no_call_in_the_open_session_until_it_is_on_again() {
    let server = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        text("It is off."),
        tool_call("c2", "tracker__look", &json!({})),
        text("It answered."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let before = fs::read_to_string(&policy).unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[(TOKEN_NAME, TOKEN)]);
    halter.written.wait_for("Type what you want done");

    switch_the_tracker(&mut halter, "turn tracker off", "tracker is off in this");
    let off = fs::read_to_string(&policy).unwrap();
    halter.press("look\r");
    halter.written.wait_for_a_row("It is off.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    switch_the_tracker(&mut halter, "turn tracker on", "tracker is on in this");
    halter.press("look again\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(off, format!("{before}mcp_off = [\"tracker\"]\n"));
    let requests = server.requests();
    let read = results(&requests[3].body);
    assert!(
        read[0].contains("the user switched the MCP server tracker off"),
        "{}",
        read[0]
    );
    assert!(
        read[1].starts_with("The MCP server tracker answered:"),
        "{}",
        read[1]
    );
    let switched: Vec<_> = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionChanged(change) => Some(change.servers),
            _ => None,
        })
        .collect();
    let to = |on| BTreeMap::from([("tracker".to_owned(), on)]);
    assert_eq!(switched, [to(false), to(true)]);
}

/// Opens the list of hooks on the settings page, where the first one can be turned `on_or_off`.
fn open_the_hooks(halter: &mut OnTerminal, on_or_off: &str) {
    open_the_hooks_at(halter, &format!("turn guard.sh {on_or_off}"));
}

/// Opens the list of hooks on the settings page, where return on the first one does `first`.
pub(crate) fn open_the_hooks_at(halter: &mut OnTerminal, first: &str) {
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press("\u{1b}[B\u{1b}[B");
    halter.written.wait_for_a_row("open the hooks");
    halter.press("\r");
    halter.written.wait_for_a_row(first);
}

/// Closes the settings page from the list of hooks, sends `prompt` and waits for the end of the
/// answer, after which the session has had `prompts` of them.
fn send_from_the_hooks(halter: &mut OnTerminal, scratch: &Scratch, prompt: &str, prompts: usize) {
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Approvals");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    halter.press(&format!("{prompt}\r"));
    halter.written.wait_until("the end of the answer", || {
        scratch.record().matches("prompt_ended").count() == prompts
    });
}

/// Which way each switch of a hook in the record turned it.
fn hook_switches(lines: &[Line]) -> Vec<bool> {
    let changes = lines.iter().filter_map(|line| match &line.entry {
        Entry::SessionChanged(change) => Some(&change.hooks),
        _ => None,
    });
    changes.flatten().map(|switched| switched.on).collect()
}

#[test]
fn a_guard_turned_off_on_the_page_lets_calls_run_until_it_is_on_again() {
    let deploys = |id| hooks::calls_shell(id, "echo deploy");
    let server = ModelServer::start(vec![
        deploys("c1"),
        text("It ran."),
        deploys("c2"),
        text("It was refused."),
    ]);
    let scratch = hooks::with_guard(&server.base_url);
    hooks::approve(&scratch);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let before = fs::read_to_string(&policy).unwrap();
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");

    open_the_hooks(&mut halter, "off");
    let before_the_pager = halter.written.seen.len();
    halter.press("d");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);
    let after_the_pager = halter.written.seen.len();
    halter.press("\r");
    halter.written.wait_for_after(CLEAR_SCREEN, after_the_pager);
    halter.written.wait_for_a_row("turn guard.sh off");
    halter.press("\r");
    halter.written.wait_for_a_row("Turn off guard.sh?");
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until("y", || fs::read_to_string(&policy).unwrap() != before);
    halter.written.wait_for_a_row("guard.sh is off in this");
    let with_it_off = fs::read_to_string(&policy).unwrap();
    send_from_the_hooks(&mut halter, &scratch, "deploy it", 1);
    open_the_hooks(&mut halter, "on");
    halter.press("\r");
    halter.written.wait_for_a_row("guard.sh is on in this");
    send_from_the_hooks(&mut halter, &scratch, "once more", 2);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(with_it_off, format!("{before}enabled = false\n"));
    let lines = scratch.lines();
    let expected = [ToolStatus::Completed, ToolStatus::RefusedByBoundary];
    assert_eq!(statuses(&lines), expected);
    assert_eq!(hook_switches(&lines), [false, true]);
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).unwrap();
    let path = hooks::script(&scratch).display().to_string();
    assert!(shown.contains(&path), "{shown}");
    let its_text = fs::read_to_string(hooks::script(&scratch)).unwrap();
    for line in its_text.lines() {
        assert!(shown.contains(line), "{line:?} in {shown}");
    }
}

#[test]
fn a_hook_that_was_off_at_the_start_is_turned_on_though_the_policy_file_can_not_be_changed() {
    let server = ModelServer::start(vec![
        hooks::calls_shell("c1", "echo deploy"),
        text("It was refused."),
    ]);
    let scratch = hooks::with_guard(&server.base_url);
    hooks::approve(&scratch);
    // Halter changes no file whose lines end in two ways, since it could not keep them.
    let table = hooks::table(&hooks::script(&scratch), &["shell"]);
    let switched_off = format!("{table}enabled = false\n# as on Windows\r\n");
    hooks::write_policy(&scratch, &switched_off);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");

    open_the_hooks(&mut halter, "on");
    halter.press("\r");
    halter.written.wait_for_a_row("On in this session only");
    send_from_the_hooks(&mut halter, &scratch, "deploy it", 1);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let lines = scratch.lines();
    assert_eq!(statuses(&lines), [ToolStatus::RefusedByBoundary]);
    assert_eq!(hook_switches(&lines), [true]);
    let Entry::SessionStarted(manifest) = &lines[0].entry else {
        panic!("line 0 is {:?}", lines[0]);
    };
    let at_the_start = manifest.extensions.as_ref();
    assert!(at_the_start.is_none_or(|extensions| extensions.hooks.is_empty()));
}

#[test]
fn a_hook_whose_script_changed_since_the_yes_is_not_turned_on() {
    let server = ModelServer::start(Vec::new());
    let scratch = hooks::with_guard(&server.base_url);
    hooks::approve(&scratch);
    let table = hooks::table(&hooks::script(&scratch), &["shell"]);
    hooks::write_policy(&scratch, &format!("{table}enabled = false\n"));
    let policy = scratch.path().join("home/.halter/policy.toml");
    let before = fs::read_to_string(&policy).unwrap();
    write_script(&hooks::script(&scratch), "#!/bin/bash\nexit 0\n");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");

    open_the_hooks(&mut halter, "on");
    halter.press("\r");
    halter.written.wait_for_a_row("guard.sh stays off: ");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Approvals");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(fs::read_to_string(&policy).unwrap(), before);
    assert_eq!(hook_switches(&scratch.lines()), [false; 0]);
}

/// Opens the permissions of the tracker's `look` on the settings page.
fn open_look(halter: &mut OnTerminal) {
    halter.press("/settings\r");
    for (waited_for, key) in [
        ("MCP servers", "\r"),
        ("Tool definitions", "\r"),
        ("turn tracker off", "\u{1b}[B\u{1b}[B\u{1b}[B"),
        ("change the permission of look", "\r"),
        ("Permission for look", ""),
    ] {
        halter.written.wait_for_a_row(waited_for);
        halter.press(key);
    }
}

/// Closes the settings page from the permissions of a tool.
fn close_from_a_tool(halter: &mut OnTerminal) {
    for shows in [
        "Definition",
        "Tool definitions",
        "Approvals",
        "Type what you want done",
    ] {
        halter.press("\u{1b}");
        halter.written.wait_for_a_row(shows);
    }
}

#[test]
fn a_tools_permission_set_on_the_page_counts_from_the_next_call_in_the_open_session() {
    let server = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        text("It is off."),
        tool_call("c2", "tracker__look", &json!({})),
        text("It answered."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let before = fs::read_to_string(&policy).unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[(TOKEN_NAME, TOKEN)]);
    halter.written.wait_for("Type what you want done");

    let down = "\u{1b}[B";
    open_look(&mut halter);
    halter.press(down);
    halter.written.wait_for_a_row("set look to Off");
    halter.press("\r");
    halter.written.wait_for_a_row("look is set to Off in this");
    close_from_a_tool(&mut halter);
    let with_it_off = fs::read_to_string(&policy).unwrap();
    halter.press("look\r");
    halter.written.wait_for_a_row("It is off.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let up = "\u{1b}[A";
    open_look(&mut halter);
    halter.press(up);
    halter.written.wait_for_a_row("set look to Always allow");
    halter.press("\r");
    halter.written.wait_for_a_row("without asking you");
    // A yes counts only once the question has been in sight for a moment.
    halter.press_until("y", || fs::read_to_string(&policy).unwrap() == before);
    let said = "look is set to Always allow in this";
    halter.written.wait_for_a_row(said);
    close_from_a_tool(&mut halter);
    halter.press("look again\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let look = |word: &str| format!("look = \"{word}\"");
    assert_eq!(with_it_off, before.replace(&look("read"), &look("off")));
    assert_eq!(fs::read_to_string(&policy).unwrap(), before);
    let requests = server.requests();
    let read = results(&requests[3].body);
    let refused = "the user switched the tool tracker__look off";
    assert!(read[0].contains(refused), "{}", read[0]);
    let answered = "The MCP server tracker answered:";
    assert!(read[1].starts_with(answered), "{}", read[1]);
    let given: Vec<_> = scratch
        .lines()
        .into_iter()
        .filter_map(|line| match line.entry {
            Entry::SessionChanged(change) => Some(change.tools),
            _ => None,
        })
        .collect();
    let to = |word| BTreeMap::from([("tracker__look".to_owned(), word)]);
    assert_eq!(given, [to(ToolWord::Off), to(ToolWord::Read)]);
}

#[test]
fn a_server_or_a_tool_is_off_in_the_open_session_though_the_policy_file_can_not_be_changed() {
    let server = ModelServer::start(vec![
        tool_call("c1", "tracker__look", &json!({})),
        text("The tool is off."),
        tool_call("c2", "tracker__look", &json!({})),
        text("The server is off."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    // Halter changes no file whose lines end in two ways, since it could not keep them.
    set_up(&scratch, "# one line that ends as on Windows\r\n");
    approve(&scratch, &ALL_TOOLS);
    let policy = scratch.path().join("home/.halter/policy.toml");
    let before = fs::read_to_string(&policy).unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[(TOKEN_NAME, TOKEN)]);
    halter.written.wait_for("Type what you want done");

    open_look(&mut halter);
    halter.press("\u{1b}[B");
    halter.written.wait_for_a_row("set look to Off");
    halter.press("\r");
    halter.written.wait_for_a_row("Off in this session only");
    close_from_a_tool(&mut halter);
    halter.press("look\r");
    halter.written.wait_for_a_row("The tool is off.");
    wait_for_the_prompts_end(&mut halter, &scratch);
    switch_the_tracker(&mut halter, "turn tracker off", "Off in this session only");
    halter.press("look again\r");
    halter
        .written
        .wait_until("the second answer in the record", || {
            scratch.record().matches("prompt_ended").count() == 2
        });
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(fs::read_to_string(&policy).unwrap(), before);
    let requests = server.requests();
    let read = results(&requests[3].body);
    for (result, off) in read
        .iter()
        .zip(["tool tracker__look", "MCP server tracker"])
    {
        let refused = format!("the user switched the {off} off");
        assert!(result.contains(&refused), "{result}");
    }
    assert_eq!(read.len(), 2);
}

#[test]
fn a_server_that_was_off_at_a_resume_answers_from_the_prompt_after_it_is_switched_on() {
    let server = ModelServer::start(vec![
        text("Hello."),
        tool_call("c1", "tracker__look", &json!({})),
        text("It answered."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_up(&scratch, "");
    approve(&scratch, &ALL_TOOLS);
    let profile = scratch.path().join("profile.toml");
    let token = [(TOKEN_NAME, TOKEN)];
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &token);
    halter.written.wait_for("Type what you want done");
    halter.press("hello\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    switch_the_tracker(&mut halter, "turn tracker off", "tracker is off in this");
    halter.end_with(Last::Keys("\u{4}"));

    let id = scratch.session_id();
    let resumed = ["--resume", id.as_str()];
    let mut halter = OnTerminal::start_with_env(&scratch, &resumed, &token);
    halter.written.wait_for("Type what you want done");
    let on = "Saved to policy.toml. tracker is on in new sessions";
    switch_the_tracker(&mut halter, "turn tracker on", on);
    halter
        .written
        .wait_for_a_row("On in this session now: tracker.");
    halter.press("look\r");
    halter.written.wait_until("the answer in the record", || {
        scratch.record().matches("prompt_ended").count() == 2
    });
    halter.end_with(Last::Keys("\u{4}"));

    let requests = server.requests();
    let read = results(&requests[2].body);
    assert!(
        read[0].starts_with("The MCP server tracker answered:"),
        "{}",
        read[0]
    );
}

#[test]
fn a_policy_file_broken_in_the_editor_shows_its_line_until_it_is_put_right() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    let policy = scratch.path().join("home/.halter/policy.toml");
    fs::create_dir_all(policy.parent().unwrap()).unwrap();
    fs::write(&policy, "when_asked = \"ask\"\n").unwrap();
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    // The first time it leaves an error on line 2, and the second time it takes the line out.
    let editor = "f() { if grep -q wrong \"$1\"; then printf 'when_asked = \"refuse\"\\n' > \"$1\"; \
        else echo 'wrong =' >> \"$1\"; fi; }; f";
    // The editor starts in another folder, where this path would lead elsewhere.
    let env = [("VISUAL", editor), ("HALTER_HOME", "../home/.halter")];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &env);
    halter.written.wait_for("Type what you want done");

    halter.press("/settings\r");
    halter.written.wait_for_a_row("Ask me");
    halter.press("e");
    halter
        .written
        .wait_for_a_row("policy.toml has an error on line 2");
    halter.press("e");
    halter
        .written
        .wait_for_a_row("New sessions refuse the call.");
    start_one_with_the_new_settings(&mut halter);
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn a_note_the_model_proposes_waits_in_notes_and_goes_to_the_next_session_once_kept() {
    let note = "Tests need the database first, or they hang.";
    let server = ModelServer::start(vec![
        tool_call("c1", "propose_note", &json!({ "text": note })),
        text("The dates are fixed."),
        text("Hello."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "[search]\nenabled = false");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter
        .written
        .wait_for_a_row("The model proposed a note about this project.");
    let waiting = notes_file(&scratch).read().unwrap().waiting;
    assert_eq!(waiting.len(), 1);
    let session = scratch.session_id();
    assert_eq!(waiting[0].writer, Writer::Model { session });

    halter.press("/notes\r");
    halter.written.wait_for_row(PAGE_ROW + 2, note);
    halter.press("y");
    halter.written.wait_until("the yes", || {
        notes_file(&scratch).read().unwrap().kept.len() == 1
    });
    let (ended, written) = halter.end_with(Last::Keys("q\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    // Nobody reads /notes in a run without the terminal UI, so its model proposes none.
    let run = output(scratch.run("say hello", &["--sandbox", "os"]));
    assert_eq!(run.status.code(), Some(0));
    let requests = server.requests();
    let with_the_tool = [
        "shell",
        "edit",
        "job",
        "view",
        "show",
        "copy_out",
        "propose_note",
    ];
    assert_eq!(offered(&requests[0].body), with_the_tool);
    assert_eq!(offered(&requests[2].body), ["shell", "edit", "job", "view"]);
    let sent = user_texts(&requests[2].body);
    assert!(sent[0].contains(note), "{sent:?}");
}

#[test]
fn a_session_opened_again_still_proposes_notes() {
    let note = "Dates are in UTC.";
    let server = ModelServer::start(vec![
        text("The dates are fixed."),
        tool_call("c1", "propose_note", &json!({ "text": note })),
        text("The zones are fixed."),
    ]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "[search]\nenabled = false");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter.written.wait_for("The dates are fixed.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &scratch.session_id()]);
    halter.written.wait_for("The dates are fixed.");
    halter.press("fix the zones\r");
    halter
        .written
        .wait_for_a_row("The model proposed a note about this project.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let waiting = notes_file(&scratch).read().unwrap().waiting;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].text.as_str(), note);
}

#[test]
fn a_session_that_began_without_proposed_notes_stays_without_them_until_it_is_given_them() {
    let server = ModelServer::start(vec![text("The dates are fixed.")]);
    let scratch = Scratch::on_disk(&server.base_url);
    set_policy(&scratch, "[notes]\npropose = false");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("fix the dates\r");
    halter.written.wait_for("The dates are fixed.");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");

    set_policy(&scratch, "");
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &scratch.session_id()]);
    halter.written.wait_for("The dates are fixed.");
    halter.press("/settings\r");
    halter.written.wait_for_a_row("Approvals");
    halter.press(&"\u{1b}[B".repeat(5));
    halter
        .written
        .wait_for_a_row("This session gets it from the next prompt on");
    halter.press("\u{1b}");
    halter.written.wait_for_a_row("Type what you want done");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn no_note_is_proposed_where_the_user_says_so_or_with_no_sandbox() {
    for (policy, flags, tools) in [
        (
            "[search]\nenabled = false\n[notes]\npropose = false",
            &[][..],
            &["shell", "edit", "job", "view", "show", "copy_out"][..],
        ),
        (
            "[search]\nenabled = false",
            &["--sandbox", "outside"],
            &["shell", "edit"],
        ),
    ] {
        let server = ModelServer::start(vec![text("Hello.")]);
        let scratch = Scratch::on_disk(&server.base_url);
        set_policy(&scratch, policy);
        let profile = scratch.path().join("profile.toml");
        let flags = [&["--profile", profile.to_str().unwrap()], flags].concat();
        let mut halter = OnTerminal::start_with(&scratch, &flags);
        halter.written.wait_for("Type what you want done");
        halter.press("say hello\r");
        halter.written.wait_for("Hello.");
        let (ended, written) = halter.end_with(Last::Keys("\u{4}"));
        assert_eq!(ended.status.code(), Some(0), "{written:?}");
        assert_eq!(offered(&server.requests()[0].body), tools);
    }
}

#[test]
fn an_editor_that_is_not_there_changes_nothing_and_says_so() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    propose(
        &scratch,
        "2027-01-11T09:00:00Z",
        "The tests need a data base.",
    );
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[("VISUAL", "no-such-editor")]);
    halter.written.wait_for("Type what you want done");
    halter.press("/notes\r");
    halter
        .written
        .wait_for_row(PAGE_ROW + 2, "The tests need a data base.");
    halter.press("e");
    halter
        .written
        .wait_for_row(STATUS_ROW, "The note was not changed: ");
    halter.press("qFix the dates.\u{7}");
    halter
        .written
        .wait_for_row(STATUS_ROW, "Your prompt was not changed: ");
    halter.written.wait_for_row(WRITING_ROW, "Fix the dates.");
    let (ended, written) = halter.end_with(Last::Keys("\u{3}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(notes_file(&scratch).read().unwrap().waiting.len(), 1);
}

#[test]
fn a_note_that_cannot_be_kept_leaves_its_text_to_put_right() {
    let server = ModelServer::start(Vec::new());
    let scratch = Scratch::new(&server.base_url);
    propose(
        &scratch,
        "2027-01-11T09:00:00Z",
        "The tests need a data base.",
    );
    let profile = scratch.path().join("profile.toml");
    let flags = ["--profile", profile.to_str().unwrap()];
    let editor = "printf 'Two lines.\\nNot one.\\n' >";
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &[("VISUAL", editor)]);
    halter.written.wait_for("Type what you want done");
    halter.press("/notes\r");
    halter
        .written
        .wait_for_row(PAGE_ROW + 2, "The tests need a data base.");
    halter.press("e");
    let why = "The note was not changed: a note is one line, and this has more";
    halter.written.wait_for_row(STATUS_ROW, why);
    halter.written.wait_for_row(WRITING_ROW, "Not one.");
    let (ended, written) = halter.end_with(Last::Keys("\u{3}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert_eq!(notes_file(&scratch).read().unwrap().waiting.len(), 1);

    // With no home folder there is nowhere to keep a note, and its text stays too.
    let nowhere = [("HOME", ""), ("HALTER_HOME", "")];
    let flags = [&flags[..], &["--sandbox", "outside"]].concat();
    let mut halter = OnTerminal::start_with_env(&scratch, &flags, &nowhere);
    halter.written.wait_for("Type what you want done");
    halter.press("/remember Use tabs.\r");
    halter
        .written
        .wait_for_row(STATUS_ROW, "The note was not kept: ");
    halter
        .written
        .wait_for_row(WRITING_ROW, "/remember Use tabs.");
    let (ended, written) = halter.end_with(Last::Keys("\u{3}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn status_says_that_a_session_from_an_older_record_format_takes_no_checkpoints() {
    let server = ModelServer::start(vec![text("Hello.")]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let ran = output(scratch.run("Say hello.", &[]));
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    scratch.make_the_record_older();

    let id = scratch.session_id();
    let mut halter = OnTerminal::start_with(&scratch, &["--resume", &id]);
    halter.written.wait_for("Hello.");
    halter.press("/status\r");
    halter
        .written
        .wait_for_a_row("Halter can't take any, because the session's record has");
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{4}"));
    assert_eq!(ended.status.code(), Some(0), "{written:?}");
}

#[test]
fn the_pager_shows_what_a_rewind_would_change_in_each_file() {
    let command = json!({"command": "echo new > made.txt; echo '# checked' >> src/dates.py"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &command),
        text("Both files are written."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let mut halter = start_with_saving_pager(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("check the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    halter.press("/rewind\r");
    halter.written.wait_for_row(PAGE_ROW + 1, "before prompt 1");
    halter.press("\r");
    halter
        .written
        .wait_for_row(PAGE_ROW + 9, "it wasn't there before prompt");

    let before_the_pager = halter.written.seen.len();
    halter.press("d");
    halter.written.wait_for_after(PAGER_READY, before_the_pager);
    let after_the_pager = halter.written.seen.len();
    halter.press("\r");
    halter
        .written
        .wait_for_after(ENTER_ALTERNATE_SCREEN, after_the_pager);
    let (ended, written) = halter.end_with(Last::Keys("\u{1b}\u{1b}\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    let shown = fs::read_to_string(scratch.path().join("shown.txt")).expect("it was shown");
    let changes = shown.split_once("before prompt 1").expect("the title").1;
    let at = |wanted: &str| {
        let at = changes.find(wanted);
        at.unwrap_or_else(|| panic!("{wanted:?} is not in {changes:?}"))
    };
    assert!(at("made.txt") < at("new"));
    assert!(at("new") < at("src/dates.py"));
    assert!(at("src/dates.py") < at("# checked"));
    assert!(!scratch.record().contains("rewind_started"));
    assert!(scratch.workspace().join("made.txt").exists());
}

#[test]
fn slash_diff_shows_the_files_a_command_changed_and_goes_back_to_the_conversation() {
    let command = json!({"command": "echo new > made.txt; echo '# checked' >> src/dates.py"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &command),
        text("Both files are written."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("check the dates\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    let before = scratch.record();

    halter.press("/diff\r");
    halter.written.wait_for_row(PAGE_ROW + 1, "added");
    halter.written.wait_for_row(PAGE_ROW + 2, "modified");
    let made = shown_row(&halter.written.seen, PAGE_ROW + 1);
    let dates = shown_row(&halter.written.seen, PAGE_ROW + 2);
    halter.press("\u{1b}");
    halter
        .written
        .wait_for_a_row("Type what you want done next");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(made.contains("made.txt") && made.contains("+1"), "{made}");
    assert!(dates.contains("src/dates.py"), "{dates}");
    assert_eq!(scratch.record(), before);
}

#[test]
fn a_prompt_is_rewound_with_its_file_from_the_screen() {
    let command = json!({"command": "echo new > made.txt"});
    let server = ModelServer::start(vec![
        tool_call("call_1", "shell", &command),
        text("The file is made."),
    ]);
    let scratch = Scratch::with_checkpoints(&server.base_url);
    let made = scratch.workspace().join("made.txt");
    let mut halter = OnTerminal::start(&scratch);
    halter.written.wait_for("Type what you want done");
    halter.press("make a file\r");
    wait_for_the_prompts_end(&mut halter, &scratch);
    assert!(made.exists());

    halter.press("\u{1b}");
    halter.written.wait_for_row(STATUS_ROW, "again to rewind.");
    halter.press("\u{1b}");
    halter.written.wait_for_row(PAGE_ROW + 1, "before prompt 1");
    halter.press("\r");
    halter
        .written
        .wait_for_row(PAGE_ROW + 4, "it wasn't there before prompt");
    // The page takes the key once the preview has been in sight a second with no early press.
    halter.press_every(RETURN_PAUSE, "\r", || {
        scratch.record().contains("rewind_started")
    });
    halter.written.wait_until("the rewind's end", || {
        scratch.record().contains("\"rewound\"")
    });
    halter
        .written
        .wait_for_a_row("Rewound to before prompt 1. Halter deleted 1 file.");
    // The prompt is back in the writing area, so it is cleared before the key that quits.
    halter.press("\u{3}");
    let (ended, written) = halter.end_with(Last::Keys("\u{4}"));

    assert_eq!(ended.status.code(), Some(0), "{written:?}");
    assert!(!made.exists());
    let printed = printed_after_the_screen(&written);
    assert!(
        printed.contains("Rewound to before prompt 1."),
        "{printed:?}"
    );
    assert!(!printed.contains("The file is made."), "{printed:?}");
}
