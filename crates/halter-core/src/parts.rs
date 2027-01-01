//! The parts of the work on a prompt, and what the record says of each.

use std::ops::Range;
use std::path::Path;

use crate::checkpoint_store::difference::SnapshotPair;
use crate::digest::below;
use crate::steps::{Around, Outcome, Step, StepKind, Steps};
use crate::work_check::WorkCheck;
use crate::workspace_loss::without_dots;

/// What the record says of one part of the work, some steps in a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartFacts {
    /// The last step of the part that ran tests, or none when none did. A run on the old code, while
    /// `git stash` has the work, does not count here or below.
    pub last_test_run: Option<TestRunOfPart>,
    /// The steps of the part whose command failed, when no later step of the prompt settles that, in
    /// their order. What settles it is that the same command passed, or the same test program, build or
    /// linter on at least as much. For any other command it is enough that tests passed after it. A
    /// run whose result is not known settles nothing.
    pub not_passed: Vec<NotPassed>,
    /// The other steps of the part whose command failed, in their order: those that a later step of the
    /// prompt settles.
    pub settled: Vec<SettledFailure>,
    /// What tells which files the part changed, or none when a snapshot is missing. A step that still
    /// runs is not in it.
    pub snapshots: Option<PartSnapshots>,
}

/// A step that ran tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestRunOfPart {
    /// Its place among the steps.
    pub step: usize,
    /// Whether it failed and the same command passed later.
    pub passed_later: bool,
}

/// A step whose command failed, with nothing after it that settles that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotPassed {
    /// Its place among the steps.
    pub step: usize,
    /// How many runs of the command have failed since it last passed, up to this one.
    pub times: usize,
    /// Whether a later step tried the same again and failed too, so that one tells how it stands.
    pub fails_again: bool,
}

/// A step whose command failed, which a later step settles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettledFailure {
    /// Its place among the steps.
    pub step: usize,
    /// Whether the same command passed later. Otherwise another one shows that the work is mended.
    pub passed_later: bool,
}

/// The snapshots that tell which files a part of the work changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartSnapshots {
    /// The one before the first step that may have changed a file and the one after the last, or none
    /// when no step did.
    pub(crate) ends: Option<SnapshotPair>,
    /// Those around each step that changed something. What changed between two steps is not the
    /// session's doing.
    pub(crate) around_steps: Vec<SnapshotPair>,
    /// What the edit tool wrote.
    pub(crate) edits: Vec<PartEdit>,
    /// Whether anything but the edit tool can have changed a file, so also one that no snapshot covers.
    pub(crate) has_other_steps: bool,
}

impl PartSnapshots {
    /// Whether no step of the part can have changed a file, so that there is nothing to read.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ends.is_none() && self.edits.is_empty()
    }
}

/// A file that the edit tool wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PartEdit {
    /// The path that it was given, as a snapshot names it. It can be a link to the file.
    pub(crate) path: String,
    /// The place of its snapshots in `around_steps`, or none when they are the same.
    pub(crate) around: Option<usize>,
}

/// The parts of the work that the checks in it make: a new one starts with the first other step after
/// a round of them. A round before any other work makes none, since it checks nothing of this prompt.
///
/// A part is final once another follows it.
#[must_use]
pub fn parts_by_checks(steps: &[Step]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let (mut has_worked, mut in_a_round) = (false, false);
    for (at, step) in steps.iter().enumerate() {
        match step.kind {
            StepKind::Checks(_) => in_a_round = true,
            // It can be how a check in the background is waited for.
            StepKind::AboutAJob => {}
            StepKind::Edits | StepKind::Works => {
                if has_worked && in_a_round {
                    parts.push(start..at);
                    start = at;
                }
                (has_worked, in_a_round) = (true, false);
            }
        }
    }
    if start < steps.len() {
        parts.push(start..steps.len());
    }
    parts
}

/// What the record says of the steps in `part`, a range of places in [`Steps::all`].
///
/// # Panics
///
/// When `part` goes past the last step.
#[must_use]
pub fn part_facts(steps: &Steps, part: Range<usize>) -> PartFacts {
    let all = steps.all();
    let last_test_run = part
        .clone()
        .rev()
        .find(|&at| all[at].is_test_run() && !all[at].work_was_away);
    let failed = part.clone().filter(|&at| failed_to_work(steps, at));
    let (not_passed, settled): (Vec<_>, Vec<_>) = failed.partition(|&at| !is_settled(steps, at));
    PartFacts {
        last_test_run: last_test_run.map(|step| TestRunOfPart {
            step,
            passed_later: all[step].outcome == Outcome::Failed && passed_after(steps, step),
        }),
        not_passed: not_passed.into_iter().map(|at| stands(steps, at)).collect(),
        settled: settled
            .into_iter()
            .map(|step| SettledFailure {
                step,
                passed_later: passed_after(steps, step),
            })
            .collect(),
        snapshots: part_snapshots(steps, part),
    }
}

/// The snapshots that tell which files the command of the step at `at` changed. None when it changed
/// nothing, when one of them is missing and for a step that is no command, such as an edit.
#[must_use]
pub fn changed_by_command(steps: &Steps, at: usize) -> Option<PartSnapshots> {
    let step = &steps.all()[at];
    steps.ran(step)?;
    let snapshots = part_snapshots(steps, at..at + 1)?;
    (!snapshots.around_steps.is_empty()).then_some(snapshots)
}

/// Whether the step at `at` ran a command that failed with the work in place.
fn failed_to_work(steps: &Steps, at: usize) -> bool {
    let step = &steps.all()[at];
    is_failure(step) && steps.ran(step).is_some()
}

fn is_failure(step: &Step) -> bool {
    step.outcome == Outcome::Failed && !step.work_was_away
}

/// Whether a later step settles the failure of the one at `at`.
fn is_settled(steps: &Steps, at: usize) -> bool {
    let all = steps.all();
    let mut later = all[at + 1..].iter();
    later.any(|step| settles(steps, step, &all[at]))
}

/// How the failure of the step at `at` stands, which nothing since has settled.
fn stands(steps: &Steps, at: usize) -> NotPassed {
    let all = steps.all();
    let failed = &all[at];
    let same = |step: &&Step| steps.ran(step) == steps.ran(failed);
    let up_to_now = all[..=at].iter().rev().filter(same);
    let since_it_passed = up_to_now.take_while(|step| step.outcome != Outcome::Passed);
    let mut later_failures = all[at + 1..].iter().filter(|step| is_failure(step));
    NotPassed {
        step: at,
        times: since_it_passed.filter(|step| is_failure(step)).count(),
        fails_again: later_failures.any(|step| tries_again(steps, step, failed)),
    }
}

/// Whether the command of the step at `at`, which failed, passed in a later one.
fn passed_after(steps: &Steps, at: usize) -> bool {
    let all = steps.all();
    let ran = steps.ran(&all[at]);
    let passed = |step: &Step| {
        step.outcome == Outcome::Passed && !step.work_was_away && steps.ran(step) == ran
    };
    ran.is_some() && all[at..].iter().any(passed)
}

/// Whether the later step `later` settles that `failed` did not work: the same command passed, or
/// checks that try all that it tried. Tests that passed settle a command that is no check, since such a
/// one is seldom run twice.
fn settles(steps: &Steps, later: &Step, failed: &Step) -> bool {
    let is_after_other_work = failed.kind == StepKind::Works && later.passed_tests();
    later.outcome == Outcome::Passed
        && !later.work_was_away
        && (is_after_other_work
            || steps.ran(later) == steps.ran(failed)
            || tries_the_checks_again(later, failed, |check| later.proves(check)))
}

/// Whether the later step `later` tries again all that `failed` did.
fn tries_again(steps: &Steps, later: &Step, failed: &Step) -> bool {
    steps.ran(later) == steps.ran(failed) || tries_the_checks_again(later, failed, |_| true)
}

/// Whether `failed` failed since a check in it did, and each check in it has one in `later` that tries
/// as much and `counts`.
fn tries_the_checks_again(
    later: &Step,
    failed: &Step,
    counts: impl Fn(&WorkCheck) -> bool,
) -> bool {
    let is_covered = |check: &WorkCheck| {
        let mut again = later.checks().iter();
        again.any(|by| by.covers(check) && counts(by))
    };
    let checks = failed.checks();
    failed.a_check_failed() && !checks.is_empty() && checks.iter().all(is_covered)
}

fn part_snapshots(steps: &Steps, part: Range<usize>) -> Option<PartSnapshots> {
    let mut snapshots = PartSnapshots::default();
    for step in &steps.all()[part] {
        let around = match &step.around {
            Around::NotNeeded | Around::Before(_) => continue,
            Around::Both(around) => around,
            Around::Missing => return None,
        };
        let ends = snapshots.ends.get_or_insert_with(|| around.clone());
        ends.after.clone_from(&around.after);
        let differs = around.before != around.after;
        let place = differs.then_some(snapshots.around_steps.len());
        snapshots
            .around_steps
            .extend(differs.then(|| around.clone()));
        snapshots.has_other_steps |= step.kind != StepKind::Edits;
        if let Some(edited) = &step.edited {
            let whole = without_dots(&Path::new(steps.workspace()).join(edited));
            snapshots.edits.push(PartEdit {
                path: below(steps.workspace(), &whole.to_string_lossy()),
                around: place,
            });
        }
    }
    Some(snapshots)
}
