//! Runs one step of an edit, or a read of script files, in the session's sandbox, through the
//! halter binary's edit mode.
//!
//! The edit mode reads the request on standard input and writes its reply on standard output.
//! The operating system applies the sandbox's file rules to every read and write it makes, so
//! an edit cannot reach a path a command could not, even when a folder on the way is swapped
//! for a link while the edit runs.

use tokio::process::Command;

use super::entry_process::{NoAnswer, ask_once};
use crate::tool::edit_step::{EditReply, EditRequest, EditStep, EntryRequest};
use crate::tool::script_read::{ReadScripts, ScriptRequest};

/// Takes the step `request` asks for with `program`, a command that starts the edit mode in
/// the sandbox.
///
/// A program that cannot start has changed nothing, so a plan or a write is refused. Once it
/// has started, a plan that gives no reply is refused too, since planning writes nothing, but
/// a write or a landing check that gives none leaves the file's state unknown.
pub(super) async fn take_step(program: Command, request: &EditRequest) -> EditReply {
    match ask_once(program, &EntryRequest::Edit(request.clone())).await {
        Ok(reply) => reply,
        Err(NoAnswer::NotStarted(problem)) => not_started(request, &problem),
        Err(NoAnswer::NoReply(problem)) => no_reply(request, &problem),
    }
}

/// Reads the script files `request` names, and lists the files changed beside them, with
/// `program`, a command that starts the edit mode in the sandbox. Fails with the reason when a
/// file could not be read or no list came back.
pub(super) async fn read_scripts(
    program: Command,
    request: &ScriptRequest,
) -> Result<ReadScripts, String> {
    let request = EntryRequest::Scripts(request.clone());
    match ask_once::<Result<ReadScripts, String>>(program, &request).await {
        Ok(read) => read,
        Err(NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem)) => Err(problem),
    }
}

/// The reply for a step whose program never started.
pub(super) fn not_started(request: &EditRequest, problem: &str) -> EditReply {
    match request.step {
        EditStep::Plan | EditStep::Apply { .. } => EditReply::Refused {
            text: format!("the edit could not be made in the sandbox: {problem}"),
        },
        EditStep::Landing { .. } => EditReply::Unknown {
            why: format!("the sandbox could not start to look at the file: {problem}"),
        },
    }
}

/// The reply for a step whose program started but gave no reply.
fn no_reply(request: &EditRequest, problem: &str) -> EditReply {
    match request.step {
        EditStep::Plan => EditReply::Refused {
            text: format!("the edit could not be worked out in the sandbox: {problem}"),
        },
        EditStep::Apply { .. } | EditStep::Landing { .. } => EditReply::Unknown {
            why: format!("the sandbox did not say how the edit went: {problem}"),
        },
    }
}
