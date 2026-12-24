//! Does one job on a checkpoint store, in the process that Halter starts for it.
//!
//! Halter's main process never runs git on the store. It starts the halter binary's snapshot
//! mode, in a sandbox when the session has one, and the mode runs every git command of one job
//! there. So all of them share one start of the sandbox. A job that writes holds the store's lock
//! from start to end, and one that only reads takes none.

use std::io::{Read, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::difference::{SnapshotPair, compare};
use crate::checkpoint_store::git_program::usable_version;
use crate::checkpoint_store::names_alike::names_alike;
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::{SnapshotProgress, failure, take_snapshot};
use crate::checkpoint_store::sorting::Coverage;
use crate::checkpoint_store::store_folder::prepare_store;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::store_lock::{LockError, StoreLock};
use crate::checkpoint_store::store_summary::summarize;
use crate::checkpoint_store::tidying::tidy;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::workspace_path::WorkspacePath;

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
    /// Checks git's version and makes the store, or opens the one that is there. A store that
    /// another process has locked is left to that one. The answer is the version, or a
    /// [`StoreError`].
    Open,
    /// Takes a snapshot of the workspace. The answer is its id, or a [`CheckpointFailure`].
    Snapshot {
        /// The session it is for.
        session: String,
        /// What it covers.
        coverage: Coverage,
    },
    /// Drops the snapshots of old sessions, and packs the store when it needs it. The answer is
    /// what was done, a [`Tidied`](super::tidying::Tidied), or a [`CheckpointFailure`].
    Tidy {
        /// How many days a session's snapshots are kept after its last one.
        keep_days: u32,
    },
    /// Compares each pair of snapshots. The answer is a list of
    /// [`PathChange`](super::difference::PathChange)s for each pair, or none for one of which
    /// the store no longer has both snapshots, or a [`CheckpointFailure`].
    Compare {
        /// The pairs.
        pairs: Vec<SnapshotPair>,
    },
    /// Reads the notes of snapshots. The answer is a
    /// [`SnapshotNote`](super::snapshot_note::SnapshotNote) for each, or none for one the store
    /// no longer has, or a [`CheckpointFailure`].
    Notes {
        /// The ids of the snapshots.
        snapshots: Vec<String>,
    },
    /// Looks at the whole store from a snapshot. The answer is a
    /// [`StoreSummary`](super::store_summary::StoreSummary), or none when the store no longer has
    /// the snapshot, or a [`CheckpointFailure`].
    Summary {
        /// The id of the snapshot.
        snapshot: String,
    },
    /// Finds the paths in a snapshot that a disk may take for other paths. The answer is a list
    /// of paths for each of those given, or a [`CheckpointFailure`].
    NamesAlike {
        /// The id of the snapshot.
        snapshot: String,
        /// The paths to find others for.
        paths: Vec<WorkspacePath>,
    },
    /// Reads stored contents by their ids. For each there is a [`ContentsLine`], with the
    /// contents themselves after it. There is no other answer.
    Read {
        /// The ids, in the order the contents are wanted.
        contents: Vec<String>,
    },
}

/// The line before each of the contents that a [`StoreJob::Read`] gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentsLine {
    /// They are the next bytes, this many of them.
    Bytes(usize),
    /// The store no longer has them.
    Missing,
    /// The store cannot be read. Nothing follows.
    Failed(CheckpointFailure),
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
            let answer = open(paths);
            write_line(output, &JobLine::Answer(answer))
        }
        StoreJob::Snapshot { session, coverage } => {
            let answer = snapshot(paths, clock, &session, &coverage, output).await;
            write_line(output, &JobLine::Answer(answer))
        }
        StoreJob::Tidy { keep_days } => {
            let answer = tidy(paths, keep_days, clock).await;
            write_line(output, &JobLine::Answer(answer))
        }
        StoreJob::Compare { pairs } => {
            let git = StoreGit::reading(paths.git.clone(), paths.store.clone());
            write_line(output, &JobLine::Answer(compare(&git, &pairs)))
        }
        StoreJob::Notes { snapshots } => {
            let git = StoreGit::reading(paths.git.clone(), paths.store.clone());
            let notes = ObjectReader::start(&git).and_then(|mut reader| {
                let notes = snapshots.iter().map(|id| reader.read_note(id));
                notes.collect::<Result<Vec<_>, _>>()
            });
            write_line(output, &JobLine::Answer(notes))
        }
        StoreJob::Summary { snapshot } => {
            let git = StoreGit::reading(paths.git.clone(), paths.store.clone());
            write_line(output, &JobLine::Answer(summarize(&git, &snapshot)))
        }
        StoreJob::NamesAlike {
            snapshot,
            paths: names,
        } => {
            let git = StoreGit::reading(paths.git.clone(), paths.store.clone());
            write_line(
                output,
                &JobLine::Answer(names_alike(&git, &snapshot, &names)),
            )
        }
        StoreJob::Read { contents } => {
            let git = StoreGit::reading(paths.git.clone(), paths.store.clone());
            write_contents(&git, &contents, output)
        }
    }
}

/// Writes each of the stored `contents` after its line, up to the first that cannot be read.
fn write_contents(
    git: &StoreGit,
    contents: &[String],
    output: &mut impl Write,
) -> Result<(), String> {
    let mut reader = match ObjectReader::start(git) {
        Ok(reader) => reader,
        Err(failure) => return write_line(output, &ContentsLine::Failed(failure)),
    };
    for id in contents {
        match reader.read(id) {
            Ok(Some(bytes)) => {
                write_line(output, &ContentsLine::Bytes(bytes.len()))?;
                output
                    .write_all(&bytes)
                    .and_then(|()| output.flush())
                    .map_err(|error| format!("the contents cannot be written: {error}"))?;
            }
            Ok(None) => write_line(output, &ContentsLine::Missing)?,
            Err(failure) => return write_line(output, &ContentsLine::Failed(failure)),
        }
    }
    Ok(())
}

fn write_line(output: &mut impl Write, line: &impl Serialize) -> Result<(), String> {
    serde_json::to_writer(&mut *output, line)
        .map_err(std::io::Error::from)
        .and_then(|()| output.write_all(b"\n"))
        .and_then(|()| output.flush())
        .map_err(|error| format!("the answer cannot be written: {error}"))
}

fn open(paths: &StorePaths) -> Result<String, StoreError> {
    let version = usable_version(&paths.git)?;
    let failed = |problem: String| StoreError::Failed { problem };
    let lock = StoreLock::try_take(&paths.store)
        .map_err(|error| failed(LockError::from(error).to_string()))?;
    // Whoever holds it has made the store ready or is doing so, and may keep it for the minutes
    // a first snapshot takes. The snapshots of this session wait for their turn.
    let Some(lock) = lock else {
        return Ok(version);
    };
    let git = locked_git(paths, &lock).map_err(|error| failed(error.to_string()))?;
    prepare_store(&git)?;
    Ok(version)
}

async fn snapshot(
    paths: &StorePaths,
    clock: &impl Clock,
    session: &str,
    coverage: &Coverage,
    output: &mut impl Write,
) -> Result<String, CheckpointFailure> {
    let lock = take_lock(paths, clock).await?;
    let git = locked_git(paths, &lock).map_err(|error| failure(&error.to_string()))?;
    let git = WorkspaceGit::new(git, paths.workspace.clone())?;
    take_snapshot(&git, session, coverage, clock.now(), &mut |progress| {
        // It only informs. A Halter that has gone away is noticed when the answer is written.
        let _ = write_line(output, &JobLine::<()>::Progress(progress));
    })
}

/// Takes the store's lock, or fails when another session holds it for too long.
pub(crate) async fn take_lock(
    paths: &StorePaths,
    clock: &impl Clock,
) -> Result<StoreLock, CheckpointFailure> {
    match StoreLock::take(&paths.store, clock).await {
        Ok(lock) => Ok(lock),
        Err(LockError::Busy) => Err(CheckpointFailure::LockBusy),
        Err(error @ LockError::Io(_)) => Err(failure(&error.to_string())),
    }
}

/// The store's git, which keeps a copy of `lock` for as long as it runs.
pub(crate) fn locked_git(paths: &StorePaths, lock: &StoreLock) -> Result<StoreGit, LockError> {
    let copy = lock.file().try_clone()?;
    Ok(StoreGit::new(paths.git.clone(), paths.store.clone(), copy))
}
