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
    /// How many calls that could write ran without a snapshot on both sides. What they changed counts as
    /// someone else's.
    pub(super) calls_without_checkpoint: u32,
    /// When each of those calls ran, and each rewind of files with no snapshot after it.
    pub(super) without_both: Vec<Span>,
    /// When what had not ended by the record's last line began. It is cut off as far as the
    /// record says, and its span has no end.
    pub(super) unfinished: Option<Timestamp>,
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

/// When something ran. It may have ended a little earlier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    /// The earliest moment it can have begun, which is before any question about it.
    pub(super) began: Timestamp,
    /// The latest moment it can have begun.
    pub(super) began_by: Timestamp,
    pub(super) ended: Timestamp,
}

impl Span {
    pub(super) fn overlaps(self, other: Span) -> bool {
        self.began <= other.ended && other.began <= self.ended
    }
}

/// Something that has begun and changes files until it ends.
#[derive(Debug)]
struct Begun {
    before: Option<String>,
    began: Timestamp,
    began_by: Timestamp,
    what: What,
}

/// What it is that has begun.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Call,
    /// A run of the user's check. When Halter dies as it runs, no line ever ends it.
    Check,
    Rewind,
}

impl DiskHistory {
    /// The history after the line `target` of `lines`, up to `now`, the snapshot of the
    /// workspace as it is.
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
        let unfinished = reader.unfinished.take();
        let began = unfinished.as_ref().map(|begun| begun.began);
        if let Some(begun) = unfinished {
            reader.end(&begun, Some(now), true, Timestamp::MAX);
        }
        reader.add(now, Whose::Others);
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
            without_both: reader.without_both,
            unfinished: began,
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
        | Entry::CheckStarted {
            workspace_before: snapshot,
            ..
        }
        | Entry::CheckFinished {
            workspace_after: snapshot,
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
    without_both: Vec<Span>,
    unfinished: Option<Begun>,
}

impl Reader {
    fn read(&mut self, line: &Line, line_before: Timestamp) {
        match &line.entry {
            // Nothing changed on the disk, so the call is no part of its history.
            Entry::ToolCallStarted {
                cannot_write_workspace: true,
                ..
            } => {}
            Entry::ToolCallStarted {
                workspace_before, ..
            }
            | Entry::CheckStarted {
                workspace_before, ..
            }
            | Entry::RewindStarted {
                workspace_before, ..
            } => {
                // What a cut-off check changed ends with the next first snapshot.
                if let Some(cut_off) = self.unfinished.take() {
                    self.end(&cut_off, workspace_before.as_deref(), true, line_before);
                }
                if let Some(before) = workspace_before {
                    self.add(before, Whose::Others);
                }
                self.unfinished = Some(Begun {
                    before: workspace_before.clone(),
                    began: line_before,
                    began_by: line.ts,
                    what: match line.entry {
                        Entry::RewindStarted { .. } => What::Rewind,
                        Entry::CheckStarted { .. } => What::Check,
                        _ => What::Call,
                    },
                });
            }
            Entry::ToolCallFinished {
                workspace_after,
                closed_late,
                ..
            }
            | Entry::Rewound {
                workspace_after,
                closed_late,
                ..
            } => {
                // A call that never started, or can't write, has no snapshot and changed nothing.
                let begun = self.unfinished.take_if(|begun| begun.what != What::Check);
                if let Some(begun) = begun {
                    self.end(&begun, workspace_after.as_deref(), *closed_late, line.ts);
                }
            }
            Entry::CheckFinished {
                workspace_after, ..
            } => {
                if let Some(begun) = self.unfinished.take() {
                    self.end(&begun, workspace_after.as_deref(), false, line.ts);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, begun: &Begun, after: Option<&str>, closed_late: bool, ended: Timestamp) {
        let span = Span {
            began: begun.began,
            began_by: begun.began_by,
            ended,
        };
        // A rewind without a first snapshot is one of the conversation alone.
        let is_rewind = begun.what == What::Rewind;
        let changes_files = !is_rewind || begun.before.is_some();
        if changes_files && (begun.before.is_none() || after.is_none()) {
            self.calls_without_checkpoint += u32::from(!is_rewind);
            self.without_both.push(span);
        }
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
