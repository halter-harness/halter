//! `halter mcp`: runs each of its commands until it ends or the user stops it.

use std::io::{self, IsTerminal};

use crate::exit::Outcome;
use crate::mcp_list::list;
use crate::mcp_review::review;
use crate::own_runtime::wait_here;
use crate::signals::Signals;
use crate::typed_answer::print;

/// The width of a page where nothing says how wide the terminal is.
const USUAL_WIDTH: usize = 80;

/// The widest page. Longer lines are hard to read.
const MOST_WIDTH: usize = 100;

/// The narrowest page that is laid out for. A narrower terminal breaks the lines itself.
const LEAST_WIDTH: usize = 30;

/// How a command ended: the last page to print, and the outcome.
pub(crate) type Ending = (String, Outcome);

/// Lists the servers of the policy file.
pub(crate) fn mcp() -> Outcome {
    unless_stopped(list(width()), "stopped")
}

/// Lets the user look at a server and approve it.
pub(crate) fn mcp_review(name: &str) -> Outcome {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        let why = "halter mcp review asks questions, so it needs a terminal and no pipe";
        return Outcome::CannotRun(why.to_owned());
    }
    unless_stopped(review(name, width()), "stopped, and nothing was approved")
}

/// Runs `command` to its end, or until a signal asks to stop or the terminal goes away. Then it is
/// dropped, which ends the server it runs and removes its folders, and the outcome says `stopped`.
fn unless_stopped(
    command: impl Future<Output = Result<Ending, Outcome>>,
    stopped: &str,
) -> Outcome {
    let ended = wait_here(async {
        let mut signals = Signals::listen_with_hang_up().map_err(Outcome::CannotRun)?;
        tokio::select! {
            // A signal that came while a step kept this thread busy stops the next step.
            biased;
            _ = signals.next() => {
                // The last line starts on a line of its own, if there is a terminal left.
                let _ = print("\n");
                Err(Outcome::CannotRun(stopped.to_owned()))
            }
            ended = command => ended,
        }
    });
    let ended = ended.map_err(Outcome::CannotRun).flatten();
    let ended = ended.and_then(|(text, outcome)| print(&text).map(|()| outcome));
    ended.unwrap_or_else(|problem| problem)
}

fn width() -> usize {
    let size = ratatui::crossterm::terminal::size();
    let width = size.map_or(USUAL_WIDTH, |(columns, _)| usize::from(columns));
    width.clamp(LEAST_WIDTH, MOST_WIDTH)
}
