//! Asks the user a question on the terminal and reads the line they type.

use std::io::{self, Write};

use nix::sys::termios::{FlushArg, tcflush};

use crate::exit::Outcome;
use crate::own_runtime::aside;

/// Prints `page` and reads the line that answers it, in small letters. It is empty when no more
/// can come. Keys that were pressed before the page was there don't count, so nobody says yes to
/// what they have not seen.
pub(crate) async fn ask(page: &str) -> Result<String, Outcome> {
    // A terminal that can't forget them is one that has gone, and then there is no answer either.
    let _ = tcflush(io::stdin(), FlushArg::TCIFLUSH);
    print(page)?;
    let read = aside(|| {
        let mut line = String::new();
        io::stdin().read_line(&mut line).map(|_| line)
    });
    let line = read
        .await
        .map_err(Outcome::Bug)?
        .map_err(|error| Outcome::CannotRun(format!("cannot read from the terminal: {error}")))?;
    if !line.ends_with('\n') {
        print("\n")?;
    }
    // An empty line sets the next page apart.
    print("\n")?;
    Ok(line.trim().to_lowercase())
}

/// Writes `text` to standard output.
pub(crate) fn print(text: &str) -> Result<(), Outcome> {
    let mut out = io::stdout().lock();
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    written.map_err(|error| Outcome::CannotRun(format!("cannot write to standard output: {error}")))
}

/// Whether an answer is a yes.
pub(crate) fn is_yes(answer: &str) -> bool {
    matches!(answer, "y" | "yes")
}
