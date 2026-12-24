//! Which files each call of a stretch of a session changed, from the snapshots around it.

use crate::checkpoint_store::difference::SnapshotPair;
use crate::event::{Entry, Line};

/// The snapshots around each call that a digest of the lines after `after_seq` up to `through_seq`
/// names or judges the user's check by, with the call's number. A call that lacks one of the two is
/// left out.
///
/// Those are the calls of the stretch and the ones since the last run of the check, which can be
/// older.
pub(crate) fn snapshots_around(
    path: &[&Line],
    after_seq: u64,
    through_seq: u64,
) -> Vec<(u64, SnapshotPair)> {
    let last_check = path
        .iter()
        .rfind(|line| line.seq <= through_seq && matches!(line.entry, Entry::CheckStarted { .. }))
        .map_or(after_seq, |line| line.seq);
    let since = after_seq.min(last_check);
    // Calls run one at a time, so a result belongs to the call that started last.
    let mut started = None;
    let mut around = Vec::new();
    for line in path.iter().filter(|line| line.seq <= through_seq) {
        match &line.entry {
            Entry::ToolCallStarted {
                workspace_before, ..
            } => started = workspace_before.clone().map(|before| (line.seq, before)),
            Entry::ToolCallFinished {
                workspace_after, ..
            } => {
                let pair = started.take().zip(workspace_after.clone());
                if let Some(((number, before), after)) = pair
                    && line.seq > since
                {
                    around.push((number, SnapshotPair { before, after }));
                }
            }
            _ => {}
        }
    }
    around
}
