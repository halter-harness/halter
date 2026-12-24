//! The user's check: the command they set for Halter to run on the model's work.

use crate::event::{CheckSetting, Entry, Line};

/// The command of the check in the session of `lines`, or none when it is off or was never set. A
/// rewind takes no setting back, so every line counts, also those on a branch a rewind left.
#[must_use]
pub fn check_now(lines: &[Line]) -> Option<&str> {
    let setting = lines.iter().rev().find_map(|line| match &line.entry {
        Entry::SessionChanged(change) => change.check.as_ref(),
        _ => None,
    });
    match setting? {
        CheckSetting::Command(command) => Some(command),
        CheckSetting::Off => None,
    }
}
