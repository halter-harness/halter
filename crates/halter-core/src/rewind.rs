//! Takes a session back to an earlier line: what a client asks for, what the files get, and the
//! receipt that says what was done.

pub mod differences;
mod masked_names;
pub(crate) mod message;
mod restoring;
pub mod session_changes;

use std::path::Path;

use jiff::Timestamp;

use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::Line;
use crate::grant::Mask;
use crate::outside_actions::{OutsideReach, outside_reach};
use crate::receipt::{
    FilesUntouched, LeftAlonePath, LeftAloneReason, NotTracked, Receipt, RestoredPath, RewindKind,
};
use crate::rewind_plan::other_calls::calls_of_other_sessions;
use crate::rewind_plan::{
    ChangedBySession, RewindPlan, RewindRequest, changed_by_session, plan_rewind,
};
use crate::rewind_targets::rewind_targets;
use crate::workspace_path::WorkspacePath;
use masked_names::{masked_changes, masked_reason, masked_receipt};
pub(crate) use masked_names::{masked_failure, masked_summary};

pub(crate) use crate::rewind::restoring::restore;

/// How many paths a receipt names in each of its lists. The rest are counted.
const NAMED_PATHS: usize = 500;

/// A rewind that a client asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RewindTo {
    /// The `seq` of the line to go back to, one that
    /// [`rewind_targets`](crate::rewind_targets::rewind_targets) lists.
    pub target: u64,
    /// What to take back.
    pub kind: RewindKind,
    /// Whether to put back what changed while a command was cut off as well.
    pub include_interrupted: bool,
}

/// Why a rewind was not done. No line of it is in the record, and no file was touched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RewindRefused {
    /// The line is not one a rewind can go back to.
    #[error("line {0} is not one a rewind can go back to")]
    NotATarget(u64),
    /// An older Halter started the session, and its record has no place for a rewind.
    #[error("an older Halter started this session, and such a session can't be rewound")]
    OlderRecord,
    /// The files can't be put back. A rewind of the conversation alone still can be done.
    #[error("the files can't be restored: {}", untouched_text(.0))]
    Files(FilesUntouched),
}

/// Why no file was touched, in words that go on after a colon.
pub fn untouched_text(reason: &FilesUntouched) -> String {
    match reason {
        FilesUntouched::CheckpointsOff => "the session takes no checkpoints".to_owned(),
        FilesUntouched::SnapshotFailed { failure } => {
            format!("the snapshot a rewind takes first failed: {failure}")
        }
        FilesUntouched::SnapshotGone => {
            "the checkpoint store no longer has the snapshots".to_owned()
        }
        FilesUntouched::RecordsUnread { problem } => {
            format!("the other sessions' records can't be listed: {problem}")
        }
        FilesUntouched::StoreFailed { failure } => {
            format!("the checkpoint store can't be read: {failure}")
        }
    }
}

/// The session that is rewound.
#[derive(Clone, Copy)]
pub(crate) struct RewoundSession<'a> {
    /// Its whole record.
    pub(crate) lines: &'a [Line],
    pub(crate) id: &'a str,
    pub(crate) sessions_dir: &'a Path,
    /// The workspace, a path with its links followed.
    pub(crate) workspace: &'a Path,
    /// What works on its checkpoint store, or none when it takes no checkpoints.
    pub(crate) jobs: Option<&'a StoreJobs>,
    /// Hides the credentials it was granted in the names it tells of.
    pub(crate) mask: &'a Mask,
}

/// What a rewind does to the files.
pub(crate) enum FilesPart {
    /// Nothing: it takes back the conversation alone.
    NotAsked,
    /// Nothing, for this reason, although it takes back files.
    Untouched(FilesUntouched),
    /// Nothing more than what a process that was cut off did, for this reason.
    Unfinished(FilesUntouched),
    /// What the plan says.
    Planned(Box<PlannedFiles>),
}

/// The plan of a rewind, and what reads the contents it puts back.
#[derive(Clone)]
pub(crate) struct PlannedFiles {
    pub(crate) plan: RewindPlan,
    pub(crate) jobs: StoreJobs,
}

impl RewoundSession<'_> {
    /// What the rewind `to` does to the files, from the workspace as the snapshot `now` holds it.
    /// It changes nothing.
    ///
    /// `now` is the snapshot the rewind has just taken, or why that failed. It is none when the
    /// session takes no checkpoints. Then the conversation can still go back, and a rewind of the
    /// files alone is refused.
    pub(crate) async fn prepare(
        self,
        to: RewindTo,
        now: Option<&Result<String, CheckpointFailure>>,
        clock: &impl Clock,
    ) -> Result<FilesPart, RewindRefused> {
        let planned = match (to.kind, now) {
            (RewindKind::Conversation, _) => return Ok(FilesPart::NotAsked),
            (RewindKind::FilesAndConversation, None) => {
                return Ok(FilesPart::Untouched(FilesUntouched::CheckpointsOff));
            }
            (RewindKind::Files, None) => Err(FilesUntouched::CheckpointsOff),
            (_, Some(Err(failure))) => Err(FilesUntouched::SnapshotFailed {
                failure: failure.clone(),
            }),
            (_, Some(Ok(now))) => self.plan(to, (now, clock.now()), clock).await,
        };
        match planned {
            Ok(planned) => Ok(FilesPart::Planned(planned)),
            Err(reason) => Err(RewindRefused::Files(masked_reason(reason, self.mask))),
        }
    }

    /// The plan of the rewind `to`, from the snapshot `now` and the time it was taken.
    pub(crate) async fn plan(
        self,
        to: RewindTo,
        (now, time): (&str, Timestamp),
        clock: &impl Clock,
    ) -> Result<Box<PlannedFiles>, FilesUntouched> {
        let jobs = self.jobs.ok_or(FilesUntouched::CheckpointsOff)?;
        let since = self
            .lines
            .iter()
            .find(|line| line.seq == to.target)
            .map_or(Timestamp::MIN, |line| line.ts);
        let others = calls_of_other_sessions(
            self.sessions_dir,
            self.workspace,
            self.id,
            since,
            (now, time),
        );
        let others = others.map_err(|error| FilesUntouched::RecordsUnread {
            problem: error.to_string(),
        })?;
        let request = RewindRequest {
            lines: self.lines,
            target: to.target,
            now,
            include_interrupted: to.include_interrupted,
        };
        let plan = plan_rewind(&request, &others, jobs, clock).await?;
        let jobs = jobs.clone();
        Ok(Box::new(PlannedFiles { plan, jobs }))
    }

    /// Finishes the receipt of the rewind `to`, which so far tells only of files, and writes what
    /// the model is told, if there is anything it has to know.
    pub(crate) async fn conclude(
        self,
        to: RewindTo,
        receipt: Receipt,
        clock: &impl Clock,
    ) -> (Receipt, Option<String>) {
        let reach = outside_reach(self.lines, to.target, self.workspace);
        let (calls, commands) = (reach.calls, reach.commands);
        let own_folders = reach.own_folders.clone();
        let receipt = masked_receipt(with_outside(receipt, reach), self.mask);
        let own_folders: Vec<String> = own_folders
            .iter()
            .map(|name| self.mask.text(name))
            .collect();
        // What Halter's own folders hold is no part of what the conversation says, so on their
        // own they are nothing to tell the model.
        let mut told = receipt.clone();
        let folders = &mut told.not_tracked.outside_folders;
        folders.retain(|folder| !own_folders.contains(folder));
        let message = self.message(to, &told, (calls, commands), clock).await;
        (receipt, message)
    }

    /// What the model is told after the rewind `to` with this `receipt`. `calls` ran since the
    /// target, of which `commands` were commands.
    async fn message(
        self,
        to: RewindTo,
        receipt: &Receipt,
        (calls, commands): (u32, u32),
        clock: &impl Clock,
    ) -> Option<String> {
        if let Some(reason) = &receipt.files_unfinished {
            return message::after_unfinished_files(reason, receipt, commands);
        }
        match (to.kind, &receipt.files_untouched) {
            (RewindKind::Files, _) => message::after_files(receipt),
            (RewindKind::FilesAndConversation, None) => {
                message::after_files_and_conversation(receipt, commands)
            }
            (RewindKind::FilesAndConversation, Some(_)) | (RewindKind::Conversation, _) => {
                let changed = self.changed_since(to.target, calls, clock).await;
                let mut changed = masked_changes(changed, self.mask);
                changed.not_tracked = by_calls(calls, changed.not_tracked);
                changed.not_covered_unread &= calls > 0;
                let folders = &receipt.not_tracked.outside_folders;
                changed.not_tracked.outside_folders.clone_from(folders);
                message::after_conversation(&changed, receipt, commands)
            }
        }
    }

    /// The receipt of the rewind `to`, which does `files`, as if every path goes as planned.
    pub(crate) fn preview(self, to: RewindTo, files: FilesPart) -> Receipt {
        let reach = outside_reach(self.lines, to.target, self.workspace);
        masked_receipt(with_outside(planned_receipt(files), reach), self.mask)
    }

    /// What the session changed after the line `target`. When its snapshots can't tell, each of
    /// its `calls` since counts as one without a checkpoint.
    async fn changed_since(self, target: u64, calls: u32, clock: &impl Clock) -> ChangedBySession {
        let unknown = ChangedBySession {
            calls_without_checkpoint: calls,
            ..ChangedBySession::default()
        };
        match self.jobs {
            None => unknown,
            Some(jobs) => changed_by_session(self.lines, target, jobs, clock)
                .await
                .unwrap_or(unknown),
        }
    }
}

/// The receipt with what commands did outside the workspace.
fn with_outside(mut receipt: Receipt, reach: OutsideReach) -> Receipt {
    receipt.not_tracked = by_calls(reach.calls, receipt.not_tracked);
    receipt.not_tracked.outside_folders = reach.folders;
    receipt.outside = reach.actions;
    receipt.outside_calls = reach.outside_calls;
    receipt.network_known = reach.network_known;
    receipt
}

/// What no snapshot covers, as far as the `calls` since the target may have changed it. With
/// none it is not Halter's doing, so nothing is named.
fn by_calls(calls: u32, not_tracked: NotTracked) -> NotTracked {
    match calls {
        0 => NotTracked::default(),
        _ => not_tracked,
    }
}

/// Checks that `to` names a line that the session with these `lines` can go back to.
pub(crate) fn check_target(lines: &[Line], to: RewindTo) -> Result<(), RewindRefused> {
    rewind_targets(lines)?
        .iter()
        .any(|target| target.seq == to.target)
        .then_some(())
        .ok_or(RewindRefused::NotATarget(to.target))
}

/// What a receipt tells of `files` before a rewind does them.
fn planned_receipt(files: FilesPart) -> Receipt {
    match files {
        FilesPart::NotAsked => Receipt::default(),
        FilesPart::Untouched(reason) => untouched_receipt(reason),
        FilesPart::Unfinished(reason) => unfinished_receipt(reason),
        FilesPart::Planned(files) => {
            let plan = files.plan;
            let restored = plan
                .restore
                .iter()
                .map(|path| Ok(path.put_back()))
                .collect();
            receipt(plan, restored)
        }
    }
}

/// The receipt of a rewind that touched no file for this `reason`.
pub(crate) fn untouched_receipt(reason: FilesUntouched) -> Receipt {
    Receipt {
        files_untouched: Some(reason),
        ..Receipt::default()
    }
}

/// The receipt of a rewind that was cut off and whose files can't be finished for this `reason`.
pub(crate) fn unfinished_receipt(reason: FilesUntouched) -> Receipt {
    Receipt {
        files_unfinished: Some(reason),
        ..Receipt::default()
    }
}

/// What became of each path the plan was to put back.
pub(crate) type Restored = Vec<Result<RestoredPath, LeftAlonePath>>;

/// The receipt of a rewind that followed `plan`, of which `restored` came.
pub(crate) fn receipt(plan: RewindPlan, restored: Restored) -> Receipt {
    let mut receipt = Receipt {
        not_tracked: plan.not_tracked,
        repository: plan.repository,
        calls_without_checkpoint: plan.calls_without_checkpoint,
        ..Receipt::default()
    };
    receipt.left_alone = plan
        .left_alone
        .into_iter()
        .map(|(path, reason)| left_alone(&path, reason))
        .collect();
    for path in restored {
        match path {
            Ok(path) => receipt.restored.push(path),
            Err(path) => receipt.left_alone.push(path),
        }
    }
    receipt.restored.sort_by(|a, b| a.path.cmp(&b.path));
    receipt.left_alone.sort_by(|a, b| a.path.cmp(&b.path));
    receipt.more_restored = cut(&mut receipt.restored);
    receipt.more_left_alone = cut(&mut receipt.left_alone);
    receipt
}

fn left_alone(path: &WorkspacePath, reason: LeftAloneReason) -> LeftAlonePath {
    LeftAlonePath {
        path: path.to_string(),
        reason,
    }
}

/// Keeps as many paths as a receipt names, and returns how many more there were.
fn cut<T>(paths: &mut Vec<T>) -> u64 {
    let more = paths.len().saturating_sub(NAMED_PATHS);
    paths.truncate(NAMED_PATHS);
    more as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipt::RestoreAction;

    #[test]
    fn a_receipt_names_the_first_500_paths_of_each_list_and_counts_the_rest() {
        let name = |number: usize| format!("file-{number:03}");
        let plan = RewindPlan {
            left_alone: (0..502)
                .rev()
                .map(|number| {
                    let path = WorkspacePath::new(name(number)).unwrap();
                    (path, LeftAloneReason::ChangedOutsideHalter)
                })
                .collect(),
            calls_without_checkpoint: 3,
            ..RewindPlan::default()
        };
        let restored = (0..501).rev().map(|number| {
            Ok(RestoredPath {
                path: name(number),
                action: RestoreAction::Removed,
            })
        });

        let receipt = receipt(plan, restored.collect());

        let restored: Vec<_> = receipt.restored.iter().map(|path| &path.path).collect();
        let left: Vec<_> = receipt.left_alone.iter().map(|path| &path.path).collect();
        let named: Vec<String> = (0..500).map(name).collect();
        assert_eq!(restored, named.iter().collect::<Vec<_>>());
        assert_eq!(left, named.iter().collect::<Vec<_>>());
        assert_eq!((receipt.more_restored, receipt.more_left_alone), (1, 2));
        assert_eq!(receipt.calls_without_checkpoint, 3);
    }
}
