//! The hidden mode that puts files of the workspace back inside the session's sandbox. Halter
//! starts it in the workspace, writes one step at a time on its standard input and reads each
//! step's outcome on its standard output.

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use halter_core::restore_files::serve_steps::serve_steps;

/// Takes the steps it is given until it is asked to finish. When it cannot go on, the reason
/// goes to standard error, which Halter shows.
pub(crate) fn restore_entry() -> ExitCode {
    let served = serve_steps(
        Path::new("."),
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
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
