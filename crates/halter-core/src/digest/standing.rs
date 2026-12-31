//! Where things stood when the turns of a digest ended: the files they changed, the commands that
//! still failed and the user's check.

use std::collections::{BTreeMap, BTreeSet};

use super::jobs_listed::JobsRunning;
use super::what_ran::in_workspace;
use super::{STOOD_HEADING, ToDigest, file_name, named};
use crate::cut_text::one_line;
use crate::event::{Entry, ToolStatus};
use crate::model::Block;
use crate::past_calls::PastCall;
use crate::receipt::{LeftAlonePath, Receipt, RewindKind};
use crate::run_outside::command_outside;
use crate::tool_call::{Checked, check};
use crate::user_check::{Verdict, verdict};

/// How many files and how many commands it names.
const MOST_NAMED: usize = 50;

/// How many characters of the check's command and of one file's name it holds.
const NAME_CHARACTERS: usize = 200;

/// The section, or none when it has nothing to say. `calls` are all calls of the path.
pub(super) fn section(of: &ToDigest<'_>, calls: &BTreeMap<u64, PastCall<'_>>) -> Option<String> {
    let mut stood = Stood::default();
    for line in of.path.iter().filter(|line| line.seq <= of.through_seq) {
        match &line.entry {
            Entry::ToolCallFinished { .. } => {
                if let Some(call) = calls.get(&line.seq) {
                    stood.take_in_call(of, call, line.seq > of.after_seq);
                }
            }
            Entry::Rewound {
                target,
                kind,
                receipt,
                ..
            } => {
                stood.running.all_ended();
                stood.changed_since_check = true;
                match kind {
                    RewindKind::Files | RewindKind::FilesAndConversation => {
                        stood.files.take_back(line.seq, *target, receipt);
                    }
                    RewindKind::Conversation => {
                        stood.files.add(line.seq, What::ByTurnsTakenBack);
                    }
                }
            }
            Entry::JobStarted {
                job,
                command,
                ports,
                ..
            } => {
                stood.running.started(*job, command, ports);
                // The digest tells of the job's own end where it ended.
                stood.not_worked.remove(command);
                stood.jobs.insert(*job);
                stood.changed_since_check = true;
            }
            Entry::JobEnded { job, .. } => {
                stood.running.ended(*job);
                if stood.jobs.remove(job) {
                    stood.files.add(line.seq, What::ByJob(*job));
                }
            }
            Entry::CheckStarted { command, .. } => {
                stood.changed_since_check = !stood.jobs.is_empty();
                stood.last_check = Some(LastCheck {
                    command,
                    seq: line.seq,
                    end: "was cut off".to_owned(),
                });
            }
            Entry::CheckFinished {
                status, exit_code, ..
            } => {
                if let Some(check) = &mut stood.last_check {
                    check.end = check_end(*status, *exit_code);
                }
            }
            _ => {}
        }
    }
    for job in std::mem::take(&mut stood.jobs) {
        stood.files.add(of.through_seq, What::ByJob(job));
    }
    let lines = stood.lines(of);
    (!lines.is_empty())
        .then(|| format!("{STOOD_HEADING}{}\n{}\n", of.through_seq, lines.join("\n")))
}

/// What the lines so far add up to.
#[derive(Default)]
struct Stood<'a> {
    files: ChangedFiles,
    /// The commands that did not work when they last ran, each with the number of that run. One whose
    /// last run was a background job is not in it.
    not_worked: BTreeMap<String, (u64, LastRun)>,
    /// The last run of the user's check.
    last_check: Option<LastCheck<'a>>,
    /// Whether a file may have changed since that run.
    changed_since_check: bool,
    /// The background jobs whose end no line has told of yet, so that each may have changed files.
    jobs: BTreeSet<u32>,
    /// The background jobs that run.
    running: JobsRunning,
}

/// How a command that did not work ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LastRun {
    /// It failed.
    Failed,
    /// It was stopped, or nobody knows how it ended.
    NotKnown,
}

/// A run of the user's check.
struct LastCheck<'a> {
    command: &'a str,
    seq: u64,
    end: String,
}

fn check_end(status: ToolStatus, exit_code: Option<i32>) -> String {
    match (verdict(status, exit_code), exit_code) {
        (Verdict::Passed, _) => "passed".to_owned(),
        (Verdict::Failed, Some(code)) => format!("failed with exit {code}"),
        (Verdict::Failed, None) => "failed, stopped by a signal,".to_owned(),
        (Verdict::NotRun, Some(code)) => format!("could not start, with exit {code},"),
        (Verdict::NotRun, None) => "did not run to its end".to_owned(),
    }
}

/// The line on the user's check `command`.
fn check_line(command: &str, last: Option<&LastCheck<'_>>, changed_since: bool) -> String {
    let state = match last.filter(|last| last.command == command) {
        None => "not run yet".to_owned(),
        Some(LastCheck { seq, end, .. }) if changed_since => {
            format!("{end} at #{seq}, and not run since the last change")
        }
        Some(LastCheck { seq, end, .. }) => {
            format!("{end} at #{seq}, and no call is known to have changed a file since")
        }
    };
    let command = one_line(command, NAME_CHARACTERS);
    format!("The user's check `{command}`: {state}")
}

/// A change of files, by the `seq` of the line it came with.
type Change = (u64, What);

/// What a change was made to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum What {
    /// The file of this name.
    File(String),
    /// Files that nothing names, since the call had no snapshot. No rewind can put them back.
    Unwatched,
    /// Files that nothing names, since this background job ran beside the calls.
    ByJob(u32),
    /// The files of turns that the user took back, which stayed as they were.
    ByTurnsTakenBack,
    /// This many files that a rewind left as they were and did not name.
    LeftByRewind(u64),
}

/// The files that changed so far, so that a rewind can go back to any point.
#[derive(Default)]
struct ChangedFiles {
    /// Every change that a line tells of.
    all: BTreeSet<Change>,
    /// What still stood right after each rewind of the files, by the rewind's `seq`.
    after_rewinds: Vec<(u64, BTreeSet<Change>)>,
}

impl ChangedFiles {
    fn add(&mut self, seq: u64, what: What) {
        self.all.insert((seq, what));
    }

    /// The changes that stood at the line `seq`.
    fn at(&self, seq: u64) -> BTreeSet<Change> {
        let mut rewinds = self.after_rewinds.iter().rev();
        let last = rewinds.find(|(rewound, _)| *rewound <= seq);
        let (from, mut changes) = last.cloned().unwrap_or_default();
        let since = self.all.iter();
        changes.extend(since.filter(|(at, _)| *at > from && *at <= seq).cloned());
        changes
    }

    /// Takes in the rewind at `seq` that put files back to where they were at the line `target`. An
    /// undone rewind is one too: its target lies before the rewind it undoes.
    fn take_back(&mut self, seq: u64, target: u64, receipt: &Receipt) {
        if receipt.files_untouched.is_some() || receipt.files_unfinished.is_some() {
            return;
        }
        let mut changes = self.at(target);
        let now = self.at(seq).into_iter();
        changes.extend(now.filter(|(_, what)| matches!(what, What::Unwatched | What::ByJob(_))));
        let left = receipt.left_alone.iter();
        changes.extend(left.map(|LeftAlonePath { path, .. }| (seq, What::File(path.clone()))));
        if receipt.more_left_alone > 0 {
            changes.insert((seq, What::LeftByRewind(receipt.more_left_alone)));
        }
        self.after_rewinds.push((seq, changes));
    }

    /// The lines on what stands at `through` and did not at `after`.
    fn lines(&self, after: u64, through: u64) -> Vec<String> {
        let before = self.at(after);
        let mut files = BTreeSet::new();
        let mut unwatched = 0_usize;
        let mut jobs = BTreeSet::new();
        let mut lines = Vec::new();
        for (seq, what) in self.at(through).difference(&before) {
            match what {
                What::File(file) => {
                    files.insert(file_name(file, NAME_CHARACTERS));
                }
                What::Unwatched => unwatched += 1,
                What::ByJob(job) => {
                    jobs.insert(*job);
                }
                What::ByTurnsTakenBack => lines.push(format!(
                    "Not known: what the turns that the user took back at #{seq} had changed"
                )),
                What::LeftByRewind(count) => lines.push(format!(
                    "Not known: the names of {count} more changed files that the rewind at #{seq} \
                     left alone"
                )),
            }
        }
        if !jobs.is_empty() {
            let jobs = named(jobs.iter().map(|job| format!("job {job}")), MOST_NAMED);
            lines.insert(
                0,
                format!("Not known: what background jobs changed while they ran: {jobs}"),
            );
        }
        if unwatched > 0 {
            let calls = if unwatched == 1 { "call" } else { "calls" };
            lines.insert(
                0,
                format!("Not known: what {unwatched} {calls} changed, since there was no snapshot"),
            );
        }
        if !files.is_empty() {
            let count = files.len();
            let noun = if count == 1 { "file" } else { "files" };
            let names = named(files.into_iter(), MOST_NAMED);
            lines.insert(0, format!("{count} {noun} changed: {names}"));
        }
        lines
    }
}

impl Stood<'_> {
    fn take_in_call(&mut self, of: &ToDigest<'_>, call: &PastCall<'_>, is_leaving: bool) {
        let (checked, outside) = match call.block {
            Block::ToolCall { name, input, .. } => {
                (check(name, input), command_outside(name, input))
            }
            Block::Text { .. } | Block::MalformedToolCall { .. } => return,
        };
        let changed = of.changed.get(&call.number);
        let mut files: BTreeSet<String> = changed.into_iter().flatten().cloned().collect();
        // A snapshot leaves out what lies outside the workspace and what it ignores.
        if let Checked::Edit { edit, .. } = &checked
            && call.status == ToolStatus::Completed
        {
            files.insert(in_workspace(of.path, &edit.path));
        }
        let is_unwatched = changed.is_none() && files.is_empty() && call.may_have_changed_files();
        self.changed_since_check |= is_unwatched || !files.is_empty();
        if is_unwatched {
            self.files.add(call.number, What::Unwatched);
        }
        for file in files {
            self.files.add(call.number, What::File(file));
        }
        let command = match checked {
            Checked::Shell { command, .. } => Some(command),
            Checked::Edit { .. }
            | Checked::Job { .. }
            | Checked::Other { .. }
            | Checked::Rejected(_) => outside,
        };
        if let Some(command) = command
            && call.started
            && is_leaving
        {
            let run = match (call.status, call.exit_code) {
                (ToolStatus::Completed, Some(0)) => {
                    self.not_worked.remove(&command);
                    return;
                }
                (ToolStatus::Cancelled | ToolStatus::Unknown, _) => LastRun::NotKnown,
                (
                    ToolStatus::Completed
                    | ToolStatus::Failed
                    | ToolStatus::TimedOut
                    | ToolStatus::NotRun
                    | ToolStatus::Rejected
                    | ToolStatus::RefusedByBoundary,
                    _,
                ) => LastRun::Failed,
            };
            self.not_worked.insert(command, (call.number, run));
        }
    }

    fn lines(&self, of: &ToDigest<'_>) -> Vec<String> {
        let mut lines = self.files.lines(of.after_seq, of.through_seq);
        lines.extend(self.running.line());
        lines.extend(self.runs("Last run failed", LastRun::Failed));
        lines.extend(self.runs("Last run stopped or not known", LastRun::NotKnown));
        lines.extend(of.check.map(|command| {
            check_line(command, self.last_check.as_ref(), self.changed_since_check)
        }));
        lines
    }

    /// The line on the commands whose last run ended in this way, the newest first.
    fn runs(&self, heading: &str, run: LastRun) -> Option<String> {
        let runs = self.not_worked.values().filter(|(_, ended)| *ended == run);
        let mut numbers: Vec<u64> = runs.map(|(number, _)| *number).collect();
        numbers.sort_unstable_by(|one, other| other.cmp(one));
        let names = numbers.iter().map(|number| format!("#{number}"));
        (!numbers.is_empty()).then(|| format!("{heading}: {}", named(names, MOST_NAMED)))
    }
}
