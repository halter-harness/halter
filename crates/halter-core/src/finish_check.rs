//! The finish check: one message that asks the model to check its work before a prompt ends.
//!
//! The rules read only the record, so a resumed session decides the same way as the process
//! that stopped.

use crate::event::{Entry, Guard, Line};
use crate::model::StopReason;
use crate::reply_reminder::is_typed_call;
use crate::tool_call::calls;

/// What the model is told when the check is due.
pub(crate) const FINISH_CHECK_TEXT: &str = include_str!("prompt/finish_check.md");

/// Whether the check is due in a prompt whose last reply would end it as completed, which
/// means a whole reply that asked for no call: the prompt has not had the check yet, and at
/// least one call ran in it.
///
/// Whether the guard is on, the session is headless and a cap is reached is for the caller.
pub(crate) fn due(lines: &[Line], prompt: u32) -> bool {
    let in_prompt = prompt_lines(lines, prompt);
    let a_call_ran = in_prompt
        .iter()
        .any(|line| matches!(line.entry, Entry::ToolCallStarted { .. }));
    a_call_ran && check_written(in_prompt).is_none()
}

/// Whether the prompt is waiting on the model's answer to the check: the check was written and
/// neither a whole reply that asks for a call, made or written as text, nor a message from the user
/// has come since. While it waits, the work stands finished, so a failure or a cap that ends the
/// prompt ends it as completed.
pub(crate) fn awaiting_answer(lines: &[Line], prompt: u32) -> bool {
    let in_prompt = prompt_lines(lines, prompt);
    let Some(at) = check_written(in_prompt) else {
        return false;
    };
    !in_prompt[at..].iter().any(|line| {
        matches!(&line.entry, Entry::AssistantMessage { stop, blocks, .. }
            if is_whole(*stop) && (!calls(blocks).is_empty() || is_typed_call(blocks, lines)))
            || matches!(line.entry, Entry::UserMessage { .. })
    })
}

/// Whether a reply ended on its own rather than being cut short or refused, so its calls run.
fn is_whole(stop: StopReason) -> bool {
    match stop {
        StopReason::EndTurn | StopReason::ToolUse => true,
        StopReason::OutputLimit | StopReason::ContextFull | StopReason::Refused => false,
    }
}

/// The lines of the prompt with this number, from its `prompt_started` line on.
///
/// The prompt is the one that is running. No two prompts of a record share a number, and a
/// rewind runs only between prompts, so these lines are all on the active path.
pub(crate) fn prompt_lines(lines: &[Line], prompt: u32) -> &[Line] {
    let start = lines.iter().rposition(|line| {
        matches!(line.entry, Entry::PromptStarted { prompt: number, .. } if number == prompt)
    });
    start.map_or(&[], |start| &lines[start..])
}

/// Where in the prompt's lines the check was written, if it was.
fn check_written(in_prompt: &[Line]) -> Option<usize> {
    in_prompt.iter().position(|line| {
        matches!(
            line.entry,
            Entry::GuardMessage {
                guard: Guard::FinishCheck,
                ..
            }
        )
    })
}
