//! Runs one step of an edit, or a read of script files, in the session's sandbox, through the
//! halter binary's edit mode.
//!
//! The edit mode reads the request on standard input and writes its reply on standard output.
//! The operating system applies the sandbox's file rules to every read and write it makes, so
//! an edit cannot reach a path a command could not, even when a folder on the way is swapped
//! for a link while the edit runs.

use std::process::Stdio;
use std::sync::PoisonError;

use serde::de::DeserializeOwned;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use super::{Group, STARTING, Watchdog, group_of};
use crate::tool::edit_step::{EditReply, EditRequest, EditStep, EntryRequest};
use crate::tool::script_read::{ReadScripts, ScriptRequest};

/// Why the edit mode gave no reply.
enum NoAnswer {
    /// It never started, so it did nothing.
    NotStarted(String),
    /// It started and gave no reply that could be read.
    NoReply(String),
}

/// Takes the step `request` asks for with `program`, a command that starts the edit mode in
/// the sandbox.
///
/// A program that cannot start has changed nothing, so a plan or a write is refused. Once it
/// has started, a plan that gives no reply is refused too, since planning writes nothing, but
/// a write or a landing check that gives none leaves the file's state unknown.
pub(super) async fn take_step(program: Command, request: &EditRequest) -> EditReply {
    match ask(program, &EntryRequest::Edit(request.clone())).await {
        Ok(reply) => reply,
        Err(NoAnswer::NotStarted(problem)) => not_started(request, &problem),
        Err(NoAnswer::NoReply(problem)) => no_reply(request, &problem),
    }
}

/// Reads the script files `request` names, and lists the files changed beside them, with
/// `program`, a command that starts the edit mode in the sandbox. Fails with the reason when a file could not be read or no list came back.
pub(super) async fn read_scripts(
    program: Command,
    request: &ScriptRequest,
) -> Result<ReadScripts, String> {
    match ask::<Result<ReadScripts, String>>(program, &EntryRequest::Scripts(request.clone())).await
    {
        Ok(read) => read,
        Err(NoAnswer::NotStarted(problem) | NoAnswer::NoReply(problem)) => Err(problem),
    }
}

/// Sends `request` to the edit mode `program` starts and reads its reply.
async fn ask<R: DeserializeOwned>(
    mut program: Command,
    request: &EntryRequest,
) -> Result<R, NoAnswer> {
    program
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Keeps a Ctrl-C in the terminal from reaching the sandbox, as with a command.
        .process_group(0)
        .kill_on_drop(true);
    let spawned = {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        program.spawn()
    };
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            return Err(NoAnswer::NotStarted(format!(
                "cannot start the sandbox: {error}"
            )));
        }
    };
    // The watchdog ends the edit if Halter dies part way, so a resume never races a write
    // still going on.
    let mut group = Group {
        command: group_of(&child),
        watchdog: None,
    };
    match Watchdog::start(group.command) {
        Ok(watchdog) => group.watchdog = Some(watchdog),
        Err(error) => {
            // The edit mode is still waiting for its request, so nothing has been done.
            group.kill();
            return Err(NoAnswer::NotStarted(format!(
                "its watchdog could not start: {error}"
            )));
        }
    }
    let sent = match serde_json::to_vec(request) {
        Ok(bytes) => match child.stdin.take() {
            Some(mut input) => input
                .write_all(&bytes)
                .await
                .map_err(|error| error.to_string()),
            None => Err("the sandbox has no input".to_owned()),
        },
        Err(error) => Err(error.to_string()),
    };
    let ended = child.wait_with_output().await;
    group.stop_watchdog().await;
    let problem = match (sent, ended) {
        (Err(problem), _) => problem,
        (Ok(()), Err(error)) => error.to_string(),
        (Ok(()), Ok(output)) => {
            if let Ok(reply) = serde_json::from_slice::<R>(&output.stdout) {
                return Ok(reply);
            }
            let said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            if said.is_empty() {
                format!("it ended with {} and no reply", output.status)
            } else {
                said
            }
        }
    };
    Err(NoAnswer::NoReply(problem))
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
