//! The hidden mode that looks at the settings and hooks of the project's Git repositories inside the
//! session's sandbox. Halter starts it in the workspace around each command.

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::SystemTime;

use halter_core::nested_git::serve_watch::serve_watch;

/// Takes the one step it is given on standard input and answers on standard output. When it cannot,
/// the reason goes to standard error, which Halter shows.
pub(crate) fn git_watch_entry() -> ExitCode {
    let served = serve_watch(
        Path::new("."),
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
        SystemTime::now(),
    );
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // There is nowhere else to say it if standard error is gone too.
            let _ = writeln!(io::stderr(), "{problem}");
            ExitCode::FAILURE
        }
    }
}
