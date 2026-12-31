//! The hidden mode that looks at the commits of a push. Halter starts it in a sandbox of its own,
//! writes what to look at as JSON on its standard input and reads the answer as JSON on its standard
//! output.

use std::io::{self, Write};
use std::process::ExitCode;

use halter_core::push::look::{PushQuestion, PushRequest, look_at_push, look_at_remote};

/// Looks at the one push it is given. When it cannot answer, the reason goes to standard error, which
/// Halter shows.
pub(crate) fn push_entry() -> ExitCode {
    let answered = serde_json::from_reader(io::stdin().lock())
        .map_err(|error| format!("the request cannot be read: {error}"))
        .and_then(|request: PushRequest| {
            let answer = match &request.about {
                PushQuestion::Remote { name } => {
                    serde_json::to_string(&look_at_remote(&request, name))
                }
                PushQuestion::Commits {
                    branch,
                    on_the_server,
                } => serde_json::to_string(&look_at_push(&request, branch, on_the_server)),
            };
            let answer =
                answer.map_err(|error| format!("the answer cannot be written: {error}"))?;
            writeln!(io::stdout(), "{answer}")
                .map_err(|error| format!("the answer cannot be written: {error}"))
        });
    match answered {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // There is nowhere else to say it if standard error is gone too.
            let _ = writeln!(io::stderr(), "{problem}");
            ExitCode::FAILURE
        }
    }
}
