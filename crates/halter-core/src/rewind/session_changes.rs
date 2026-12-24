//! Reads what the whole session changed in the workspace, file by file, for a person to look at.

use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::outside_actions::outside_reach;
use crate::receipt::{FilesUntouched, LeftAlonePath, NotTracked, RewindKind};
use crate::rewind::differences::{FileDifferences, differences};
use crate::rewind::masked_names::{masked_reason, masked_receipt};
use crate::rewind::{RewindTo, RewoundSession, by_calls, receipt};
use crate::rewind_plan::Include;

/// What a session has changed in its workspace since it began.
///
/// It counts from the first snapshot, whatever a rewind has taken back since, up to the workspace
/// as it is now. A path that is again as it was is not in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionChanges {
    /// The files that nobody else changed. In each, `then` is what the session found.
    pub files: FileDifferences,
    /// The first of the paths that the session changed and whose changes can't be told from
    /// someone else's, or that only one of the two snapshots covers, sorted by path.
    pub no_difference: Vec<LeftAlonePath>,
    /// How many more of those there are.
    pub more_no_difference: u64,
    /// The places that the snapshots leave out, where the session may have changed more.
    pub not_tracked: NotTracked,
    /// How many calls ran without a snapshot on both sides, so what they changed may be missing,
    /// or be taken for what the session found.
    pub calls_without_checkpoint: u32,
}

impl RewoundSession<'_> {
    /// What the session changed up to the snapshot `now`, or up to why that one failed. It is
    /// none when the session takes no checkpoints. A file that changed while a command was cut
    /// off has no difference, since anyone may have changed it before the session was resumed.
    pub(crate) async fn changes(
        self,
        now: Option<Result<String, CheckpointFailure>>,
        clock: &impl Clock,
    ) -> Result<SessionChanges, FilesUntouched> {
        let changes = self.changes_as_named(now, clock).await;
        changes.map_err(|reason| masked_reason(reason, self.mask))
    }

    async fn changes_as_named(
        self,
        now: Option<Result<String, CheckpointFailure>>,
        clock: &impl Clock,
    ) -> Result<SessionChanges, FilesUntouched> {
        let now = now
            .ok_or(FilesUntouched::CheckpointsOff)?
            .map_err(|failure| FilesUntouched::SnapshotFailed { failure })?;
        let to_the_start = RewindTo {
            target: 0,
            kind: RewindKind::Files,
            include: Include::default(),
        };
        let planned = self.plan(to_the_start, (&now, clock.now()), clock).await?;
        let files = differences(&planned, self.mask, clock)
            .await
            .map_err(|failure| FilesUntouched::StoreFailed { failure })?;
        let mut reach = outside_reach(self.lines, to_the_start.target, self.workspace);
        let mut left = receipt(planned.plan, Vec::new());
        left.not_tracked = by_calls(reach.calls, left.not_tracked);
        // Commands can always write to Halter's own folders, so those say nothing here.
        let own = &reach.own_folders;
        reach.folders.retain(|folder| !own.contains(folder));
        left.not_tracked.outside_folders = reach.folders;
        let left = masked_receipt(left, self.mask);
        Ok(SessionChanges {
            files,
            no_difference: left.left_alone,
            more_no_difference: left.more_left_alone,
            not_tracked: left.not_tracked,
            calls_without_checkpoint: left.calls_without_checkpoint,
        })
    }
}
