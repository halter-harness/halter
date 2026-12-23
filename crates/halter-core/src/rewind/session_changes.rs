//! Reads what the whole session changed in the workspace, file by file, for a person to look at.

use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::receipt::{FilesUntouched, LeftAlonePath, RewindKind};
use crate::rewind::differences::{FileDifferences, differences};
use crate::rewind::masked_names::{masked_reason, masked_receipt};
use crate::rewind::{RewindTo, RewoundSession, receipt};

/// What a session has changed in its workspace since it began.
///
/// It counts from the first snapshot, whatever a rewind has taken back since, up to the workspace
/// as it is now. A path that is again as it was is not in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionChanges {
    /// The files that nobody else changed. In each, `then` is what the session found.
    pub files: FileDifferences,
    /// The first of the paths that the session changed and whose changes can't be told from
    /// someone else's, or that a snapshot doesn't cover, sorted by path.
    pub no_difference: Vec<LeftAlonePath>,
    /// How many more of those there are.
    pub more_no_difference: u64,
    /// How many calls ran without a snapshot on both sides, so what they changed may be missing.
    pub calls_without_checkpoint: u32,
}

impl RewoundSession<'_> {
    /// What the session changed up to the snapshot `now`, or up to why that one failed. It is
    /// none when the session takes no checkpoints. A file that changed while a command was cut
    /// off counts as the session's.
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
            include_interrupted: true,
        };
        let planned = self.plan(to_the_start, (&now, clock.now()), clock).await?;
        let files = differences(&planned, self.mask, clock)
            .await
            .map_err(|failure| FilesUntouched::StoreFailed { failure })?;
        let left = masked_receipt(receipt(planned.plan, Vec::new()), self.mask);
        Ok(SessionChanges {
            files,
            no_difference: left.left_alone,
            more_no_difference: left.more_left_alone,
            calls_without_checkpoint: left.calls_without_checkpoint,
        })
    }
}
