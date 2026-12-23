//! Where things stood when the turns of a digest ended: the files they changed, the commands that
//! still failed and the user's check.

use std::collections::{BTreeMap, BTreeSet};

use super::what_ran::in_workspace;
use super::{ToDigest, named};
use crate::cut_text::one_line;
use crate::event::{CheckSetting, Entry, ToolStatus};
use crate::model::Block;
use crate::past_calls::PastCall;
use crate::receipt::{LeftAlonePath, Receipt, RewindKind};
use crate::tool_call::{Checked, check};

/// How many files and how many failed commands it names.
const MOST_NAMED: usize = 50;

/// How many characters of the check's command and of one file's name it holds.
const NAME_CHARACTERS: usize = 200;

/// The section, or none when it has nothing to say. `calls` are all calls of the path.
pub(super) fn section(of: &ToDigest<'_>, calls: &BTreeMap<u64, PastCall<'_>>) -> Option<String> {
    let mut stood = Stood::default();
    for line in of.path.iter().filter(|line| line.seq <= of.through_seq) {
        let is_leaving = line.seq > of.after_seq;
        match &line.entry {
            Entry::ToolCallFinished { .. } => {
                if let Some(call) = calls.get(&line.seq) {
                    stood.take_in_call(of, call, is_leaving);
                }
            }
            Entry::Rewound {
                target,
                kind: RewindKind::Files | RewindKind::FilesAndConversation,
                receipt,
                ..
            } => stood.take_back_files(*target, receipt),
            Entry::SessionChanged(change) => {
                if let Some(setting) = &change.check {
                    stood.check = match setting {
                        CheckSetting::Command(command) => Some(Check::new(command)),
                        CheckSetting::Off => None,
                    };
                }
            }
            Entry::CheckStarted { command, .. } => {
                stood.check = Some(Check {
                    last_run: Some((line.seq, "was cut off".to_owned())),
                    ..Check::new(command)
                });
            }
            Entry::CheckFinished {
                status, exit_code, ..
            } => {
                if let Some(check) = &mut stood.check {
                    check.end(*status, *exit_code);
                }
            }
            _ => {}
        }
    }
    let lines = stood.lines();
    (!lines.is_empty()).then(|| {
        format!(
            "Where things stood at #{}\n{}\n",
            of.through_seq,
            lines.join("\n")
        )
    })
}

/// What the lines so far add up to.
#[derive(Default)]
struct Stood<'a> {
    /// Each change to a file by one of the calls that leave: the call's number and the file.
    changes: Vec<(u64, String)>,
    /// How many of those calls may have changed files that nothing names.
    unwatched: usize,
    /// The commands that failed when they last ran, each with the number of that run.
    failed: BTreeMap<String, u64>,
    /// The user's check, or none when there is none.
    check: Option<Check<'a>>,
}

/// The user's check and its last run.
struct Check<'a> {
    command: &'a str,
    /// The number of its last run and how that ended.
    last_run: Option<(u64, String)>,
    /// Whether a file may have changed since.
    changed_since: bool,
}

impl<'a> Check<'a> {
    fn new(command: &'a str) -> Check<'a> {
        Check {
            command,
            last_run: None,
            changed_since: false,
        }
    }

    fn end(&mut self, status: ToolStatus, exit_code: Option<i32>) {
        let Some((_, end)) = &mut self.last_run else {
            return;
        };
        *end = match (status, exit_code) {
            (ToolStatus::Completed, Some(0)) => "passed".to_owned(),
            (ToolStatus::Completed, Some(code)) => format!("failed with exit {code}"),
            _ => "did not run to its end".to_owned(),
        };
    }

    fn line(&self) -> String {
        let command = one_line(self.command, NAME_CHARACTERS);
        let state = match (&self.last_run, self.changed_since) {
            (None, _) => "not run yet".to_owned(),
            (Some((seq, end)), true) => {
                format!("{end} at #{seq}, and not run since the last change")
            }
            (Some((seq, end)), false) => format!("{end} at #{seq}, and no file changed since"),
        };
        format!("The user's check `{command}`: {state}")
    }
}

impl Stood<'_> {
    fn take_in_call(&mut self, of: &ToDigest<'_>, call: &PastCall<'_>, is_leaving: bool) {
        let changed = of.changed.get(&call.number);
        let may_have_changed = match changed {
            Some(files) => !files.is_empty(),
            None => call.may_have_changed_files(),
        };
        if let Some(check) = &mut self.check {
            check.changed_since |= may_have_changed;
        }
        if !is_leaving {
            return;
        }
        let checked = match call.block {
            Block::ToolCall { name, input, .. } => check(name, input),
            Block::Text { .. } | Block::MalformedToolCall { .. } => return,
        };
        match (changed, &checked) {
            (Some(files), _) => {
                let files = files.iter().map(|file| (call.number, file.clone()));
                self.changes.extend(files);
            }
            (None, Checked::Edit { edit, .. }) if call.status == ToolStatus::Completed => {
                let file = in_workspace(of.path, &edit.path);
                self.changes.push((call.number, file));
            }
            (None, _) => self.unwatched += usize::from(may_have_changed),
        }
        if let Checked::Shell { command, .. } = checked
            && call.started
        {
            let worked = call.status == ToolStatus::Completed && call.exit_code == Some(0);
            if worked {
                self.failed.remove(&command);
            } else {
                self.failed.insert(command, call.number);
            }
        }
    }

    /// Takes in a rewind that put files back to where they were at the line `target`.
    fn take_back_files(&mut self, target: u64, receipt: &Receipt) {
        if let Some(check) = &mut self.check {
            check.changed_since = true;
        }
        if receipt.files_untouched.is_some() || receipt.files_unfinished.is_some() {
            return;
        }
        let left: BTreeSet<&str> = receipt
            .left_alone
            .iter()
            .map(|LeftAlonePath { path, .. }| path.as_str())
            .collect();
        self.changes
            .retain(|(number, file)| *number <= target || left.contains(file.as_str()));
    }

    fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let files: BTreeSet<&str> = self.changes.iter().map(|(_, file)| file.as_str()).collect();
        if !files.is_empty() {
            let count = files.len();
            let noun = if count == 1 { "file" } else { "files" };
            let names = files
                .into_iter()
                .map(|file| one_line(file, NAME_CHARACTERS));
            lines.push(format!(
                "{count} {noun} changed: {}",
                named(names, MOST_NAMED)
            ));
        }
        if self.unwatched > 0 {
            let calls = if self.unwatched == 1 { "call" } else { "calls" };
            lines.push(format!(
                "Not known: what {} {calls} changed, since there was no snapshot",
                self.unwatched
            ));
        }
        let mut failed: Vec<u64> = self.failed.values().copied().collect();
        failed.sort_unstable_by(|one, other| other.cmp(one));
        if !failed.is_empty() {
            let numbers = failed.iter().map(|number| format!("#{number}"));
            lines.push(format!("Last run failed: {}", named(numbers, MOST_NAMED)));
        }
        lines.extend(self.check.as_ref().map(Check::line));
        lines
    }
}
