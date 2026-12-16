//! The UI's own thread: takes the session's events and the keys pressed, passes on what the keys
//! ask for, and redraws when something changed.

use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::session::Event;
use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use ratatui::crossterm::event::{self, Event as TerminalEvent};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use tokio::sync::mpsc::Sender;

use crate::ui::screen::{Facts, Look, draw};
use crate::ui::state::{Action, State};
use crate::ui::terminal::Screen;

/// The shortest time between two frames, so the screen redraws at most 30 times a second.
const FRAME: Duration = Duration::from_millis(33);

/// How often the counter of a model call that has sent nothing back moves on.
const TICK: Duration = Duration::from_secs(1);

/// Runs the screen until the session has ended, which is when `events` closes, and leaves in
/// `state` what the screen showed last.
///
/// Keys go to the state, and what they ask of the session goes to `actions`. The screen never
/// waits on the session, and the session never waits on the screen. Returns the error of a
/// terminal that failed, as one that was closed does.
pub(crate) fn run_screen(
    screen: &mut Screen,
    state: &mut State,
    facts: &Facts,
    look: &Look,
    clock: &impl Clock,
    events: &Receiver<Event>,
    actions: &Sender<Action>,
) -> io::Result<()> {
    let mut changed = true;
    let mut last_frame = None;
    loop {
        loop {
            match events.try_recv() {
                Ok(event) => {
                    state.take_event(event);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        let now = clock.now();
        let since_frame = last_frame.map_or(Duration::MAX, |then| since(then, now));
        let ticking = state.counting() && since_frame >= TICK;
        if (changed || ticking) && since_frame >= FRAME {
            execute!(screen.backend_mut(), BeginSynchronizedUpdate)?;
            screen.draw(|frame| draw(frame, state, facts, look, now))?;
            execute!(screen.backend_mut(), EndSynchronizedUpdate)?;
            changed = false;
            last_frame = Some(now);
        }
        wait_for_the_terminal(io::stdin().as_fd(), FRAME)?;
        // Keys that came are read, and so is a change of the window's size, which comes as a
        // signal and not as input.
        while event::poll(Duration::ZERO)? {
            changed = true;
            match event::read()? {
                TerminalEvent::Key(key) => {
                    if let Some(action) = state.take_key(key) {
                        // The send fails only once the session has ended, and then `events`
                        // closes too.
                        let _ = actions.blocking_send(action);
                    }
                }
                TerminalEvent::Paste(text) => state.take_paste(&text),
                TerminalEvent::Mouse(mouse) => state.take_mouse(mouse),
                TerminalEvent::Resize(..)
                | TerminalEvent::FocusGained
                | TerminalEvent::FocusLost => {}
            }
        }
    }
}

/// Waits up to `most` for input on the terminal. Fails once the terminal has hung up, as when
/// its window was closed.
///
/// The terminal library reads a hung-up terminal over and over without returning, so this
/// checks first, and the library is only asked once there is something to read.
fn wait_for_the_terminal(input: BorrowedFd, most: Duration) -> io::Result<()> {
    let mut watched = [PollFd::new(input, PollFlags::POLLIN)];
    let timeout = PollTimeout::try_from(most).unwrap_or(PollTimeout::MAX);
    match poll(&mut watched, timeout) {
        Ok(_) | Err(Errno::EINTR) => {}
        Err(error) => return Err(error.into()),
    }
    let hung_up = PollFlags::POLLHUP | PollFlags::POLLERR | PollFlags::POLLNVAL;
    if watched[0]
        .revents()
        .is_some_and(|events| events.intersects(hung_up))
    {
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "the terminal has hung up",
        ));
    }
    Ok(())
}

/// The time from `then` to `now`, or none when the clock went back.
fn since(then: jiff::Timestamp, now: jiff::Timestamp) -> Duration {
    Duration::try_from(now.duration_since(then)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::Write;

    use nix::pty::openpty;

    use super::*;

    #[test]
    fn a_terminal_whose_window_has_gone_is_reported() {
        let pty = openpty(None, None).expect("the machine has pseudo-terminals");
        drop(pty.master);

        let waited = wait_for_the_terminal(pty.slave.as_fd(), Duration::ZERO);

        assert_eq!(
            waited.map_err(|error| error.kind()),
            Err(io::ErrorKind::BrokenPipe)
        );
    }

    #[test]
    fn a_terminal_that_is_still_there_is_fine_with_or_without_input() {
        let pty = openpty(None, None).expect("the machine has pseudo-terminals");
        assert!(wait_for_the_terminal(pty.slave.as_fd(), Duration::ZERO).is_ok());

        let mut keyboard = File::from(pty.master);
        keyboard
            .write_all(b"x\n")
            .expect("the terminal takes input");
        assert!(wait_for_the_terminal(pty.slave.as_fd(), Duration::ZERO).is_ok());
    }
}
