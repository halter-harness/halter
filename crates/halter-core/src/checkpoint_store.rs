//! The store that keeps copies of a workspace's files, so a change made in it can be undone.
//!
//! Each project has one store, a bare git repository in Halter's home folder. It never shares
//! anything with the user's own repository: nothing is written into the workspace, and neither
//! the user's git settings nor the workspace's reach the git commands run here.

mod below_paths;
pub mod changed_files;
pub(crate) mod contents_at;
pub mod difference;
mod fast_import;
mod file_ledger;
mod file_names;
pub mod git_program;
mod ignore_rules;
mod index_file;
mod index_update;
mod large_folders;
pub mod letter_case;
mod linked_files;
mod listing;
pub(crate) mod marker_folder;
mod names_alike;
pub mod not_known;
pub(crate) mod object_reader;
mod pack_joining;
pub mod repository_state;
pub mod serve_job;
pub mod snapshot;
pub mod snapshot_note;
pub mod sorting;
pub mod store_folder;
pub mod store_git;
pub mod store_jobs;
pub mod store_lock;
pub mod store_summary;
pub mod stored_contents;
mod stored_files;
mod stored_tree;
pub mod tidying;
pub mod user_repository;
pub mod workspace_copy;
mod workspace_files;
pub mod workspace_git;

use crate::checkpoints::CheckpointsOff;
use serde::{Deserialize, Serialize};

/// Why a store cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum StoreError {
    /// No git is installed where Halter looks for it.
    #[error("git is not installed in {looked_in}")]
    GitMissing {
        /// The files Halter looked for, for a person.
        looked_in: String,
    },
    /// The Mac's developer tools, which hold git there, are not installed.
    #[error("the developer tools that hold git are not installed: run xcode-select --install")]
    DeveloperToolsMissing,
    /// The git found is older than Halter can use.
    #[error("git {found} is too old: checkpoints need git {needed} or later")]
    GitTooOld {
        /// The version found.
        found: String,
        /// The oldest version that works.
        needed: String,
    },
    /// The workspace is the user's home folder.
    #[error("the workspace is the home folder")]
    HomeFolder,
    /// The workspace is the root of the file system.
    #[error("the workspace is the root of the disk")]
    DiskRoot,
    /// The store would lie inside the workspace, so a copy of the workspace would hold it.
    #[error("the checkpoint store would lie inside the workspace")]
    StoreInWorkspace,
    /// Something failed while the store was made or opened.
    #[error("{problem}")]
    Failed {
        /// What went wrong.
        problem: String,
    },
}

impl From<StoreError> for CheckpointsOff {
    fn from(error: StoreError) -> CheckpointsOff {
        match error {
            StoreError::GitMissing { .. } => CheckpointsOff::GitMissing,
            StoreError::DeveloperToolsMissing => CheckpointsOff::DeveloperToolsMissing,
            StoreError::GitTooOld { found, .. } => CheckpointsOff::GitTooOld { found },
            StoreError::HomeFolder => CheckpointsOff::HomeFolder,
            StoreError::DiskRoot => CheckpointsOff::DiskRoot,
            StoreError::StoreInWorkspace => CheckpointsOff::StoreInWorkspace,
            StoreError::Failed { problem } => CheckpointsOff::StoreFailed { problem },
        }
    }
}
