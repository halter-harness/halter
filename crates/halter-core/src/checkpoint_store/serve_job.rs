//! Does one job on a checkpoint store, in the process that Halter starts for it.
//!
//! Halter's main process never runs git on the store. It starts the halter binary's snapshot
//! mode, in a sandbox when the session has one, and the mode runs every git command of one job
//! there. So all of them share one start of the sandbox and one hold of the store's lock.

use std::io::{Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::git_program::usable_version;
use crate::checkpoint_store::snapshot::{SnapshotProgress, failure, take_snapshot};
use crate::checkpoint_store::sorting::SnapshotLimits;
use crate::checkpoint_store::store_folder::prepare_store;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::store_lock::{LockError, StoreLock};
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;

/// The name of the halter binary's mode that does a job.
pub const SNAPSHOT_MODE: &str = "snapshot-entry";

/// What the process works with, given on its command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePaths {
    /// The git program.
    pub git: PathBuf,
    /// The store's folder, which exists.
    pub store: PathBuf,
    /// The workspace.
    pub workspace: PathBuf,
}

/// A job on a store, given as JSON on standard input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "snake_case")]
pub enum StoreJob {
    /// Checks git's version and makes the store, or opens the one that is there. The answer is
    /// the version, or a [`StoreError`].
    Open,
    /// Takes a snapshot of the workspace. The answer is its id, or a [`CheckpointFailure`].
    Snapshot {
        /// The session it is for.
        session: String,
        /// How much the store takes.
        limits: SnapshotLimits,
    },
}

/// One line that the process writes to its standard output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobLine<A> {
    /// The job goes on. Only a long snapshot says so.
    Progress(SnapshotProgress),
    /// The answer, on the last line.
    Answer(A),
}

/// Reads one job from `input`, does it and writes its answer to `output`, both as JSON.
///
/// A failure of the job is part of its answer. This fails, with the reason, only when the job
/// cannot be read or the answer cannot be written.
pub async fn serve_job(
    paths: &StorePaths,
    clock: &impl Clock,
    input: &mut impl Read,
    output: &mut impl Write,
) -> Result<(), String> {
    let job: StoreJob = serde_json::from_reader(input)
        .map_err(|error| format!("the job cannot be read: {error}"))?;
    match job {
        StoreJob::Open => {
            let answer = open(paths, clock).await;
            write_line(output, &JobLine::Answer(answer))
        }
        StoreJob::Snapshot { session, limits } => {
            let answer = snapshot(paths, clock, &session, &limits, output).await;
            write_line(output, &JobLine::Answer(answer))
        }
    }
}

fn write_line<A: Serialize>(output: &mut impl Write, line: &JobLine<A>) -> Result<(), String> {
    serde_json::to_writer(&mut *output, line)
        .map_err(std::io::Error::from)
        .and_then(|()| output.write_all(b"\n"))
        .and_then(|()| output.flush())
        .map_err(|error| format!("the answer cannot be written: {error}"))
}

async fn open(paths: &StorePaths, clock: &impl Clock) -> Result<String, StoreError> {
    let version = usable_version(&paths.git)?;
    let failed = |problem: String| StoreError::Failed { problem };
    let lock = StoreLock::take(&paths.store, clock)
        .await
        .map_err(|error| failed(error.to_string()))?;
    let git = locked_git(paths, &lock).map_err(|error| failed(error.to_string()))?;
    prepare_store(&git)?;
    Ok(version)
}

async fn snapshot(
    paths: &StorePaths,
    clock: &impl Clock,
    session: &str,
    limits: &SnapshotLimits,
    output: &mut impl Write,
) -> Result<String, CheckpointFailure> {
    let lock = match StoreLock::take(&paths.store, clock).await {
        Ok(lock) => lock,
        Err(LockError::Busy) => return Err(CheckpointFailure::LockBusy),
        Err(error @ LockError::Io(_)) => return Err(failure(&error.to_string())),
    };
    let git = locked_git(paths, &lock).map_err(|error| failure(&error.to_string()))?;
    let git = WorkspaceGit::new(git, paths.workspace.clone())?;
    take_snapshot(&git, session, limits, clock.now(), &mut |progress| {
        // It only informs. A Halter that has gone away is noticed when the answer is written.
        let _ = write_line(output, &JobLine::<()>::Progress(progress));
    })
}

/// The store's git, which keeps `lock` for as long as it runs.
fn locked_git(paths: &StorePaths, lock: &StoreLock) -> Result<StoreGit, LockError> {
    let copy = lock.file().try_clone()?;
    Ok(StoreGit::new(paths.git.clone(), paths.store.clone(), copy))
}
