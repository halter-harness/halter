//! What a record says about the workspace's files since one of its lines: which stretches of
//! time lie between its snapshots, and whose changes each holds.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;

use crate::approval::Question;
use crate::checkpoint_store::difference::SnapshotPair;
use crate::event::{Entry, Line};
use crate::helper_run::HelperRole;
use crate::job_ending::JobEnding;
use crate::tool::EDIT_TOOL;

/// The stretches between a session's snapshots, in the order they happened.
#[derive(Debug)]
pub(super) struct DiskHistory {
    /// Each begins with the snapshot the one before it ended with.
    pub(super) stretches: Vec<Stretch>,
    /// The first snapshot after the target and the one of now. They are the same one when the
    /// session has taken none in between.
    pub(super) overall: SnapshotPair,
    /// How many calls that could write ran without a snapshot on both sides. What they changed
    /// counts as someone else's.
    pub(super) calls_without_checkpoint: u32,
    /// When each of those calls ran, and each rewind of files with no snapshot after it.
    pub(super) without_both: Vec<Span>,
    /// When what had not ended by the record's last line began. It is cut off as far as the
    /// record says, and its span has no end.
    pub(super) unfinished: Option<Timestamp>,
    /// The background jobs that ran after the target, those that were running there too.
    pub(super) job_runs: Vec<JobRun>,
    /// When each inspection ran that ended. What it changed is mostly put back before its second
    /// snapshot, so no stretch shows it.
    pub(super) inspections: Vec<Span>,
}

/// The time between two snapshots.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Stretch {
    pub(super) between: SnapshotPair,
    pub(super) whose: Whose,
    /// The numbers of the session's background jobs that ran at some moment of it.
    pub(super) jobs: Vec<u32>,
    /// Whether it is a call of the edit tool, which writes what the model gave it.
    pub(super) is_edit: bool,
}

/// Whose changes a stretch holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Whose {
    /// Those of a call of the session.
    Session(Span),
    /// Those of a rewind of the session, which Halter made itself.
    Rewind(Span),
    /// Those of a call or a rewind that was cut off, and of anyone who changed a file before a
    /// later process took its second snapshot. Or those of an inspection that Halter could not all
    /// put back, and of anyone who changed a file meanwhile.
    CutOff(Span),
    /// Those of a background job of the session and of anyone else, which nobody can tell apart.
    /// A job ran for the whole time, and no call of the session with a snapshot before it. Or a job
    /// ran at some moment of an inspection.
    BesideJobs(Span),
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

/// One run of a background job.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct JobRun {
    /// The snapshot just before it, if there is one.
    pub(super) before: Option<String>,
    /// The snapshot just after it, if there is one.
    pub(super) after: Option<String>,
    /// When it ran, up to the last line known to come from its process where nobody wrote down
    /// when it ended.
    pub(super) span: Span,
    pub(super) end: RunEnd,
}

/// What the record says about the end of a background job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunEnd {
    /// It ended while its session ran.
    Seen,
    /// It ended with the process that ran it.
    CutOff,
    /// Nothing: it runs, or it ended with its process and no later one has opened the session.
    NotSeen,
}

/// A background job that has started.
#[derive(Debug)]
struct StartedJob {
    before: Option<String>,
    began: Timestamp,
    began_by: Timestamp,
    /// The last line of its process, once a later process has taken the session over.
    cut_off_at: Option<Timestamp>,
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
    /// A call of the edit tool.
    Edit,
    /// A run of the user's check. When Halter dies as it runs, no line ever ends it.
    Check,
    /// An inspection of the work. Halter puts back what it changed, and when Halter dies as it runs,
    /// no line ever ends it.
    Inspection,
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
        // Lines about jobs that ended after the second snapshot of the call that has not ended.
        let mut after_the_call = Vec::new();
        for line in lines {
            // The first snapshot of a call is taken before the call's line is written and after
            // the line before that.
            let line_before = last_line.unwrap_or(line.ts);
            if line.seq > target {
                reader.read(line, line_before);
            }
            let after_target = line.seq > target;
            if reader.asks_after_the_call && matches!(line.entry, Entry::JobEnded { .. }) {
                after_the_call.push((line, line_before, after_target));
            } else {
                if !reader.asks_after_the_call {
                    reader.follow_later(&mut after_the_call);
                }
                // A job that was running at the target changes files after it too.
                reader.follow_jobs(line, line_before, after_target);
            }
            last_line = Some(line.ts);
        }
        let last_line = last_line.unwrap_or(Timestamp::MAX);
        // The snapshot of a call that never ended is `now`, which comes after theirs.
        reader.follow_later(&mut after_the_call);
        let unfinished = reader.unfinished.take();
        let began = unfinished.as_ref().map(|begun| begun.began);
        if let Some(begun) = unfinished {
            reader.end(&begun, Some(now), true, Timestamp::MAX);
        }
        reader.add(now, Whose::Others, (last_line, Timestamp::MAX));
        let job_runs = reader.take_job_runs(last_line);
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
            job_runs,
            inspections: reader.inspections,
        }
    }
}

/// The last snapshot that a line after `target` names, or none when none does.
pub(crate) fn latest_snapshot(lines: &[Line], target: u64) -> Option<&str> {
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
        }
        | Entry::JobStarted {
            workspace_before: snapshot,
            ..
        }
        | Entry::JobEnded {
            workspace_after: snapshot,
            ..
        }
        | Entry::HelperStarted {
            workspace_before: snapshot,
            ..
        }
        | Entry::Inspected {
            workspace_after: snapshot,
            ..
        } => snapshot.as_deref(),
        _ => None,
    })
}

/// The snapshot of the workspace from before the session of `lines`, a whole record, changed anything
/// in it. It is `now`, the one of the workspace as it is, when nothing the session did could write.
/// None when something that could write ran without a snapshot, so what it made may be in the first one.
pub(crate) fn snapshot_at_the_start(lines: &[Line], now: &str) -> Option<String> {
    let history = DiskHistory::since(lines, 0, now);
    let mut jobs = history.job_runs.iter();
    let is_seen = history.calls_without_checkpoint == 0 && jobs.all(|job| job.before.is_some());
    is_seen.then_some(history.overall.before)
}

/// Whether `lines`, a whole record, ends inside a call, a run of the check, an inspection or a rewind
/// that can change files, so no snapshot says what it did.
pub(crate) fn ends_inside_a_change(lines: &[Line]) -> bool {
    let mut reader = Reader::default();
    for line in lines {
        reader.read(line, line.ts);
        reader.follow_jobs(line, line.ts, true);
    }
    reader.unfinished.is_some()
}

/// Builds a history from the lines of a record, one after the other.
#[derive(Default)]
struct Reader {
    stretches: Vec<Stretch>,
    latest: Option<Latest>,
    calls_without_checkpoint: u32,
    without_both: Vec<Span>,
    unfinished: Option<Begun>,
    /// Whether the call that has not ended took its second snapshot already. It has when it asks
    /// about the hosts its command was refused, while its own line still has to come.
    asks_after_the_call: bool,
    /// The jobs that are running, by number.
    running: BTreeMap<u32, StartedJob>,
    /// Those that ran at some moment since the latest snapshot.
    ran_since: BTreeSet<u32>,
    /// Whether there was a moment since then with no job running, so that a change can be from
    /// before or after all of them.
    had_no_job: bool,
    job_runs: Vec<JobRun>,
    inspections: Vec<Span>,
    /// Whether the inspection that has not ended left a change that Halter could not put back.
    left_a_change: bool,
}

/// The latest snapshot a reader has come to.
struct Latest {
    snapshot: String,
    /// The earliest moment it can have been taken.
    taken: Timestamp,
}

impl Reader {
    fn read(&mut self, line: &Line, line_before: Timestamp) {
        match &line.entry {
            Entry::ApprovalRequested {
                question: Question::Hosts { .. } | Question::Folder { .. },
                ..
            } => self.asks_after_the_call = self.unfinished.is_some(),
            // The snapshot that no line names is lost, and the call gets a later one.
            Entry::SessionResumed { .. } => self.asks_after_the_call = false,
            // Neither such a call nor a rewind of the conversation alone changes anything on the
            // disk, so it is no part of its history.
            Entry::ToolCallStarted {
                cannot_write_workspace: true,
                ..
            }
            | Entry::RewindStarted {
                workspace_before: None,
                ..
            } => {}
            Entry::ToolCallStarted {
                workspace_before, ..
            }
            | Entry::CheckStarted {
                workspace_before, ..
            }
            | Entry::HelperStarted {
                role: HelperRole::Inspector,
                workspace_before,
                ..
            }
            | Entry::RewindStarted {
                workspace_before, ..
            } => {
                // What a cut-off check or inspection changed ends with the next first snapshot.
                if let Some(cut_off) = self.unfinished.take() {
                    self.end(&cut_off, workspace_before.as_deref(), true, line_before);
                }
                if let Some(before) = workspace_before {
                    self.add(before, Whose::Others, (line_before, line.ts));
                }
                self.unfinished = Some(Begun {
                    before: workspace_before.clone(),
                    began: line_before,
                    began_by: line.ts,
                    what: match &line.entry {
                        Entry::RewindStarted { .. } => What::Rewind,
                        Entry::CheckStarted { .. } => What::Check,
                        Entry::HelperStarted { .. } => What::Inspection,
                        Entry::ToolCallStarted { name, .. } if name == EDIT_TOOL => What::Edit,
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
                let is_call_or_rewind = |begun: &mut Begun| match begun.what {
                    What::Call | What::Edit | What::Rewind => true,
                    What::Check | What::Inspection => false,
                };
                if let Some(begun) = self.unfinished.take_if(is_call_or_rewind) {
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
            Entry::Inspected {
                workspace_after,
                not_put_back,
                ..
            } => {
                if let Some(begun) = self.unfinished.take() {
                    self.left_a_change = !not_put_back.is_empty();
                    self.end(&begun, workspace_after.as_deref(), false, line.ts);
                }
            }
            _ => {}
        }
    }

    fn end(&mut self, begun: &Begun, after: Option<&str>, closed_late: bool, ended: Timestamp) {
        self.asks_after_the_call = false;
        let span = Span {
            began: begun.began,
            began_by: begun.began_by,
            ended,
        };
        if begun.before.is_none() || after.is_none() {
            self.calls_without_checkpoint += u32::from(begun.what != What::Rewind);
            self.without_both.push(span);
        }
        let whose = match (&begun.before, closed_late) {
            // Its changes can't be told from those made before it.
            (None, _) => Whose::Others,
            (Some(_), true) => Whose::CutOff(span),
            (Some(_), false) if begun.what == What::Inspection => {
                self.inspections.push(span);
                if self.left_a_change {
                    Whose::CutOff(span)
                } else if self.ran_since.is_empty() {
                    // What the inspection changed was put back, so what is left is someone else's.
                    Whose::Others
                } else {
                    Whose::BesideJobs(span)
                }
            }
            (Some(_), false) if begun.what == What::Rewind => Whose::Rewind(span),
            (Some(_), false) => Whose::Session(span),
        };
        if let Some(after) = after {
            self.add(after, whose, (begun.began, ended));
            if let Some(stretch) = self.stretches.last_mut() {
                stretch.is_edit = begun.before.is_some() && begun.what == What::Edit;
            }
        }
    }

    /// Takes in the lines about jobs that were kept until the call had ended.
    fn follow_later(&mut self, kept: &mut Vec<(&Line, Timestamp, bool)>) {
        for (line, line_before, after_target) in kept.drain(..) {
            self.follow_jobs(line, line_before, after_target);
        }
    }

    /// Takes in what `line` says about background jobs. Its snapshot counts when the line is
    /// `after_target`.
    fn follow_jobs(&mut self, line: &Line, line_before: Timestamp, after_target: bool) {
        let add = |reader: &mut Reader, snapshot: Option<&String>| match snapshot {
            // What changed while a call of the session ran counts as the call's, whatever a job
            // did meanwhile.
            Some(snapshot) if after_target && !reader.in_a_call() => {
                reader.add(snapshot, Whose::Others, (line_before, line.ts));
            }
            // The call may get no second snapshot, and then the next stretch goes on from here.
            Some(_) | None => reader.had_no_job |= reader.running.is_empty(),
        };
        match &line.entry {
            Entry::JobStarted {
                job,
                workspace_before,
                ..
            } => {
                // No call with a snapshot runs then, so what has not ended is a check or an
                // inspection that Halter died with. What it changed ends here.
                if after_target
                    && let Some(before) = workspace_before
                    && let Some(cut_off) = self.unfinished.take()
                {
                    self.end(&cut_off, Some(before), true, line_before);
                }
                add(self, workspace_before.as_ref());
                let started = StartedJob {
                    before: workspace_before.clone(),
                    began: line_before,
                    began_by: line.ts,
                    cut_off_at: None,
                };
                self.running.insert(*job, started);
                self.ran_since.insert(*job);
            }
            Entry::JobEnded {
                job,
                ending: JobEnding::FailedToStart { .. },
                ..
            } => {
                self.running.remove(job);
                self.ran_since.remove(job);
            }
            Entry::JobEnded {
                job,
                ending,
                workspace_after,
                ..
            } => {
                let Some(started) = self.running.remove(job) else {
                    return;
                };
                // Nobody saw when it was killed, so what changed up to the next snapshot may be its.
                if *ending != JobEnding::CutOff {
                    add(self, workspace_after.as_ref());
                }
                if after_target {
                    let (ended, end) = match started.cut_off_at {
                        Some(cut_off_at) => (cut_off_at, RunEnd::CutOff),
                        None => (line.ts, RunEnd::Seen),
                    };
                    let run = started.run(workspace_after.clone(), ended, end);
                    self.job_runs.push(run);
                }
            }
            Entry::SessionResumed { .. } => {
                for started in self.running.values_mut() {
                    started.cut_off_at.get_or_insert(line_before);
                }
            }
            _ => {}
        }
    }

    /// Whether a call or a rewind of the session is running that had a snapshot before it.
    fn in_a_call(&self) -> bool {
        self.unfinished
            .as_ref()
            .is_some_and(|begun| begun.before.is_some())
    }

    /// Takes out the runs of all jobs, in the order they ended, and then of those with no end in a
    /// record whose last line is from `last_line`.
    fn take_job_runs(&mut self, last_line: Timestamp) -> Vec<JobRun> {
        let mut runs = std::mem::take(&mut self.job_runs);
        let running = std::mem::take(&mut self.running);
        runs.extend(running.into_values().map(|started| {
            let (ended, end) = match started.cut_off_at {
                Some(cut_off_at) => (cut_off_at, RunEnd::CutOff),
                None => (last_line, RunEnd::NotSeen),
            };
            started.run(None, ended, end)
        }));
        runs
    }

    /// Adds the stretch from the latest snapshot to this one, which was `taken` between these two
    /// moments. With background jobs beside it, what would be anyone else's may be theirs.
    fn add(&mut self, snapshot: &str, whose: Whose, taken: (Timestamp, Timestamp)) {
        let next = Latest {
            snapshot: snapshot.to_owned(),
            taken: taken.0,
        };
        let jobs = std::mem::replace(&mut self.ran_since, self.running.keys().copied().collect());
        let had_no_job = std::mem::take(&mut self.had_no_job);
        if let Some(before) = self.latest.replace(next) {
            let whose = match whose {
                Whose::Others if !jobs.is_empty() && !had_no_job => Whose::BesideJobs(Span {
                    began: before.taken,
                    began_by: before.taken,
                    ended: taken.1,
                }),
                whose => whose,
            };
            self.stretches.push(Stretch {
                between: SnapshotPair {
                    before: before.snapshot,
                    after: snapshot.to_owned(),
                },
                whose,
                jobs: jobs.into_iter().collect(),
                is_edit: false,
            });
        }
    }
}

impl JobRun {
    /// The same run, taken to have ended then.
    pub(super) fn until(mut self, ended: Timestamp) -> JobRun {
        self.span.ended = ended;
        self
    }
}

impl StartedJob {
    fn run(self, after: Option<String>, ended: Timestamp, end: RunEnd) -> JobRun {
        JobRun {
            before: self.before,
            after,
            span: Span {
                began: self.began,
                began_by: self.began_by,
                ended,
            },
            end,
        }
    }
}
