//! Starts one of the halter binary's hidden modes that is asked things over its standard input
//! and answers on its standard output.

use std::process::Stdio;
use std::sync::PoisonError;

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

use super::{Group, STARTING, Watchdog, group_of};

/// A hidden mode that has started and waits for its first request.
pub(crate) struct EntryProcess {
    /// The process, with its input, output and error output on pipes.
    pub(super) child: Child,
    /// Its process group, which is killed when this is dropped. Its watchdog ends the mode if
    /// Halter dies, so a later Halter never races a write that is still going on.
    pub(super) group: Group,
}

impl EntryProcess {
    /// Starts `program`, a command that runs the mode, with an empty environment. Fails with
    /// the reason, and with nothing left running, when it or its watchdog cannot start.
    pub(super) fn start(program: &mut Command) -> Result<EntryProcess, String> {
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
        let child = spawned.map_err(|error| format!("cannot start the sandbox: {error}"))?;
        let mut group = Group {
            command: group_of(&child),
            watchdog: None,
        };
        match Watchdog::start(group.command) {
            Ok(watchdog) => group.watchdog = Some(watchdog),
            Err(error) => {
                // The mode is still waiting for its first request, so nothing has been done.
                group.kill();
                return Err(format!("its watchdog could not start: {error}"));
            }
        }
        Ok(EntryProcess { child, group })
    }
}

/// Why a hidden mode gave no reply.
#[derive(Debug)]
pub(crate) enum NoAnswer {
    /// It never started, so it did nothing.
    NotStarted(String),
    /// It started and gave no reply that could be read.
    NoReply(String),
}

/// Sends one `request` to the hidden mode `program` starts, and reads its one reply.
///
/// Returns once the mode has ended. Dropping the future kills it and everything it started.
pub(crate) async fn ask_once<R: DeserializeOwned>(
    program: Command,
    request: &impl Serialize,
) -> Result<R, NoAnswer> {
    ask(program, request, &mut Some).await
}

/// As [`ask_once`], for a mode that writes several lines of JSON. Each goes to `read_line` as
/// it arrives, and the last one for which that returns something is the reply.
pub(crate) async fn ask<L: DeserializeOwned, R>(
    mut program: Command,
    request: &impl Serialize,
    read_line: &mut (impl FnMut(L) -> Option<R> + Send),
) -> Result<R, NoAnswer> {
    let EntryProcess {
        mut child,
        mut group,
    } = EntryProcess::start(&mut program).map_err(NoAnswer::NotStarted)?;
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
    let mut reply = None;
    let output = child.stdout.take();
    let read = async {
        let Some(output) = output else { return Ok(()) };
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        while output.read_until(b'\n', &mut line).await? > 0 {
            if let Ok(line) = serde_json::from_slice(&line) {
                reply = read_line(line).or(reply.take());
            }
            line.clear();
        }
        std::io::Result::Ok(())
    };
    // The error output is read meanwhile, so that a mode with much to say there never waits.
    let (read, ended) = tokio::join!(read, child.wait_with_output());
    group.stop_watchdog().await;
    let ended = ended.map_err(|error| NoAnswer::NoReply(error.to_string()))?;
    let sent = sent.and(read.map_err(|error| error.to_string()));
    if sent.is_ok()
        && let Some(reply) = reply
    {
        return Ok(reply);
    }
    // A mode that ended before it read its request says why better than the broken pipe does.
    let said = String::from_utf8_lossy(&ended.stderr).trim().to_owned();
    let problem = match sent {
        _ if !said.is_empty() => said,
        Err(problem) => problem,
        Ok(()) => format!("it ended with {} and no reply", ended.status),
    };
    Err(NoAnswer::NoReply(problem))
}
