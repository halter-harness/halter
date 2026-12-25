//! The two steps of a watch over the repositories, which the halter binary's hidden mode takes in
//! the session's sandbox: a look before a command, and the undo after it.

use std::io::{Read, Write};
use std::path::Path;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::WatchedPlaces;
use super::folders::search;
use super::known_folders::KnownFolder;
use super::search_memory::{SearchMemory, Since};
use super::state::Repositories;
use crate::workspace_path::WorkspacePath;

/// What the hidden mode is asked for. Halter keeps what the look found while the command runs, out
/// of the command's reach.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchRequest {
    /// What to do.
    pub step: WatchStep,
    /// Where to look.
    pub places: WatchedPlaces,
    /// What the step before this one saw at the same places, with all that changed since. None to
    /// look everywhere.
    pub since: Option<Since>,
    /// What an earlier step at these places said of folders with many names. A step that looks
    /// everywhere makes use of it too.
    pub known: Vec<KnownFolder>,
}

/// One step of the watch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchStep {
    /// Look at the repositories. The answer is what is there, as [`Repositories`].
    Look,
    /// Look again and take away what is new since the look that found these, and could start a
    /// program. The answer is the [`GitFindings`](super::GitFindings).
    Undo(Repositories),
}

/// What the hidden mode says when a step is done.
#[derive(Debug, Serialize, Deserialize)]
pub struct Watched<A> {
    /// The answer of the step.
    pub answer: A,
    /// What it saw, for the next one. None when that one has to look everywhere.
    pub seen: Option<SearchMemory>,
    /// Every link in the workspace, after a step that looked everywhere. After another one they are
    /// the same as before it.
    pub links: Option<Vec<WorkspacePath>>,
    /// The folders with many names that the next one need not read again while they are as they are.
    pub known: Vec<KnownFolder>,
}

/// Takes the one step that `input` asks for in the workspace, and writes what it [`Watched`] on
/// `output`, both as JSON. `now` is the time on the computer's clock.
///
/// Fails with the reason when the request can't be read, or the workspace can't be found, and
/// then nothing was done, or when the answer can't be written.
pub fn serve_watch(
    workspace: &Path,
    input: &mut impl Read,
    output: &mut impl Write,
    now: SystemTime,
) -> Result<(), String> {
    let request: WatchRequest = serde_json::from_reader(input)
        .map_err(|error| format!("the request cannot be read: {error}"))?;
    let WatchRequest {
        places,
        since,
        step,
        known,
    } = request;
    let mut found = search(workspace, &places, since.as_ref(), known, now)
        .map_err(|error| format!("the workspace cannot be found: {error}"))?;
    let (seen, links) = (found.memory.take(), found.links.take());
    let known = std::mem::take(&mut found.known);
    match step {
        WatchStep::Look => {
            let answer = Repositories::look(found, &places);
            send(
                output,
                &Watched {
                    answer,
                    seen,
                    links,
                    known,
                },
            )
        }
        WatchStep::Undo(before) => {
            let answer = before.undo_what_is_new(found, workspace, &places);
            send(
                output,
                &Watched {
                    answer,
                    seen,
                    links,
                    known,
                },
            )
        }
    }
}

fn send(output: &mut impl Write, answer: &impl Serialize) -> Result<(), String> {
    let mut line = serde_json::to_vec(answer).map_err(|error| error.to_string())?;
    line.push(b'\n');
    output
        .write_all(&line)
        .and_then(|()| output.flush())
        .map_err(|error| format!("the answer cannot be sent: {error}"))
}
