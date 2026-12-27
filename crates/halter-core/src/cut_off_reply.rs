//! The reminder after a reply that was cut off at the output limit, so that the work goes on.
//!
//! The rules read only the record, so a resumed session decides the same way as the process
//! that stopped.

use crate::context::is_complete;
use crate::event::{Entry, Guard, Line};
use crate::finish_check::prompt_lines;

/// What the model is told after a reply that was cut off.
pub(crate) const CUT_OFF_REPLY_TEXT: &str = include_str!("prompt/cut_off_reply.md");

/// How many reminders in a row a prompt gets. One was enough each time a model was seen to need
/// it. A model that still runs over after two is likely to keep doing so, and each such reply is
/// paid for in full.
const MOST_IN_A_ROW: usize = 2;

/// Whether the prompt has had all its reminders since its last complete reply.
pub(crate) fn had_its_reminders(lines: &[Line], prompt: u32) -> bool {
    let since_complete_reply = prompt_lines(lines, prompt).iter().rev().take_while(
        |line| !matches!(line.entry, Entry::AssistantMessage { stop, .. } if is_complete(stop)),
    );
    let reminders = since_complete_reply.filter(|line| is_reminder(line));
    reminders.count() >= MOST_IN_A_ROW
}

/// Whether the reminder that the last reply called for was written.
pub(crate) fn is_told(lines: &[Line]) -> bool {
    lines
        .iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::AssistantMessage { .. }))
        .any(is_reminder)
}

fn is_reminder(line: &Line) -> bool {
    matches!(
        line.entry,
        Entry::GuardMessage {
            guard: Guard::CutOffReply,
            ..
        }
    )
}
