//! Reads what the whole session changed in the workspace, file by file, for a person to look at.

use std::path::Path;

use jiff::Timestamp;

use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::event::Line;
use crate::grant::Mask;
use crate::manifest::Manifest;
use crate::outside_actions::outside_reach;
use crate::receipt::{FilesUntouched, LeftAlonePath, NotTracked, RewindKind};
use crate::rewind::differences::{FileDifferences, differences};
use crate::rewind::masked_names::{masked_reason, masked_receipt};
use crate::rewind::{PlannedFiles, RewindTo, RewoundSession, by_calls, receipt};
use crate::rewind_plan::{Include, ends_inside_a_change, latest_snapshot};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::session_checkpoints::CheckpointSetup;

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

/// Whether a line of `lines`, the whole record of a session, names a snapshot of its workspace.
pub fn names_a_snapshot(lines: &[Line]) -> bool {
    latest_snapshot(lines, 0).is_some()
}

/// What the session that began with `manifest` and whose whole record is `lines` changed, up to the
/// last snapshot that its record names. A call that the record ends inside of counts as one without a
/// snapshot.
///
/// It takes no snapshot, changes no file and writes no line. The caller holds the session's lock when
/// there is a `sandbox`, which is the session's. A credential that the sandbox hides is hidden in what
/// this returns too. Fails when the record names no snapshot or the store can't be read.
pub async fn recorded_changes(
    manifest: &Manifest,
    lines: &[Line],
    sessions_dir: &Path,
    checkpoints: &CheckpointSetup,
    sandbox: Option<&SessionSandbox>,
    clock: &impl Clock,
) -> Result<SessionChanges, FilesUntouched> {
    let mask = sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    let session = RewoundSession {
        lines,
        id: &manifest.session_id,
        sessions_dir,
        workspace: Path::new(&manifest.workspace),
        jobs: checkpoints.jobs(),
        mask: &mask,
    };
    let latest = latest_snapshot(lines, 0).map(|snapshot| Ok(snapshot.to_owned()));
    // What another session does later is no part of this one's changes.
    let taken = lines.last().map_or(Timestamp::MIN, |line| line.ts);
    let mut changes = session.changes(latest, taken, clock).await?;
    // The snapshot from before what was cut off stands for the one after it too.
    changes.calls_without_checkpoint += u32::from(ends_inside_a_change(lines));
    Ok(changes)
}

/// The rewind that would take back all the session did to files.
const TO_THE_START: RewindTo = RewindTo {
    target: 0,
    kind: RewindKind::Files,
    include: Include {
        interrupted: false,
        job_changes: false,
    },
};

impl RewoundSession<'_> {
    /// The plan of taking back all the session did to files up to the snapshot `now`, which was
    /// `taken` then, or up to why that one failed. It is none when the session takes no checkpoints.
    pub(super) async fn plan_to_the_start(
        self,
        now: Option<Result<String, CheckpointFailure>>,
        taken: Timestamp,
        clock: &impl Clock,
    ) -> Result<Box<PlannedFiles>, FilesUntouched> {
        let now = now
            .ok_or(FilesUntouched::CheckpointsOff)?
            .map_err(|failure| FilesUntouched::SnapshotFailed { failure })?;
        self.plan(TO_THE_START, (&now, taken), clock).await
    }

    /// What the session changed up to the snapshot `now`, which was `taken` then, or up to why that
    /// one failed. It is none when the session takes no checkpoints. A file that changed while a command was cut
    /// off has no difference, since anyone may have changed it before the session was resumed.
    pub(crate) async fn changes(
        self,
        now: Option<Result<String, CheckpointFailure>>,
        taken: Timestamp,
        clock: &impl Clock,
    ) -> Result<SessionChanges, FilesUntouched> {
        let changes = self.changes_as_named(now, taken, clock).await;
        changes.map_err(|reason| masked_reason(reason, self.mask))
    }

    async fn changes_as_named(
        self,
        now: Option<Result<String, CheckpointFailure>>,
        taken: Timestamp,
        clock: &impl Clock,
    ) -> Result<SessionChanges, FilesUntouched> {
        let planned = self.plan_to_the_start(now, taken, clock).await?;
        let files = differences(&planned, self.mask, clock)
            .await
            .map_err(|failure| FilesUntouched::StoreFailed { failure })?;
        let mut reach = outside_reach(self.lines, TO_THE_START.target, self.workspace);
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
