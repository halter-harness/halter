//! Takes the terminal over for the screen, and gives it back the same way on every way out.

use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Stdout, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use nix::fcntl::OFlag;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::unistd::ttyname;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::style::ResetColor;
use ratatui::crossterm::terminal::{
    Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{Command, cursor, execute};

use crate::ui::background::{self, Shade};

/// Whether Halter has taken the alternate screen and not yet given it back, so its last frame
/// is still there to wipe.
static ON_ALTERNATE_SCREEN: AtomicBool = AtomicBool::new(false);

/// Notes where the cursor is, and says there what the terminal waits for until the first screen is
/// ready. It ends no line, since that would scroll a terminal whose last line this is, and the
/// noted place would then lie below the words.
const GETTING_READY: &str = "\u{1b}7Getting the session ready";

/// Goes back to the noted place and wipes all from there on, which is the words and what the user
/// typed meanwhile. After an Enter on the terminal's last line the words stay, and nothing older
/// is wiped.
const WIPE_FROM_THERE: &str = "\u{1b}8\u{1b}[J";

/// The terminal, drawn on through standard output.
pub(crate) type Screen = Terminal<CrosstermBackend<Stdout>>;

/// Who gets the mouse while the screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mouse {
    /// Halter takes it, so the wheel scrolls the conversation. Dragging then selects text only
    /// while the terminal's own bypass key is held.
    Taken,
    /// The terminal keeps it, so dragging selects text and the wheel does what the terminal
    /// makes of it.
    LeftToTerminal,
}

/// Says on the normal screen that the session is being made ready.
pub(crate) fn say_getting_ready() {
    write_at_once(GETTING_READY);
}

/// Takes that away again, with all that was written since.
pub(crate) fn wipe_getting_ready() {
    write_at_once(WIPE_FROM_THERE);
}

fn write_at_once(text: &str) {
    let mut out = io::stdout();
    // A terminal that takes no text fails again as the screen is taken, which reports it.
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// Switches to the alternate screen in raw mode with pasted text marked, focus changes reported
/// and the mouse taken as asked, and makes a panic put the terminal back before its message is
/// printed.
///
/// On failure the terminal is put back before the error is returned.
pub(crate) fn take_over(mouse: Mouse) -> io::Result<Screen> {
    restore_on_panic();
    let taken = take_back(mouse).and_then(|()| Terminal::new(CrosstermBackend::new(io::stdout())));
    if taken.is_err() {
        give_back();
    }
    taken
}

/// Takes the terminal again after it was given back for a while, as for the pager: the
/// alternate screen, raw mode, marked pastes, keys told apart, focus reported and the mouse as
/// asked. The caller redraws every cell afterwards, since the alternate screen may hold anything
/// by then.
pub(crate) fn take_back(mouse: Mouse) -> io::Result<()> {
    // A terminal that can tell keys apart then sends Shift with Enter as its own key, and each
    // Esc as a whole sequence, so two quick presses are never read as one. Terminals that
    // cannot pass over the request.
    let keys_told_apart =
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES);
    // Set before the screen is taken, so a way out part way through still wipes what was drawn.
    ON_ALTERNATE_SCREEN.store(true, Ordering::SeqCst);
    enable_raw_mode()
        .and_then(|()| {
            execute!(
                io::stdout(),
                EnterAlternateScreen,
                keys_told_apart,
                EnableBracketedPaste,
                EnableFocusChange
            )
        })
        .and_then(|()| match mouse {
            Mouse::Taken => execute!(io::stdout(), EnableMouseCapture),
            Mouse::LeftToTerminal => Ok(()),
        })
}

/// Turns raw mode on and asks the terminal for its background, waiting up to `wait` for each
/// piece of the answer. A background that the terminal doesn't give is taken as dark, the most
/// common.
///
/// Raw mode stays on, for `take_over` to follow at once. A terminal that can't be asked fails
/// there too, which reports it.
pub(crate) fn ask_background(wait: Duration) -> Shade {
    enable_raw_mode()
        .and_then(|()| background::ask(io::stdin().as_fd(), &mut io::stdout(), wait))
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Puts the terminal back as it was found: gives the mouse back, stops marking pasted text,
/// reporting focus and telling keys apart, clears and leaves the alternate screen, turns raw
/// mode off and shows the cursor.
///
/// Every way out calls this: a quit, a panic, and the signals that end Halter. It is safe to
/// call more than once and from any thread, and it carries on past a step that fails, since a
/// terminal that is gone cannot be put back anyway.
pub(crate) fn give_back() {
    let mut out = io::stdout();
    // Each step is tried even when one before it failed, so as much as possible is undone.
    let _ = execute!(out, DisableMouseCapture);
    let _ = execute!(out, DisableBracketedPaste);
    let _ = execute!(out, DisableFocusChange);
    // Terminals keep these settings per screen, so this undoes the alternate screen's own. A
    // second call comes after the alternate screen is left, where a shell that runs a program
    // has already taken its own settings off.
    let _ = execute!(out, PopKeyboardEnhancementFlags);
    let _ =
        out.write_all(leave_codes(ON_ALTERNATE_SCREEN.swap(false, Ordering::SeqCst)).as_bytes());
    let _ = execute!(out, cursor::Show);
    let _ = out.flush();
    let _ = disable_raw_mode();
}

/// Puts the terminal back as far as it can without waiting on it, then writes Halter's
/// `last_line` to standard error, for leaving at once.
///
/// A terminal that has stopped reading holds the screen's own writes, and anything written
/// behind them through standard output would wait for ever. So this turns raw mode off, which
/// is a setting and not output, and writes through handles of its own that never wait more
/// than a moment. What a full terminal cannot take is dropped.
pub(crate) fn give_back_at_once(last_line: &str) {
    let _ = disable_raw_mode();
    write_to_terminal_without_waiting(io::stdout().as_fd(), &give_back_codes());
    let line = format!("halter: {last_line}\n");
    if io::stderr().is_terminal() {
        write_to_terminal_without_waiting(io::stderr().as_fd(), &line);
    } else {
        // A file or a pipe takes the line at once, as it always has.
        let _ = io::stderr().write_all(line.as_bytes());
    }
}

/// Writes `text` to the terminal on `output` through a handle of its own that doesn't block,
/// so the setting of `output`, which other programs share, stays as it is. Nothing is written
/// when the terminal can't be opened again by its name.
fn write_to_terminal_without_waiting(output: BorrowedFd, text: &str) {
    let Ok(name) = ttyname(output) else {
        return;
    };
    let flags = OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
    if let Ok(mut terminal) = OpenOptions::new()
        .write(true)
        .custom_flags(flags.bits())
        .open(name)
    {
        write_without_waiting(
            &mut terminal,
            text.as_bytes(),
            PollTimeout::from(ROOM_WAIT_MILLISECONDS),
        );
    }
}

/// The codes that put the terminal back, after one that ends any code the screen's last write
/// left half written.
fn give_back_codes() -> String {
    // CAN ends an escape code part way, so the codes after it are read as written.
    let mut codes = String::from("\u{18}");
    // Writing into a string cannot fail.
    let _ = DisableMouseCapture.write_ansi(&mut codes);
    let _ = DisableBracketedPaste.write_ansi(&mut codes);
    let _ = DisableFocusChange.write_ansi(&mut codes);
    let _ = PopKeyboardEnhancementFlags.write_ansi(&mut codes);
    codes.push_str(&leave_codes(
        ON_ALTERNATE_SCREEN.swap(false, Ordering::SeqCst),
    ));
    let _ = cursor::Show.write_ansi(&mut codes);
    codes
}

/// The codes that leave the alternate screen, wiping it first when `on_alternate_screen`.
///
/// A terminal set to draw the alternate screen on the normal one, as tmux can be, would keep the
/// last frame above whatever comes next. The wipe takes every line below the top one, then the
/// top one: such a terminal can save a clear of the whole screen into its scrollback, and does
/// not save these. Once the screen
/// has been left, a wipe would take the normal screen's text, such as the printed conversation,
/// so it comes only while Halter still holds the alternate screen.
fn leave_codes(on_alternate_screen: bool) -> String {
    let mut codes = String::new();
    // Writing into a string cannot fail.
    if on_alternate_screen {
        let _ = ResetColor.write_ansi(&mut codes);
        let _ = cursor::MoveTo(0, 1).write_ansi(&mut codes);
        let _ = Clear(ClearType::FromCursorDown).write_ansi(&mut codes);
        let _ = cursor::MoveTo(0, 0).write_ansi(&mut codes);
        let _ = Clear(ClearType::CurrentLine).write_ansi(&mut codes);
    }
    let _ = LeaveAlternateScreen.write_ansi(&mut codes);
    codes
}

/// How long a write to a full terminal waits for room each time.
const ROOM_WAIT_MILLISECONDS: u8 = 100;

/// How many times a write to a full terminal waits for room before the rest is dropped. Another
/// thread blocked in a write to the same terminal can keep it full, room or not, so the waits
/// are counted and not only timed.
const ROOM_WAITS: usize = 3;

/// Writes `bytes` to `terminal`, which doesn't block, waiting up to `room_wait` each time it is
/// full, and a few times at most. Whatever is left then, or when the write fails, is dropped.
fn write_without_waiting(terminal: &mut File, mut bytes: &[u8], room_wait: PollTimeout) {
    let mut waits_left = ROOM_WAITS;
    while !bytes.is_empty() {
        match terminal.write(bytes) {
            Ok(0) => return,
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let mut room = [PollFd::new(terminal.as_fd(), PollFlags::POLLOUT)];
                if waits_left == 0 || !matches!(poll(&mut room, room_wait), Ok(1..)) {
                    return;
                }
                waits_left -= 1;
            }
            Err(_) => return,
        }
    }
}

/// Makes a panic put the terminal back before the panic's own message is printed, so the
/// message lands on the normal screen and the terminal is usable afterwards.
fn restore_on_panic() {
    let print_panic = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        give_back();
        print_panic(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use nix::pty::openpty;
    use nix::sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr};

    use super::*;

    /// A raw terminal and a handle to it that doesn't block, as leaving at once opens.
    fn raw_terminal() -> (File, File) {
        let pty = openpty(None, None).unwrap();
        let mut settings = tcgetattr(&pty.slave).unwrap();
        cfmakeraw(&mut settings);
        tcsetattr(&pty.slave, SetArg::TCSANOW, &settings).unwrap();
        let writer = OpenOptions::new()
            .write(true)
            .custom_flags((OFlag::O_NONBLOCK | OFlag::O_NOCTTY).bits())
            .open(ttyname(&pty.slave).unwrap())
            .unwrap();
        (File::from(pty.master), writer)
    }

    #[test]
    fn leaving_at_once_ends_any_code_then_puts_the_terminal_back() {
        let bytes = give_back_codes();

        assert!(bytes.starts_with('\u{18}'), "{bytes:?}");
        let leave = bytes
            .find("\u{1b}[?1049l")
            .expect("leaves the alternate screen");
        let mouse = bytes.find("\u{1b}[?1000l").expect("gives the mouse back");
        let cursor = bytes.find("\u{1b}[?25h").expect("shows the cursor");
        assert!(mouse < leave && leave < cursor, "{bytes:?}");
    }

    #[test]
    fn the_alternate_screen_is_wiped_from_the_top_only_while_halter_holds_it() {
        assert_eq!(
            leave_codes(true),
            "\u{1b}[0m\u{1b}[2;1H\u{1b}[J\u{1b}[1;1H\u{1b}[2K\u{1b}[?1049l"
        );
        assert_eq!(leave_codes(false), "\u{1b}[?1049l");
    }

    #[test]
    fn a_terminal_with_room_gets_every_byte() {
        let (mut reader, mut writer) = raw_terminal();

        write_without_waiting(&mut writer, b"all of it", PollTimeout::ZERO);

        let mut read = [0; 9];
        reader.read_exact(&mut read).unwrap();
        assert_eq!(&read, b"all of it");
    }

    #[test]
    fn a_full_terminal_drops_what_it_cannot_take_instead_of_waiting() {
        let (_reader, mut writer) = raw_terminal();
        let block = [b'x'; 1024];
        while writer.write(&block).is_ok() {}
        // A terminal with less room than a block left can still take single bytes.
        while writer.write(b"x").is_ok() {}

        write_without_waiting(&mut writer, b"the rest", PollTimeout::ZERO);
    }
}
