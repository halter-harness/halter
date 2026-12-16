//! The UI's own thread: takes the session's events and the keys pressed, passes on what the keys
//! ask for, and redraws when something changed.

use std::io;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use halter_core::clock::Clock;
use halter_core::session::Event;
use ratatui::crossterm::event::{self, Event as TerminalEvent};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use tokio::sync::mpsc::Sender;

use crate::ui::screen::{Facts, Look, draw};
use crate::ui::state::{Action, Activity, State};
use crate::ui::terminal::Screen;

/// The shortest time between two frames, so the screen redraws at most 30 times a second.
const FRAME: Duration = Duration::from_millis(33);

/// How often the counter of a model call that has sent nothing back moves on.
const TICK: Duration = Duration::from_secs(1);

/// Runs the screen until the session has ended, which is when `events` closes.
///
/// Keys go to the state, and what they ask of the session goes to `actions`. The screen never
/// waits on the session, and the session never waits on the screen. Returns the error of a
/// terminal that failed, as one that was closed does.
pub(crate) fn run_screen(
    screen: &mut Screen,
    facts: &Facts,
    look: &Look,
    clock: &impl Clock,
    events: &Receiver<Event>,
    actions: &Sender<Action>,
) -> io::Result<()> {
    let mut state = State::new();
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
        let ticking = matches!(state.activity, Activity::Waiting(_)) && since_frame >= TICK;
        if (changed || ticking) && since_frame >= FRAME {
            execute!(screen.backend_mut(), BeginSynchronizedUpdate)?;
            screen.draw(|frame| draw(frame, &mut state, facts, look, now))?;
            execute!(screen.backend_mut(), EndSynchronizedUpdate)?;
            changed = false;
            last_frame = Some(now);
        }
        if event::poll(FRAME)? {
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
                TerminalEvent::Resize(..)
                | TerminalEvent::FocusGained
                | TerminalEvent::FocusLost
                | TerminalEvent::Mouse(_) => {}
            }
        }
    }
}

/// The time from `then` to `now`, or none when the clock went back.
fn since(then: jiff::Timestamp, now: jiff::Timestamp) -> Duration {
    Duration::try_from(now.duration_since(then)).unwrap_or_default()
}
