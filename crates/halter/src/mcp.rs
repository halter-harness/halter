//! `halter mcp`: prints its pages and takes the answers from the terminal.

use std::io::{self, IsTerminal, Write};

use nix::sys::termios::{FlushArg, tcflush};

use crate::exit::Outcome;
use crate::mcp_list::list;
use crate::mcp_review::{STOPPED, review};
use crate::own_runtime::wait_here;
use crate::signals::Signals;

/// The width of a page where nothing says how wide the terminal is.
const USUAL_WIDTH: usize = 80;

/// The widest page. Longer lines are hard to read.
const MOST_WIDTH: usize = 100;

/// The narrowest page that is laid out for. A narrower terminal breaks the lines itself.
const LEAST_WIDTH: usize = 30;

/// Lists the servers of the policy file.
pub(crate) fn mcp() -> Outcome {
    let listed = list(width());
    listed.map_or_else(|problem| problem, |(text, outcome)| ended(&text, outcome))
}

/// Lets the user look at a server and approve it.
pub(crate) fn mcp_review(name: &str) -> Outcome {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        let why = "halter mcp review asks questions, so it needs a terminal and no pipe";
        return Outcome::CannotRun(why.to_owned());
    }
    let reviewed = review(name, width(), &mut ask);
    reviewed.map_or_else(|problem| problem, |(text, outcome)| ended(&text, outcome))
}

fn ended(text: &str, outcome: Outcome) -> Outcome {
    print(text).map_or_else(|problem| problem, |()| outcome)
}

fn print(text: &str) -> Result<(), Outcome> {
    let mut out = io::stdout().lock();
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    written.map_err(|error| Outcome::CannotRun(format!("cannot write to standard output: {error}")))
}

fn width() -> usize {
    let size = ratatui::crossterm::terminal::size();
    let width = size.map_or(USUAL_WIDTH, |(columns, _)| usize::from(columns));
    width.clamp(LEAST_WIDTH, MOST_WIDTH)
}

/// Prints `page` and reads the line that answers it, in small letters. Keys that were pressed
/// before the page was there don't count, so nobody says yes to what they have not seen.
fn ask(page: &str) -> Result<String, Outcome> {
    let answered = wait_here(async {
        let mut signals = Signals::listen().map_err(Outcome::CannotRun)?;
        // A terminal that can't forget them is one that has gone, and then there is no answer
        // either.
        let _ = tcflush(io::stdin(), FlushArg::TCIFLUSH);
        print(page)?;
        tokio::select! {
            line = typed_line() => line,
            _ = signals.next() => {
                // The last line starts on a line of its own.
                print("\n")?;
                Err(Outcome::CannotRun(STOPPED.to_owned()))
            }
        }
    });
    let line = answered.map_err(Outcome::CannotRun)??;
    if !line.ends_with('\n') {
        print("\n")?;
    }
    // An empty line sets the next page apart.
    print("\n")?;
    Ok(line.trim().to_lowercase())
}

/// The next line of the terminal, or what there is of it once no more can come.
async fn typed_line() -> Result<String, Outcome> {
    let (send, answer) = tokio::sync::oneshot::channel();
    // On a thread of its own, which a stop leaves behind: nothing ends a wait for a key.
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = io::stdin().read_line(&mut line).map(|_| line);
        // Nobody listens any more after a stop.
        let _ = send.send(read);
    });
    let line = answer
        .await
        .map_err(|error| Outcome::Bug(error.to_string()))?;
    line.map_err(|error| Outcome::CannotRun(format!("cannot read from the terminal: {error}")))
}
