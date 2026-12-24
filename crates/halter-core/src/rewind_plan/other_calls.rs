//! Finds what other sessions did to the same workspace, so that a rewind leaves it alone.

use std::fs;
use std::path::Path;

use jiff::{SignedDuration, Timestamp};

use crate::checkpoint_store::difference::SnapshotPair;
use crate::record::{in_use, read_lines, record_path};
use crate::rewind_plan::disk_history::{DiskHistory, Span, Whose};
use crate::session_list::workspace_of;
use crate::tool_call::SHELL_MOST_SECONDS;

/// A call or a rewind of another session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherCall {
    /// The other session's id.
    pub session_id: String,
    pub(super) changed: OtherChanges,
    pub(super) span: Span,
}

/// How much is known about what another session's call changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum OtherChanges {
    /// No more than what differs between these two snapshots.
    Between(SnapshotPair),
    /// It was cut off, and nobody took a snapshot when it ended.
    CutOff,
    /// Nothing, since the store has no snapshot on one side of it.
    NotKnown,
}

/// The calls that other sessions than `session_id` made in `workspace` and that ended after
/// `since`. One that still runs is taken to go on until `now`, the snapshot of the workspace as
/// it is and the time.
///
/// - `workspace` is a path with its links followed, as a session's first line has it.
/// - A session that worked in a folder around the workspace or inside it counts too. Its
///   snapshots are in another store, so what its calls changed is not known.
/// - A record that can't be read counts as one long call from `since` to its last change, of
///   which nothing is known. Failing to list `sessions_dir` is an error.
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
        let Some(place) = record_path(sessions_dir, other)
            .ok()
            .and_then(|record| workspace_of(&record))
        else {
            continue;
        };
        if place == workspace {
            calls.extend(calls_of(sessions_dir, other, since, now));
        } else if place.starts_with(workspace) || workspace.starts_with(&place) {
            let of_another_store = calls_of(sessions_dir, other, since, now).into_iter();
            calls.extend(of_another_store.map(|call| OtherCall {
                changed: match call.changed {
                    OtherChanges::Between(_) | OtherChanges::NotKnown => OtherChanges::NotKnown,
                    OtherChanges::CutOff => OtherChanges::CutOff,
                },
                ..call
            }));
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
    let as_call = |changed, span| OtherCall {
        session_id: id.to_owned(),
        changed,
        span,
    };
    let Ok(lines) = read_lines(sessions_dir, id) else {
        let span = Span {
            began: since,
            began_by: since,
            ended: last_change(sessions_dir, id).unwrap_or(time),
        };
        let ended_after = span.ended >= since;
        return Vec::from_iter(ended_after.then(|| as_call(OtherChanges::NotKnown, span)));
    };
    let history = DiskHistory::since(&lines, 0, now);
    // When the lock can't be looked at, the session may well run.
    let running = history
        .unfinished
        .filter(|_| in_use(sessions_dir, id).unwrap_or(true));
    let ended = |span: Span| match running {
        Some(began) if began == span.began => Span {
            ended: time,
            ..span
        },
        _ => span,
    };
    let known = history.stretches.into_iter().filter_map(|stretch| {
        let between = OtherChanges::Between(stretch.between);
        match stretch.whose {
            Whose::Session(span) => Some(as_call(between, span)),
            Whose::CutOff(span) if running == Some(span.began) => {
                Some(as_call(between, ended(span)))
            }
            Whose::CutOff(span) => Some(as_call(OtherChanges::CutOff, until_it_died(span, time))),
            Whose::Others => None,
        }
    });
    let not_known = history.without_both.into_iter().map(|span| {
        let span = until_it_died(ended(span), time);
        as_call(OtherChanges::NotKnown, span)
    });
    known
        .chain(not_known)
        .filter(|call| call.span.ended >= since)
        .collect()
}

/// The span of something cut off, up to the latest moment it can have run. It ended with its
/// process, and nobody wrote down when, but no command outlives its time limit.
fn until_it_died(span: Span, now: Timestamp) -> Span {
    let most = SignedDuration::from_secs(SHELL_MOST_SECONDS.cast_signed());
    let latest = span.began_by.checked_add(most).unwrap_or(Timestamp::MAX);
    Span {
        ended: span.ended.min(latest).min(now),
        ..span
    }
}

/// When the record of the session `id` last changed, if that can be told.
fn last_change(sessions_dir: &Path, id: &str) -> Option<Timestamp> {
    let record = record_path(sessions_dir, id).ok()?;
    let changed = fs::metadata(record).ok()?.modified().ok()?;
    Timestamp::try_from(changed).ok()
}
