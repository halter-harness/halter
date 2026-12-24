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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// A record of these lines after its first one. A command is a snapshot before it and one after.
    fn record(lines: &[Value]) -> Vec<Line> {
        let first = include_str!("../tests/fixtures/record.jsonl")
            .lines()
            .next();
        let first = serde_json::from_str(first.unwrap_or_default());
        let mut record: Vec<Line> = vec![first.expect("the fixture starts with a line")];
        for (seq, line) in (1..).zip(lines) {
            let mut line = line.clone();
            line["seq"] = json!(seq);
            line["parent"] = json!(seq - 1);
            line["ts"] = json!("2026-12-24T00:00:00.000Z");
            record.push(serde_json::from_value(line).expect("it is a record line"));
        }
        record
    }

    /// A call with the snapshots `<name>-before` and `<name>-after`.
    fn call(name: &str) -> [Value; 2] {
        [
            json!({"type": "tool_call_started", "call_id": name, "name": "shell", "input": {},
                "before_sha256": null, "after_sha256": null,
                "workspace_before": format!("{name}-before")}),
            json!({"type": "tool_call_finished", "call_id": name, "status": "completed",
                "output": "", "exit_code": 0, "duration_ms": 1, "bytes_left_out": 0,
                "workspace_after": format!("{name}-after")}),
        ]
    }

    fn around(lines: &[Value], after_seq: u64, through_seq: u64) -> Vec<(u64, String)> {
        let record = record(lines);
        let path: Vec<&Line> = record.iter().collect();
        snapshots_around(&path, after_seq, through_seq)
            .into_iter()
            .map(|(number, pair)| (number, format!("{} {}", pair.before, pair.after)))
            .collect()
    }

    #[test]
    fn only_calls_of_the_stretch_are_compared() {
        let lines = [call("a"), call("b"), call("c")].concat();
        let b = (3, "b-before b-after".to_owned());
        assert_eq!(around(&lines, 2, 4), [b]);
    }

    #[test]
    fn the_calls_since_the_last_check_are_compared_however_old_they_are() {
        let check = json!({"type": "check_started", "command": "make test"});
        let old = [
            &call("a")[..],
            std::slice::from_ref(&check),
            &call("b"),
            &call("c"),
        ]
        .concat();
        let numbers = |lines: &[Value], after_seq, through_seq| {
            let around = around(lines, after_seq, through_seq);
            around.iter().map(|(number, _)| *number).collect::<Vec<_>>()
        };
        assert_eq!(numbers(&old, 5, 7), [4, 6]);
        // One that ran after the stretch says nothing of it.
        let late = [&call("a")[..], &call("b"), &[check], &call("c")].concat();
        assert_eq!(numbers(&late, 2, 4), [3]);
        assert_eq!(numbers(&late, 2, 7), [3, 6]);
    }
}
