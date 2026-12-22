//! Tells a person what a checkpoint store holds and what it leaves out.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::object_reader::{ObjectReader, is_object_id};
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::snapshot_note::LeftOut;
use crate::checkpoint_store::store_folder::SESSION_REFERENCES;
use crate::checkpoint_store::store_git::{StoreGit, output_of};
use crate::checkpoints::CheckpointFailure;

/// What a project's checkpoint store holds, seen from one snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSummary {
    /// How many files the snapshot holds.
    pub files: u64,
    /// The paths the snapshot does not cover, sorted.
    pub left_out: Vec<LeftOut>,
    /// How many more there are than `left_out` names.
    pub unnamed: u64,
    /// The size of the whole store, with every session's snapshots, in bytes.
    pub bytes: u64,
    /// When the oldest snapshot in the store was taken, in seconds since 1970, or none when some
    /// session's snapshots can't be read.
    pub oldest_second: Option<i64>,
}

/// Looks at the whole store from `snapshot`. None when the store no longer has it.
///
/// It takes no lock. What another session adds or packs meanwhile can count twice or not at all
/// towards the size.
pub(crate) fn summarize(
    git: &StoreGit,
    snapshot: &str,
) -> Result<Option<StoreSummary>, CheckpointFailure> {
    if !is_object_id(snapshot) {
        return Err(failure("a snapshot to look at has no usable id"));
    }
    let Some(note) = ObjectReader::start(git)?.read_note(snapshot)? else {
        return Ok(None);
    };
    let bytes = size_below(git.store())
        .map_err(|error| failure(&format!("measuring the store failed: {error}")))?;
    Ok(Some(StoreSummary {
        files: count_files(git, snapshot)?,
        left_out: note.left_out,
        unnamed: note.unnamed,
        bytes,
        // Damage to another session's snapshots takes nothing from what this one covers.
        oldest_second: oldest_second(git).ok(),
    }))
}

fn count_files(git: &StoreGit, snapshot: &str) -> Result<u64, CheckpointFailure> {
    let listed = git.command().map(|mut command| {
        command.args(["ls-tree", "-r", "-z", "--name-only", snapshot]);
        command
    });
    let listed = output_of("counting a snapshot's files", listed)?;
    let names = listed.split(|&byte| byte == 0);
    Ok(names.filter(|name| !name.is_empty()).count() as u64)
}

/// When the first of all the snapshots that sessions still keep was taken.
fn oldest_second(git: &StoreGit) -> Result<i64, CheckpointFailure> {
    let job = "finding the oldest snapshot";
    let listed = git.command().map(|mut command| {
        command
            .args(["rev-list", "--timestamp"])
            .arg(format!("--glob={SESSION_REFERENCES}"));
        command
    });
    let listed = output_of(job, listed)?;
    String::from_utf8_lossy(&listed)
        .lines()
        .filter_map(|line| line.split(' ').next()?.parse().ok())
        .min()
        .ok_or_else(|| failure(&format!("{job} failed: the store lists none")))
}

/// The bytes of every file below `folder`. A file or folder that goes away meanwhile counts for
/// nothing.
fn size_below(folder: &Path) -> io::Result<u64> {
    let mut size = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            match entry.metadata() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                metadata => {
                    let metadata = metadata?;
                    if metadata.is_dir() {
                        folders.push(entry.path());
                    } else {
                        size += metadata.len();
                    }
                }
            }
        }
    }
    Ok(size)
}
