//! Finds the last command of the work on a prompt that says how the finished work does.

use std::collections::BTreeSet;

use crate::steps::{Outcome, Step, StepKind, Steps};

/// The last command of the work on a prompt, where that ran one or changed a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastCommand {
    /// The step at this place in [`Steps::all`] ran it, with every change made.
    Ran(usize),
    /// None ran after the last change.
    NoneAfterTheChange,
}

/// The last command of `steps` that ran to its end with every change made, or none when they ran none
/// and changed nothing.
///
/// One that only looks at something does not count, nor one that ran while `git stash` had the work. A
/// command that changed a file is a change itself, unless it tests, builds or lints, which leaves files of
/// its own behind. Neither counts what only made a page, which says nothing of the work. Where a
/// snapshot is missing it counts as a command, and as a change when it was cut off. What the steps at the
/// places in `only_changed_list` did counts as neither, since they changed nothing but the list of the
/// work.
#[must_use]
pub fn last_command(steps: &Steps, only_changed_list: &BTreeSet<usize>) -> Option<LastCommand> {
    let newest_first = steps.all().iter().enumerate().rev();
    let is_work = |step: &Step| !steps.only_moved_the_work(step) && !step.only_made_a_page();
    let mut newest_first = newest_first.filter(|(_, step)| is_work(step));
    newest_first.find_map(|(at, step)| {
        if step.changed_a_file() {
            let changed_work = !only_changed_list.contains(&at);
            changed_work.then_some(LastCommand::NoneAfterTheChange)
        } else {
            says_how_it_went(step).then_some(LastCommand::Ran(at))
        }
    })
}

/// Whether `step` ran a command on the work that does more than look, and it is known how that went.
fn says_how_it_went(step: &Step) -> bool {
    let has_ended = step.result.is_some() || step.outcome == Outcome::Failed;
    let only_looks = step.looked_at.is_some() || step.found_nothing();
    let is_about_the_work = step.kind != StepKind::AboutAJob && !step.work_was_away;
    step.command.is_some() && has_ended && !only_looks && is_about_the_work
}
