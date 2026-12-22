//! A restore in progress: its steps are taken in this process for a plain shell, and in the
//! session's sandbox otherwise.

use std::path::Path;

use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};

use super::entry_process::EntryProcess;
use crate::restore_files::restorer::Restorer;
use crate::restore_files::serve_steps::RestoreRequest;
use crate::restore_files::{RestoreStep, StepOutcome};
use crate::sandbox::bubblewrap::BubblewrapStart;

/// A restore that takes one step at a time.
///
/// Dropping it before `finish`, or dropping a `take` before it returns, stops it where it is.
/// The steps answered by then are taken, and running the restore again finishes it. On Linux
/// the empty files with which the sandbox blocks missing protected paths can then stay, as they
/// do after a killed command. `finish` also ends a restore whose `take` was dropped, and
/// removes them.
pub struct Restoration(Place);

enum Place {
    Here(Restorer),
    Sandbox(Box<SandboxedRestore>),
}

struct SandboxedRestore {
    process: EntryProcess,
    /// None once the sandbox was told to end.
    steps: Option<ChildStdin>,
    outcomes: BufReader<ChildStdout>,
    /// Whether every request so far got its answer. If not, what the pipes hold belongs to an
    /// earlier request.
    is_in_step: bool,
    /// What bubblewrap leaves behind, cleaned up once the sandbox has ended.
    start: Option<BubblewrapStart>,
}

impl Restoration {
    pub(super) fn here(workspace: &Path) -> Result<Restoration, String> {
        let restorer = Restorer::new(workspace)
            .map_err(|error| format!("the workspace cannot be opened: {error}"))?;
        Ok(Restoration(Place::Here(restorer)))
    }

    /// Starts `program`, a command that runs the restore mode in the sandbox. `start` holds
    /// bubblewrap's part of the clean-up, on Linux.
    pub(super) fn in_sandbox(
        mut program: Command,
        start: Option<BubblewrapStart>,
    ) -> Result<Restoration, String> {
        let mut process = match EntryProcess::start(&mut program) {
            Ok(process) => process,
            Err(problem) => {
                if let Some(start) = start {
                    start.restore_protected();
                }
                return Err(problem);
            }
        };
        let piped = "the restore mode was started with its input and output on pipes";
        let steps = process.child.stdin.take().expect(piped);
        let outcomes = BufReader::new(process.child.stdout.take().expect(piped));
        Ok(Restoration(Place::Sandbox(Box::new(SandboxedRestore {
            process,
            steps: Some(steps),
            outcomes,
            is_in_step: true,
            start,
        }))))
    }

    /// Takes one step, and returns once it is taken. `contents` is what a `WriteFile` puts in
    /// the file, and is empty for every other step.
    ///
    /// Fails with the reason when the sandbox gave no answer. The step may then have been taken
    /// or not, and no later step will be.
    pub async fn take(
        &mut self,
        step: &RestoreStep,
        contents: &[u8],
    ) -> Result<StepOutcome, String> {
        match &mut self.0 {
            Place::Here(restorer) => Ok(restorer.take(step, contents)),
            Place::Sandbox(sandbox) => {
                let request = RestoreRequest::Take {
                    step: step.clone(),
                    bytes: contents.len(),
                };
                sandbox.ask(&request, contents).await
            }
        }
    }

    /// Flushes the restore to disk and ends it. Fails with the reason when a flush failed: the
    /// steps are taken, and a power cut may undo some of them.
    pub async fn finish(self) -> Result<(), String> {
        match self.0 {
            Place::Here(restorer) => restorer
                .finish()
                .map_err(|error| format!("the changes cannot be flushed to disk: {error}")),
            Place::Sandbox(mut sandbox) => {
                let finished = sandbox.ask(&RestoreRequest::Finish, &[]).await;
                if sandbox.end().await {
                    return Err("a protected path was restored, so it was removed again".to_owned());
                }
                finished
            }
        }
    }
}

impl SandboxedRestore {
    /// Sends one request and reads its answer. When none comes, the sandbox is ended and the
    /// error says why it stopped answering.
    async fn ask<A: DeserializeOwned>(
        &mut self,
        request: &RestoreRequest,
        contents: &[u8],
    ) -> Result<A, String> {
        if !std::mem::replace(&mut self.is_in_step, false) {
            return Err(self.why_it_ended().await);
        }
        let mut bytes = serde_json::to_vec(request).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        bytes.extend_from_slice(contents);
        let mut line = String::new();
        // A failure of either shows as a line that is not an answer.
        if let Some(steps) = &mut self.steps
            && steps.write_all(&bytes).await.is_ok()
        {
            let _ = self.outcomes.read_line(&mut line).await;
        }
        match serde_json::from_str(&line) {
            Ok(answer) => {
                self.is_in_step = true;
                Ok(answer)
            }
            Err(_) => Err(self.why_it_ended().await),
        }
    }

    async fn why_it_ended(&mut self) -> String {
        // Once it has been waited for, its number can belong to another process.
        if self.process.child.id().is_some() {
            self.process.group.kill();
        }
        // A sandbox that is just starting can outlive that by leaving the group at the same
        // moment. The mode in it ends when its input does.
        self.steps = None;
        let mut said = Vec::new();
        if let Some(mut errors) = self.process.child.stderr.take() {
            // What was read before a failure is still worth showing.
            let _ = errors.read_to_end(&mut said).await;
        }
        self.end().await;
        match String::from_utf8_lossy(&said).trim() {
            "" => "the sandbox ended before the restore was done".to_owned(),
            said => said.to_owned(),
        }
    }

    /// Waits for the sandbox, which has given its last answer or was killed, and cleans up after
    /// it. Returns whether a step had made something where nothing may be made.
    async fn end(&mut self) -> bool {
        // The wait fails only for a process that has been waited for already.
        let _ = self.process.child.wait().await;
        self.process.group.stop_watchdog().await;
        self.start
            .take()
            .is_some_and(BubblewrapStart::restore_protected)
    }
}
