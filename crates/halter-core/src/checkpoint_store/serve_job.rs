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
use crate::checkpoint_store::store_folder::prepare_store;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::store_lock::StoreLock;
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
    let written = match job {
        StoreJob::Open => serde_json::to_writer(&mut *output, &open(paths, clock).await),
    };
    written.map_err(|error| format!("the answer cannot be written: {error}"))
}

async fn open(paths: &StorePaths, clock: &impl Clock) -> Result<String, StoreError> {
    let version = usable_version(&paths.git)?;
    let failed = |problem: String| StoreError::Failed { problem };
    let lock = StoreLock::take(&paths.store, clock)
        .await
        .map_err(|error| failed(error.to_string()))?;
    let copy = lock
        .file()
        .try_clone()
        .map_err(|error| failed(format!("the store's lock cannot be passed on: {error}")))?;
    prepare_store(&StoreGit::new(paths.git.clone(), paths.store.clone(), copy))?;
    Ok(version)
}
