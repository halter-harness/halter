//! For crash tests only: aborts the process just before or just after a chosen record line is
//! written, so a test can stop a session at every step. Built only with the `crash-points`
//! feature, which no release build turns on.

/// Names the point, as `before:<seq>` or `after:<seq>`.
const VARIABLE: &str = "HALTER_CRASH_AT";

/// Aborts if the point is just before line `seq` is written.
pub(crate) fn before_line(seq: u64) {
    abort_at(&format!("before:{seq}"));
}

/// Aborts if the point is just after line `seq` is written and flushed.
pub(crate) fn after_line(seq: u64) {
    abort_at(&format!("after:{seq}"));
}

fn abort_at(point: &str) {
    if std::env::var(VARIABLE).is_ok_and(|chosen| chosen == point) {
        // An abort runs no destructors and flushes nothing, as near to a kill as a process can
        // do to itself.
        std::process::abort();
    }
}
