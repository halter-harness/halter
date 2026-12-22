//! Takes a session back to an earlier line: what a client asks for, what the files get, and the
//! receipt that says what was done.

mod restoring;

use std::path::Path;

use jiff::Timestamp;

use crate::checkpoint_store::store_jobs::StoreJobs;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::Line;
use crate::receipt::{
    FilesUntouched, LeftAlonePath, LeftAloneReason, Receipt, RestoredPath, RewindKind,
};
use crate::rewind_plan::other_calls::calls_of_other_sessions;
use crate::rewind_plan::{RewindPlan, RewindRequest, plan_rewind};
use crate::rewind_targets::rewind_targets;
use crate::workspace_path::WorkspacePath;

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
    #[error("the files can't be put back: {}", untouched_text(.0))]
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
        match (to.kind, now) {
            (RewindKind::Conversation, _) => Ok(FilesPart::NotAsked),
            (RewindKind::FilesAndConversation, None) => {
                Ok(FilesPart::Untouched(FilesUntouched::CheckpointsOff))
            }
            (RewindKind::Files, None) => Err(RewindRefused::Files(FilesUntouched::CheckpointsOff)),
            (_, Some(Err(failure))) => Err(RewindRefused::Files(FilesUntouched::SnapshotFailed {
                failure: failure.clone(),
            })),
            (_, Some(Ok(now))) => {
                let planned = self.plan(to, (now, clock.now()), clock).await;
                Ok(FilesPart::Planned(planned.map_err(RewindRefused::Files)?))
            }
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
}

/// Checks that `to` names a line that the session with these `lines` can go back to.
pub(crate) fn check_target(lines: &[Line], to: RewindTo) -> Result<(), RewindRefused> {
    rewind_targets(lines)?
        .iter()
        .any(|target| target.seq == to.target)
        .then_some(())
        .ok_or(RewindRefused::NotATarget(to.target))
}

/// The receipt of a rewind that does `files`, as if every path goes as planned.
pub(crate) fn planned_receipt(files: FilesPart) -> Receipt {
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
