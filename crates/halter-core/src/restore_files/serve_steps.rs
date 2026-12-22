//! The restore mode's side of the pipe: reads one step at a time, takes it and answers it.

use std::io::{BufRead, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::restore_files::RestoreStep;
use crate::restore_files::restorer::Restorer;

/// What the restore mode is asked, as one line of JSON.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case")]
pub(crate) enum RestoreRequest {
    /// Take a step.
    Take {
        step: RestoreStep,
        /// How many bytes of contents follow the line.
        bytes: usize,
    },
    /// Flush the changes to disk and end.
    Finish,
}

/// Takes each step read from `input` in `workspace`, and writes its outcome to `output` as one
/// line of JSON before it reads the next. Asked to finish, it flushes the changes to disk, writes
/// `null` and returns.
///
/// Fails with the reason when a request cannot be read, as when Halter has died, or an answer
/// cannot be written. The steps answered by then are taken, and the restore can be run again to
/// finish it.
pub fn serve_steps(
    workspace: &Path,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<(), String> {
    let mut restorer = Restorer::new(workspace)
        .map_err(|error| format!("the workspace cannot be opened: {error}"))?;
    let mut line = String::new();
    loop {
        line.clear();
        input
            .read_line(&mut line)
            .map_err(|error| format!("the next step cannot be read: {error}"))?;
        let request = serde_json::from_str(&line)
            .map_err(|error| format!("the next step cannot be understood: {error}"))?;
        let RestoreRequest::Take { step, bytes } = request else {
            break;
        };
        let mut contents = vec![0; bytes];
        input
            .read_exact(&mut contents)
            .map_err(|error| format!("the step's contents cannot be read: {error}"))?;
        answer(output, &restorer.take(&step, &contents))?;
    }
    restorer
        .finish()
        .map_err(|error| format!("the changes cannot be flushed to disk: {error}"))?;
    answer(output, &())
}

fn answer(output: &mut impl Write, answer: &impl Serialize) -> Result<(), String> {
    let mut line = serde_json::to_vec(answer).map_err(|error| error.to_string())?;
    line.push(b'\n');
    output
        .write_all(&line)
        .and_then(|()| output.flush())
        .map_err(|error| format!("the answer cannot be sent: {error}"))
}
