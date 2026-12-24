//! The two steps of a watch over the repositories, which the halter binary's hidden mode takes in
//! the session's sandbox: a look before a command, and the undo after it.

use std::io::{self, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::WatchedPlaces;
use super::state::Repositories;

/// What the hidden mode is asked for. Halter keeps what the look found while the command runs, out
/// of the command's reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchRequest {
    /// Look at the repositories. The answer is what is there, as [`Repositories`].
    Look(WatchedPlaces),
    /// Look again and take away what is new and could start a program. The answer is the
    /// [`GitFindings`](super::GitFindings).
    Undo {
        /// The places of the look.
        places: WatchedPlaces,
        /// What the look found.
        before: Repositories,
    },
}

/// Takes the one step that `input` asks for in the workspace, and writes the answer on `output`,
/// both as JSON.
///
/// Fails with the reason when the request can't be read, or the workspace can't be found, and
/// then nothing was done, or when the answer can't be written.
pub fn serve_watch(
    workspace: &Path,
    input: &mut impl Read,
    output: &mut impl Write,
) -> Result<(), String> {
    let request: WatchRequest = serde_json::from_reader(input)
        .map_err(|error| format!("the request cannot be read: {error}"))?;
    match request {
        WatchRequest::Look(places) => answer(
            output,
            &Repositories::look(workspace, &places).map_err(|error| not_searched(&error))?,
        ),
        WatchRequest::Undo { places, before } => {
            let findings = before.undo_what_is_new(workspace, &places);
            answer(output, &findings.map_err(|error| not_searched(&error))?)
        }
    }
}

fn not_searched(error: &io::Error) -> String {
    format!("the workspace cannot be found: {error}")
}

fn answer(output: &mut impl Write, answer: &impl Serialize) -> Result<(), String> {
    let mut line = serde_json::to_vec(answer).map_err(|error| error.to_string())?;
    line.push(b'\n');
    output
        .write_all(&line)
        .and_then(|()| output.flush())
        .map_err(|error| format!("the answer cannot be sent: {error}"))
}
