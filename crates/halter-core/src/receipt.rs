//! The receipt of a rewind: what it put back, what it left alone and what it can't reach.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::CalledServer;

/// What a rewind takes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RewindKind {
    /// The files and the conversation.
    FilesAndConversation,
    /// The conversation. The files stay as they are.
    Conversation,
    /// The files. The conversation stays as it is.
    Files,
}

/// What a rewind did, and what it could not do.
///
/// A path is as seen from the workspace's root. A path that is not UTF-8 is written with
/// escapes, so it names the file for a reader and can't be used to open it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Receipt {
    /// The paths that were put back, up to the number a receipt names.
    pub restored: Vec<RestoredPath>,
    /// How many more paths were put back than `restored` names.
    pub more_restored: u64,
    /// The paths that were left as they are, up to the number a receipt names.
    pub left_alone: Vec<LeftAlonePath>,
    /// How many more paths were left as they are than `left_alone` names.
    pub more_left_alone: u64,
    /// How many of the paths left as they are changed between two calls while a background job ran,
    /// those that `left_alone` does not name too. A rewind that includes them puts them back.
    #[serde(default, skip_serializing_if = "crate::approval::is_zero")]
    pub left_beside_jobs: u64,
    /// The background jobs that were running, which the rewind stopped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped_jobs: Vec<StoppedJob>,
    /// What no snapshot covers.
    pub not_tracked: NotTracked,
    /// Where the user's own repository stood at the target and stands now, or none when nothing
    /// about it changed or there is none.
    pub repository: Option<RepositoryChange>,
    /// What commands may have changed outside the workspace since the target.
    pub outside: Vec<OutsideAction>,
    /// The calls to MCP servers since the target that may have changed something, which are all but
    /// those to a tool the user marks `read`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside_calls: Vec<OutsideCall>,
    /// Whether the hosts that commands reached are known. A session without Halter's proxy
    /// doesn't know them.
    pub network_known: bool,
    /// How many calls since the target ran without a checkpoint, so their changes were left.
    pub calls_without_checkpoint: u32,
    /// Why a rewind that takes back files touched none, or none when it ran.
    pub files_untouched: Option<FilesUntouched>,
    /// Why the files of a rewind that was cut off could not be finished, so that some of its
    /// paths may be back and others not. None when they were finished, or nothing cut it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_unfinished: Option<FilesUntouched>,
}

/// A background job that a rewind stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoppedJob {
    /// Its number.
    pub job: u32,
    /// The command.
    pub command: String,
}

/// One path a rewind put back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RestoredPath {
    /// The path.
    pub path: String,
    /// What was done to it.
    pub action: RestoreAction,
    /// The background jobs that ran while it changed, by number, so the change may be theirs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside_jobs: Vec<u32>,
}

/// What a rewind did to a path it put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RestoreAction {
    /// The file was changed since, and has its old contents again.
    ContentsPutBack,
    /// The file was deleted since, and is there again.
    BroughtBack,
    /// The file was created since, and is gone again.
    Removed,
}

/// One path a rewind left as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LeftAlonePath {
    /// The path.
    pub path: String,
    /// Why it was left.
    #[serde(flatten)]
    pub reason: LeftAloneReason,
}

/// Why a rewind left a path as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum LeftAloneReason {
    /// Something other than Halter changed it since the target.
    ChangedOutsideHalter,
    /// It moved in or out of what a snapshot covers.
    CoverageChanged,
    /// It changed while a command was cut off, so nobody can tell who changed it.
    CutOff,
    /// It changed between two calls while background jobs of the session ran, so nobody can tell
    /// whether a job changed it or someone else did.
    ChangedBesideJobs {
        /// The jobs that ran, by number.
        jobs: Vec<u32>,
    },
    /// Another session changed it, or may have, while one of this session's calls ran.
    OtherSession {
        /// The other session's id.
        session_id: String,
    },
    /// A file Halter did not write stands in its way.
    Blocked {
        /// The path in the way.
        by: String,
    },
    /// The boundary refused the write.
    RefusedByBoundary,
    /// It changed while the rewind ran.
    ChangedDuringRewind,
    /// It could not be written.
    WriteFailed {
        /// What went wrong, in one line.
        problem: String,
    },
}

/// What was in or near the workspace that no snapshot covers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotTracked {
    /// The folders the workspace ignores.
    pub ignored_folders: Vec<String>,
    /// The files over the size limit whose size or time changed since the target.
    pub changed_large_files: Vec<String>,
    /// The files Halter could not read.
    pub unreadable_files: Vec<String>,
    /// The folders that are repositories of their own.
    pub nested_repositories: Vec<String>,
    /// The folders outside the workspace that commands could write to.
    pub outside_folders: Vec<String>,
    /// The files and folders whose state no snapshot had yet at the target or at the rewind. What
    /// commands changed there before then can't be told.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_known: Vec<String>,
    /// How many more paths a snapshot left out, since the store was full or the list too long.
    #[serde(default, skip_serializing_if = "crate::approval::is_zero")]
    pub more_paths: u64,
}

impl NotTracked {
    /// The place among these that holds the workspace's `file`, or is it. None for a file that the
    /// snapshots cover.
    pub(crate) fn place_of(&self, file: &str) -> Option<&str> {
        let NotTracked {
            ignored_folders,
            changed_large_files,
            unreadable_files,
            nested_repositories,
            outside_folders: _,
            not_known,
            more_paths: _,
        } = self;
        [
            ignored_folders,
            changed_large_files,
            unreadable_files,
            nested_repositories,
            not_known,
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .find(|place| Path::new(file).starts_with(place))
    }
}

/// How the user's own repository moved between a rewind's target and the rewind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositoryChange {
    /// Where it stood at the target.
    pub before: RepositoryPlace,
    /// Where it stands now.
    pub now: RepositoryPlace,
    /// Whether a branch, a tag or a stash changed besides the current branch.
    pub other_references_changed: bool,
}

/// Where a repository stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepositoryPlace {
    /// The current branch, or none when no branch is checked out.
    pub branch: Option<String>,
    /// The current commit's id, or none before the first commit.
    pub commit: Option<String>,
}

/// A command that may have changed something outside the workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutsideAction {
    /// The `seq` of the call's `tool_call_started` line.
    pub call_seq: u64,
    /// The command.
    pub command: String,
    /// The number of the background job that the command ran as, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<u32>,
    /// The hosts it reached, as the proxy counted them.
    pub hosts: Vec<String>,
    /// How many more requests it sent once `hosts` had no room left. Some of them may have been
    /// refused.
    #[serde(default, skip_serializing_if = "crate::approval::is_zero")]
    pub requests_unnamed: u64,
    /// The names of the credentials it held.
    pub credentials: Vec<String>,
    /// Whether the gate asked about it and it was allowed, by a person, the reviewer or the
    /// session's setting.
    pub allowed_when_asked: bool,
    /// Whether it was cut off, so the hosts it reached are not known.
    pub cut_off: bool,
}

/// A call to an MCP server's tool, or a push to GitHub, that may have changed something outside the
/// workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutsideCall {
    /// The `seq` of the call's `tool_call_started` line.
    pub call_seq: u64,
    /// The server and its own name for the tool.
    pub server: CalledServer,
    /// Whether the user was asked about it and it was allowed.
    pub allowed_when_asked: bool,
    /// What came of it.
    pub outcome: CallOutcome,
}

/// What came of a call to an MCP server's tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CallOutcome {
    /// The server did it.
    Done,
    /// The server said that it failed, or could not be reached.
    Failed,
    /// It was sent and got no answer, so nobody can tell whether it was done.
    NoAnswer,
}

/// Why a rewind that takes back files touched none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum FilesUntouched {
    /// The session takes no checkpoints.
    CheckpointsOff,
    /// The snapshot a rewind takes first failed.
    SnapshotFailed {
        /// Why it failed.
        failure: crate::checkpoints::CheckpointFailure,
    },
    /// A snapshot the rewind needs is no longer in the store.
    SnapshotGone,
    /// The records of the other sessions could not be listed, so what they changed is not known.
    RecordsUnread {
        /// What went wrong, in one line.
        problem: String,
    },
    /// The checkpoint store could not be read.
    StoreFailed {
        /// Why not.
        failure: crate::checkpoints::CheckpointFailure,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_no_snapshot_covers_has_the_place_that_holds_it() {
        let not_tracked = NotTracked {
            ignored_folders: vec!["target".to_owned()],
            not_known: vec!["src".to_owned()],
            ..NotTracked::default()
        };
        assert_eq!(not_tracked.place_of("target/debug/a"), Some("target"));
        assert_eq!(not_tracked.place_of("src/dates.py"), Some("src"));
        assert_eq!(not_tracked.place_of("targets/a"), None);
    }
}
