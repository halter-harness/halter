//! Reads which files the work changed and which checkboxes it ticked, off the screen's thread.

use std::sync::Arc;

use halter_core::checkpoints::CheckpointFailure;
use halter_core::clock::SystemClock;
use halter_core::rewind::checkbox_file::checkbox_file;
use halter_core::rewind::part_changes::{PartDifferences, part_changes, part_differences};
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::session_checkpoints::CheckpointSetup;
use tokio::task::JoinSet;

use crate::ui::driver::News;
use crate::ui::run_parts::{FilesOfPart, FilesOfStep, ListOfPrompt};
use crate::ui::step_files::StepFiles;

/// Reads them for one session, from the snapshots that its process takes.
#[derive(Debug, Clone)]
pub(crate) struct PartAnswers {
    checkpoints: Arc<CheckpointSetup>,
    sandbox: Option<Arc<SessionSandbox>>,
}

impl PartAnswers {
    /// For the session that takes its snapshots with `checkpoints`, and runs its commands in its
    /// `sandbox` when it has one.
    pub(crate) fn new(
        checkpoints: &CheckpointSetup,
        sandbox: Option<&SessionSandbox>,
    ) -> PartAnswers {
        PartAnswers {
            checkpoints: Arc::new(checkpoints.clone()),
            sandbox: sandbox.cloned().map(Arc::new),
        }
    }

    /// Starts to read the files `of` a part, in `tasks`, which end with what the screen is told.
    pub(crate) fn read(&self, of: FilesOfPart, tasks: &mut JoinSet<News>) {
        let from = self.clone();
        tasks.spawn(async move {
            let sandbox = from.sandbox.as_deref();
            let read = part_changes(&of.snapshots, &from.checkpoints, sandbox, &SystemClock);
            let read = read.await;
            News::PartRead { of, read }
        });
    }

    /// Starts to read the files `of` a step, in `tasks`, which end with what the screen is told.
    pub(crate) fn read_step(&self, of: FilesOfStep, tasks: &mut JoinSet<News>) {
        let from = self.clone();
        tasks.spawn(async move {
            let sandbox = from.sandbox.as_deref();
            let read = part_differences(&of.snapshots, &from.checkpoints, sandbox, &SystemClock);
            let read = match read.await {
                Ok(Some(read)) => of_a_step(read).await,
                Ok(None) => Ok(None),
                Err(failure) => Err(failure),
            };
            News::StepRead { of, read }
        });
    }

    /// Starts to read the checkboxes `of` a prompt, in `tasks`, which end with what the screen is told.
    pub(crate) fn read_list(&self, of: ListOfPrompt, tasks: &mut JoinSet<News>) {
        let from = self.clone();
        tasks.spawn(async move {
            let sandbox = from.sandbox.as_deref();
            let read = checkbox_file(&of.files, &from.checkpoints, sandbox, &SystemClock).await;
            News::ListRead { of, read }
        });
    }
}

/// What is shown of `read`. Comparing large files takes a while, so a thread of its own does it, while the
/// session goes on.
async fn of_a_step(read: PartDifferences) -> Result<Option<StepFiles>, CheckpointFailure> {
    let compared = tokio::task::spawn_blocking(move || StepFiles::of(read)).await;
    compared.map_err(|error| CheckpointFailure::GitFailed {
        problem: format!("comparing the files stopped part way: {error}"),
    })
}
