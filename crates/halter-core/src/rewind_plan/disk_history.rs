//! What a record says about the workspace's files since one of its lines: which stretches of
//! time lie between its snapshots, and whose changes each holds.

use jiff::Timestamp;

use crate::checkpoint_store::difference::SnapshotPair;
use crate::event::{Entry, Line};

/// The stretches between a session's snapshots, in the order they happened.
#[derive(Debug)]
pub(super) struct DiskHistory {
    /// Each begins with the snapshot the one before it ended with.
    pub(super) stretches: Vec<Stretch>,
    /// The first snapshot after the target and the one of now. They are the same one when the
    /// session has taken none in between.
    pub(super) overall: SnapshotPair,
    /// How many calls ran without a snapshot on both sides. What they changed counts as
    /// someone else's.
    pub(super) calls_without_checkpoint: u32,
    /// What had begun and not ended by the record's last line.
    pub(super) unfinished: Option<Begun>,
}

/// The time between two snapshots.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stretch {
    pub(super) between: SnapshotPair,
    pub(super) whose: Whose,
}

/// Whose changes a stretch holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Whose {
    /// Those of a call of the session, or of a rewind of it.
    Session(Span),
    /// Those of a call or a rewind that was cut off, and of anyone who changed a file before a
    /// later process took its second snapshot.
    CutOff(Span),
    /// Those of anyone else.
    Others,
}

/// When something ran. It may have begun a little later and ended a little earlier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) began: Timestamp,
    pub(super) ended: Timestamp,
}

impl Span {
    pub(super) fn overlaps(self, other: Span) -> bool {
        self.began <= other.ended && other.began <= self.ended
    }
}

/// Something that has begun and changes files until it ends.
#[derive(Debug)]
pub(super) struct Begun {
    before: Option<String>,
    began: Timestamp,
}

impl Begun {
    /// The snapshots on both sides and the time between them, if it ended with the snapshot
    /// `after` at the time `ended`. None when it began without a snapshot.
    pub(super) fn until(self, after: &str, ended: Timestamp) -> Option<(SnapshotPair, Span)> {
        let between = SnapshotPair {
            before: self.before?,
            after: after.to_owned(),
        };
        let span = Span {
            began: self.began,
            ended,
        };
        Some((between, span))
    }
}

impl DiskHistory {
    /// The history after the line `target` of `lines`, up to `now`, the snapshot of the
    /// workspace as it is. What had begun by the last line and not ended counts as cut off.
    ///
    /// It reads every line in the record's order, whichever branch it is on, since the disk has
    /// one history and a rewind doesn't change what happened to it.
    pub(super) fn since(lines: &[Line], target: u64, now: &str) -> DiskHistory {
        let mut reader = Reader::default();
        let mut last_line = None;
        for line in lines {
            if line.seq > target {
                // The first snapshot of a call is taken before the call's line is written and
                // after the line before that.
                reader.read(line, last_line.unwrap_or(line.ts));
            }
            last_line = Some(line.ts);
        }
        let whose = match &reader.unfinished {
            Some(begun) if begun.before.is_some() => Whose::CutOff(Span {
                began: begun.began,
                ended: Timestamp::MAX,
            }),
            Some(_) | None => Whose::Others,
        };
        reader.add(now, whose);
        let first = reader.stretches.first();
        DiskHistory {
            overall: SnapshotPair {
                before: first
                    .map_or(now, |stretch| &stretch.between.before)
                    .to_owned(),
                after: now.to_owned(),
            },
            stretches: reader.stretches,
            calls_without_checkpoint: reader.calls_without_checkpoint,
            unfinished: reader.unfinished,
        }
    }
}

/// The last snapshot that a line after `target` names, or none when none does.
pub(super) fn latest_snapshot(lines: &[Line], target: u64) -> Option<&str> {
    let mut after = lines.iter().rev().take_while(|line| line.seq > target);
    after.find_map(|line| match &line.entry {
        Entry::ToolCallStarted {
            workspace_before: snapshot,
            ..
        }
        | Entry::RewindStarted {
            workspace_before: snapshot,
            ..
        }
        | Entry::ToolCallFinished {
            workspace_after: snapshot,
            ..
        }
        | Entry::Rewound {
            workspace_after: snapshot,
            ..
        } => snapshot.as_deref(),
        _ => None,
    })
}

/// Builds a history from the lines of a record, one after the other.
#[derive(Default)]
struct Reader {
    stretches: Vec<Stretch>,
    latest: Option<String>,
    calls_without_checkpoint: u32,
    unfinished: Option<Begun>,
}

impl Reader {
    fn read(&mut self, line: &Line, line_before: Timestamp) {
        match &line.entry {
            Entry::ToolCallStarted {
                workspace_before, ..
            }
            | Entry::RewindStarted {
                workspace_before, ..
            } => {
                if let Some(before) = workspace_before {
                    self.add(before, Whose::Others);
                }
                self.unfinished = Some(Begun {
                    before: workspace_before.clone(),
                    began: line_before,
                });
            }
            Entry::ToolCallFinished {
                workspace_after,
                closed_late,
                ..
            } => {
                // A call that never started has no snapshot and changed nothing.
                if let Some(call) = self.unfinished.take() {
                    let has_both = call.before.is_some() && workspace_after.is_some();
                    self.calls_without_checkpoint += u32::from(!has_both);
                    self.end(&call, workspace_after.as_deref(), *closed_late, line.ts);
                }
            }
            Entry::Rewound {
                workspace_after,
                closed_late,
                ..
            } => {
                if let Some(rewind) = self.unfinished.take() {
                    self.end(&rewind, workspace_after.as_deref(), *closed_late, line.ts);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, begun: &Begun, after: Option<&str>, closed_late: bool, ended: Timestamp) {
        let span = Span {
            began: begun.began,
            ended,
        };
        let whose = match (&begun.before, closed_late) {
            // Its changes can't be told from those made before it.
            (None, _) => Whose::Others,
            (Some(_), true) => Whose::CutOff(span),
            (Some(_), false) => Whose::Session(span),
        };
        if let Some(after) = after {
            self.add(after, whose);
        }
    }

    /// Adds the stretch from the latest snapshot to this one.
    fn add(&mut self, snapshot: &str, whose: Whose) {
        if let Some(before) = self.latest.replace(snapshot.to_owned()) {
            let after = snapshot.to_owned();
            let between = SnapshotPair { before, after };
            self.stretches.push(Stretch { between, whose });
        }
    }
}
