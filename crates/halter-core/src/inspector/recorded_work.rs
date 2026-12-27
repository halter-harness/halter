//! Reads the work of a recorded session from its record and its project's checkpoints, for an
//! inspector.

use std::collections::BTreeSet;
use std::path::Path;

use super::ToInspect;
use crate::clock::Clock;
use crate::event::Line;
use crate::grant::Mask;
use crate::manifest::Manifest;
use crate::receipt::FilesUntouched;
use crate::report::edited_files;
use crate::rewind::RewoundSession;
use crate::rewind::session_changes::names_a_snapshot;
use crate::rewind::work_diff::without_snapshots;
use crate::rewind_plan::snapshot_at_the_start;
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::session_checkpoints::CheckpointSetup;

/// The work of a recorded session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedWork {
    /// What an inspector is told of it.
    pub work: ToInspect,
    /// Why there is no diff of what the session changed, when there is none. The inspector then gets
    /// the names of the files that the edit tool changed, and no failing test counts by itself.
    pub no_diff: Option<FilesUntouched>,
}

/// The work of the session that began with `manifest` and whose whole record is `lines`, as it lies
/// in the workspace now.
///
/// It takes one snapshot of the workspace, in the name of the session `for_session`, changes no file
/// and writes no line. The caller holds the lock of the session of `lines`, so that nothing of it
/// changes meanwhile. A file that somebody else changed since is only named. A credential that
/// `sandbox` hides is hidden in what this returns too.
///
/// Fails when no snapshot can be taken, since nothing could then put back what an inspector changes.
pub async fn recorded_work(
    (manifest, lines): (&Manifest, &[Line]),
    sessions_dir: &Path,
    checkpoints: &CheckpointSetup,
    for_session: &str,
    sandbox: Option<&SessionSandbox>,
    clock: &impl Clock,
) -> Result<RecordedWork, FilesUntouched> {
    let now = checkpoints.take_one(for_session, clock).await;
    let now = now
        .ok_or(FilesUntouched::CheckpointsOff)?
        .map_err(|failure| FilesUntouched::SnapshotFailed { failure })?;
    let mask = sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    let session = RewoundSession {
        lines,
        id: &manifest.session_id,
        sessions_dir,
        workspace: Path::new(&manifest.workspace),
        jobs: checkpoints.jobs(),
        mask: &mask,
    };
    Ok(work_up_to(session, now, clock).await)
}

/// The work of `session` up to the snapshot `now`.
pub(crate) async fn work_up_to(
    session: RewoundSession<'_>,
    now: String,
    clock: &impl Clock,
) -> RecordedWork {
    let read = diff_and_files_before(session, now, clock).await;
    let (changed, files_before, no_diff) = match read {
        Ok((diff, files_before)) => (diff, files_before, None),
        Err(why) => {
            let names = without_snapshots(&edited_files(session.lines));
            (session.mask.text(&names), BTreeSet::new(), Some(why))
        }
    };
    RecordedWork {
        work: ToInspect::of_session(session.lines, &changed, files_before),
        no_diff,
    }
}

/// What `session` changed up to the snapshot `now`, and the files that the project had before. No
/// file is known to have been there when something could write before the first snapshot.
async fn diff_and_files_before(
    session: RewoundSession<'_>,
    now: String,
    clock: &impl Clock,
) -> Result<(String, BTreeSet<String>), FilesUntouched> {
    let start = snapshot_at_the_start(session.lines, &now);
    // Its own checkpoints were off, whatever they are now, so a diff would show no change at all.
    if start.is_none() && !names_a_snapshot(session.lines) {
        return Err(FilesUntouched::CheckpointsOff);
    }
    let diff = session.work_diff(Some(Ok(now)), clock.now(), clock).await?;
    let (Some(start), Some(jobs)) = (start, session.jobs) else {
        return Ok((diff, BTreeSet::new()));
    };
    let files = jobs.files(&start, clock).await;
    let files = files.map_err(|failure| FilesUntouched::StoreFailed { failure })?;
    Ok((diff, files.into_iter().collect()))
}
