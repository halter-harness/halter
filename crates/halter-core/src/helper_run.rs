//! What the session's record says about a helper: a second conversation inside the session.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::{EndReason, Line, ToolStatus};
use crate::record::{RECORD_FILE, RecordError, read_lines};

/// What a helper is there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HelperRole {
    /// It tries the work against the task before a prompt ends.
    Inspector,
    /// It answers a question about the code, and only reads.
    Explorer,
    /// A stronger model that the user named answers a question about the work.
    Advisor,
}

impl HelperRole {
    /// Whether a helper of this role may change files in the workspace.
    pub(crate) fn writes_workspace(self) -> bool {
        match self {
            HelperRole::Inspector => true,
            HelperRole::Explorer | HelperRole::Advisor => false,
        }
    }

    /// Whether a helper of this role runs commands. An advisor only gets to read what is said to it.
    pub(crate) fn runs_commands(self) -> bool {
        match self {
            HelperRole::Inspector | HelperRole::Explorer => true,
            HelperRole::Advisor => false,
        }
    }
}

/// How a helper ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum HelperOutcome {
    /// Its conversation ended, for a reason that a prompt can end for too.
    Ended {
        /// The reason.
        #[serde(flatten)]
        end: EndReason,
    },
    /// Halter stopped while it ran. A later process wrote its end, and added up what it used from
    /// its own record.
    CutOff,
}

impl HelperOutcome {
    /// The status of a command that ended so, for a reader that takes a helper for one command.
    pub(crate) fn status(&self) -> ToolStatus {
        match self {
            HelperOutcome::Ended { .. } => ToolStatus::Completed,
            HelperOutcome::CutOff => ToolStatus::Unknown,
        }
    }
}

/// The folder inside a session's folder that holds one folder for each of its helpers.
pub(crate) const HELPERS_FOLDER: &str = "helpers";

/// The folder of the helper number `helper`, as a path inside its session's folder. It is made as a
/// session's own is, so whatever reads a session reads a helper too.
pub(crate) fn helper_folder(helper: u32) -> PathBuf {
    Path::new(HELPERS_FOLDER).join(helper.to_string())
}

/// Reads the lines of the helper number `helper` of a session, as [`read_lines`] reads a session's
/// own, also while the helper runs.
pub fn read_helper_lines(
    sessions_dir: &Path,
    session_id: &str,
    helper: u32,
) -> Result<Vec<Line>, RecordError> {
    let helpers = sessions_dir.join(session_id).join(HELPERS_FOLDER);
    read_lines(&helpers, &helper.to_string())
}

/// The record of the helper number `helper`, as a path inside its session's folder.
pub(crate) fn helper_record(helper: u32) -> String {
    format!("{HELPERS_FOLDER}/{helper}/{RECORD_FILE}")
}
