//! Whether a session keeps checkpoints of its workspace, and why one could not be taken, as the
//! record holds them.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Whether a process that runs a session takes checkpoints of its workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Checkpoints {
    /// A snapshot of the workspace is taken before and after every call that can write.
    On {
        /// The name of the project's folder in the checkpoint store.
        store: String,
        /// The version of the git that keeps the store.
        git_version: String,
    },
    /// No snapshot is taken, for a reason known when the process started.
    Off {
        /// Why not.
        #[serde(flatten)]
        reason: CheckpointsOff,
    },
}

/// Why a process takes no checkpoints, as known when it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum CheckpointsOff {
    /// The user started Halter with the flag that switches checkpoints off.
    Flag,
    /// The user's policy file switches checkpoints off.
    Policy,
    /// No git is in the folders Halter looks in.
    GitMissing,
    /// The git Halter found is older than the oldest one it can use.
    GitTooOld {
        /// The version found.
        found: String,
    },
    /// The Mac has no developer tools, which hold its git.
    DeveloperToolsMissing,
    /// The workspace is the user's home folder.
    HomeFolder,
    /// The workspace is the root of a disk.
    DiskRoot,
    /// The checkpoint store would sit inside the workspace, so a snapshot would hold the store.
    StoreInWorkspace,
    /// The checkpoint store could not be made or opened.
    StoreFailed {
        /// What went wrong, in one line.
        problem: String,
    },
}

/// How much of a disk the checkpoints leave free.
pub const KEPT_FREE: u64 = 2 * GIBIBYTE;

const GIBIBYTE: u64 = 1024 * 1024 * 1024;

/// Why a snapshot of the workspace could not be taken, or the store not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckpointFailure {
    /// The disk that holds the store is full.
    DiskFull,
    /// The disk that holds the store has less room left than Halter leaves free.
    LowDisk {
        /// How many bytes are free.
        free: u64,
    },
    /// Another session held the store's lock for too long.
    LockBusy,
    /// The snapshot, or the reading, ran past its time limit.
    TimedOut,
    /// The prompt was stopped while the snapshot ran.
    Stopped,
    /// Git ended with an error.
    GitFailed {
        /// What went wrong, in one line.
        problem: String,
    },
    /// The workspace holds more than a store takes. This one ends checkpoints for the process.
    OverLimit {
        /// How many files there are to store. When `bytes` is 0 it is how many are listed, and some
        /// of them could be too big or unreadable.
        files: u64,
        /// How many bytes they hold, or 0 when the files were so many that none was looked at.
        bytes: u64,
    },
}

/// Why the snapshot failed, in words that go on after a colon.
impl fmt::Display for CheckpointFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckpointFailure::DiskFull => f.write_str("the disk is full"),
            CheckpointFailure::LowDisk { free } => {
                let tenths = free * 10 / GIBIBYTE;
                write!(
                    f,
                    "the disk has only {}.{} GB left, and Halter leaves {} GB free",
                    tenths / 10,
                    tenths % 10,
                    KEPT_FREE / GIBIBYTE
                )
            }
            CheckpointFailure::LockBusy => f.write_str("another session kept the store busy"),
            CheckpointFailure::TimedOut => f.write_str("it took too long"),
            CheckpointFailure::Stopped => f.write_str("it was stopped"),
            CheckpointFailure::GitFailed { problem } => f.write_str(problem),
            CheckpointFailure::OverLimit { files, .. } => {
                write!(f, "the project has {files} files, which is over the limit")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearly_full_disk_is_told_with_the_room_there_is_and_the_room_kept() {
        let failure = CheckpointFailure::LowDisk {
            free: 1_610_612_736,
        };
        assert_eq!(
            failure.to_string(),
            "the disk has only 1.5 GB left, and Halter leaves 2 GB free"
        );
    }
}
