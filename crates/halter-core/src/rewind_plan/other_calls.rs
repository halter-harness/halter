//! Finds what other sessions did to the same workspace, so that a rewind leaves it alone.

use std::fs;
use std::path::Path;

use jiff::Timestamp;

use crate::checkpoint_store::difference::SnapshotPair;
use crate::record::{in_use, read_lines, record_path};
use crate::rewind_plan::disk_history::{DiskHistory, Span, Whose};
use crate::session_list::worked_in;

/// A call or a rewind of another session, with the snapshots on both sides of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherCall {
    /// The other session's id.
    pub session_id: String,
    pub(super) between: SnapshotPair,
    pub(super) span: Span,
}

/// The calls that other sessions than `session_id` made in `workspace` and that ended after
/// `since`. One that still runs is taken to go on until `now`, the snapshot of the workspace as
/// it is and the time.
///
/// - `workspace` is a path with its links followed, as a session's first line has it.
/// - A call that was cut off is left out: anyone may have made the changes between its two
///   snapshots, so they don't say what the call did.
/// - A record that can't be read is passed over, so what its session did is not known. Failing
///   to list `sessions_dir` is an error.
pub fn calls_of_other_sessions(
    sessions_dir: &Path,
    workspace: &Path,
    session_id: &str,
    since: Timestamp,
    now: (&str, Timestamp),
) -> std::io::Result<Vec<OtherCall>> {
    let mut calls = Vec::new();
    for folder in fs::read_dir(sessions_dir)? {
        let name = folder?.file_name();
        let Some(other) = name.to_str().filter(|&name| name != session_id) else {
            continue;
        };
        let Ok(record) = record_path(sessions_dir, other) else {
            continue;
        };
        if worked_in(&record, workspace) {
            calls.extend(calls_of(sessions_dir, other, since, now));
        }
    }
    Ok(calls)
}

/// The calls of the session `id` that ended after `since`.
fn calls_of(
    sessions_dir: &Path,
    id: &str,
    since: Timestamp,
    (now, time): (&str, Timestamp),
) -> Vec<OtherCall> {
    let Ok(lines) = read_lines(sessions_dir, id) else {
        return Vec::new();
    };
    let history = DiskHistory::since(&lines, 0, now);
    let ended = history
        .stretches
        .into_iter()
        .filter_map(|stretch| match stretch.whose {
            Whose::Session(span) if span.ended >= since => Some((stretch.between, span)),
            Whose::Session(_) | Whose::CutOff(_) | Whose::Others => None,
        });
    let running = history
        .unfinished
        .and_then(|begun| begun.until(now, time))
        // A session that stopped in the middle of a call runs it no more.
        .filter(|_| in_use(sessions_dir, id).unwrap_or(false));
    let as_call = |(between, span)| OtherCall {
        session_id: id.to_owned(),
        between,
        span,
    };
    ended.chain(running).map(as_call).collect()
}
