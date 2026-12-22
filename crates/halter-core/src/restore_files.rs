//! Puts files of the workspace back to what a checkpoint holds, one step at a time.
//!
//! In the `os` setting the steps are taken inside the session's sandbox, by the halter binary's
//! restore mode, so the sandbox's file rules hold for a restore as they do for a command.

pub mod restorer;
pub mod serve_steps;

use serde::{Deserialize, Serialize};

use crate::raw_text;
use crate::workspace_path::WorkspacePath;

/// The halter binary's hidden mode that takes the steps of a restore inside a sandbox.
pub const RESTORE_MODE: &str = "restore-entry";

/// The start of the names a restore writes new contents under before they take their place.
const TEMPORARY_START: &str = ".halter-restore-";

/// The end of those names.
const TEMPORARY_END: &str = ".tmp";

/// How many hexadecimal digits stand between the two.
const TEMPORARY_DIGITS: usize = 16;

/// Whether `name` is one a restore writes new contents under. A restore that was killed can
/// leave such a file, and it belongs to nobody.
pub fn is_temporary_name(name: &[u8]) -> bool {
    name.strip_prefix(TEMPORARY_START.as_bytes())
        .and_then(|rest| rest.strip_suffix(TEMPORARY_END.as_bytes()))
        .is_some_and(|digits| {
            digits.len() == TEMPORARY_DIGITS && digits.iter().all(u8::is_ascii_hexdigit)
        })
}

/// What a step expects to find at its path. Anything else there is someone else's, and stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "expected", rename_all = "snake_case")]
pub enum Expected {
    /// No file and no link.
    Nothing,
    /// A file with these contents.
    File {
        /// The contents' SHA-256, in hexadecimal.
        sha256: String,
    },
    /// A symbolic link.
    Link {
        /// Where it points.
        #[serde(with = "raw_text")]
        target: Vec<u8>,
    },
}

/// One step of a restore. The steps of one restore are given in this order: every removal, then
/// every write, then every emptied folder with the deeper ones first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum RestoreStep {
    /// Remove a file or a link.
    Remove {
        /// The path.
        path: WorkspacePath,
        /// What must be there now.
        expected: Expected,
        /// Paths that have to stay and differ from this one only in letter case or in how an
        /// accent is written. On some disks two such names lead to one file.
        stays: Vec<WorkspacePath>,
    },
    /// Put a file there, with the contents given beside the step.
    WriteFile {
        /// The path.
        path: WorkspacePath,
        /// What must be there now.
        expected: Expected,
        /// The permission bits it gets.
        mode: u32,
    },
    /// Put a symbolic link there.
    WriteLink {
        /// The path.
        path: WorkspacePath,
        /// What must be there now.
        expected: Expected,
        /// Where the link points.
        #[serde(with = "raw_text")]
        target: Vec<u8>,
    },
    /// Remove a folder if the restore left it empty.
    RemoveEmptyFolder {
        /// The folder.
        path: WorkspacePath,
    },
}

/// What a step did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum StepOutcome {
    /// The path was changed.
    Done,
    /// The path already held what the step puts there, so nothing was changed.
    AlreadyInPlace,
    /// The path is as it was.
    LeftAlone(LeftAlone),
}

/// Why a step left its path as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum LeftAlone {
    /// The path did not hold what the step expected.
    Changed,
    /// Removing the path would have removed this one too: the disk has one file for both names.
    SameFile {
        /// The path that has to stay.
        stays: WorkspacePath,
    },
    /// Something the restore may not remove stands where the path or a folder above it goes.
    InTheWay {
        /// What stands there.
        path: WorkspacePath,
    },
    /// The system did not allow the change: the sandbox protects the path, or a permission is
    /// missing.
    Refused {
        /// What the system said.
        reason: String,
    },
    /// The change failed for another reason, such as a full disk.
    Failed {
        /// What the system said.
        reason: String,
    },
}
