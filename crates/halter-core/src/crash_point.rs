//! For crash tests only: aborts the process at a chosen point, such as just before or just after
//! a record line is written, so a test can stop a session at every step. Built only with the
//! `crash-points` feature, which no release build turns on.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Names the point: `before:<seq>` or `after:<seq>` for a record line, `restored:<count>` for a
/// path a rewind put back, and `snapshot-started:<count>` or `snapshot-taken:<count>` for a
/// snapshot. Paths and snapshots are counted from 1 in each process.
const VARIABLE: &str = "HALTER_CRASH_AT";

/// How many snapshots the process has started. A session takes them one after the other.
static SNAPSHOTS: AtomicUsize = AtomicUsize::new(0);

/// Aborts if the point is just before line `seq` is written.
pub(crate) fn before_line(seq: u64) {
    abort_at(&format!("before:{seq}"));
}

/// Aborts if the point is just after line `seq` is written and flushed.
pub(crate) fn after_line(seq: u64) {
    abort_at(&format!("after:{seq}"));
}

/// Aborts if the point is just after a rewind has put back its `count`th path.
pub(crate) fn after_restored_path(count: usize) {
    abort_at(&format!("restored:{count}"));
}

/// Aborts if the point is just after a snapshot has started.
pub(crate) fn snapshot_started() {
    let count = SNAPSHOTS.fetch_add(1, Ordering::Relaxed) + 1;
    abort_at(&format!("snapshot-started:{count}"));
}

/// Aborts if the point is just after the process's latest snapshot was taken.
pub(crate) fn snapshot_taken() {
    let count = SNAPSHOTS.load(Ordering::Relaxed);
    abort_at(&format!("snapshot-taken:{count}"));
}

fn abort_at(point: &str) {
    if std::env::var(VARIABLE).is_ok_and(|chosen| chosen == point) {
        // An abort runs no destructors and flushes nothing, as near to a kill as a process can
        // do to itself.
        std::process::abort();
    }
}
