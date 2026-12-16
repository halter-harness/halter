//! Takes the terminal over for the screen, and gives it back the same way on every way out.

use std::io::{self, Stdout, Write};
use std::os::fd::AsFd;
use std::panic;
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{cursor, execute};

use crate::ui::background::{self, Shade};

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
/// reporting focus and telling keys apart, leaves the alternate screen, turns raw mode off and
/// shows the cursor.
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
    let _ = execute!(out, LeaveAlternateScreen);
    let _ = execute!(out, cursor::Show);
    let _ = out.flush();
    let _ = disable_raw_mode();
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
