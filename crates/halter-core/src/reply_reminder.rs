//! The reminder after a reply that nothing can be done with, so that the work goes on.
//!
//! The rules read only the record, so a resumed session decides the same way as the process
//! that stopped.

use crate::context::holds_something;
use crate::event::{EndReason, Entry, Guard, Line};
use crate::finish_check::prompt_lines;
use crate::model::{Block, StopReason};
use crate::more_tools::added;
use crate::typed_call::holds_typed_call;

/// What the model is told after a reply that was cut off.
pub(crate) const CUT_OFF_REPLY_TEXT: &str = include_str!("prompt/cut_off_reply.md");

/// What the model is told after a reply with nothing in it.
pub(crate) const EMPTY_REPLY_TEXT: &str = include_str!("prompt/empty_reply.md");

/// What the model is told after a reply with a tool call written as text.
pub(crate) const TYPED_CALL_TEXT: &str = include_str!("prompt/typed_call.md");

/// How many reminders in a row a prompt gets, whatever each is about. One was enough each time a
/// model was seen to need it. A model that still gives such a reply after two is likely to keep
/// doing so, and each one is paid for in full.
const MOST_IN_A_ROW: usize = 2;

/// What is wrong with a reply that nothing can be done with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unusable {
    /// It was cut off at the output limit.
    CutOff,
    /// It holds neither a text nor a call.
    Empty,
    /// It has no call and ends with one written as text.
    TypedCall,
}

impl Unusable {
    /// What is wrong with the last reply in `lines`, or none when it can be used. A reply that the
    /// model refused to finish, or that filled the context window, is not one of these, since
    /// asking again would not help.
    pub(crate) fn last_reply(lines: &[Line]) -> Option<Unusable> {
        let (stop, blocks) = lines.iter().rev().find_map(reply_of)?;
        Unusable::of(stop, blocks, lines)
    }

    /// What is wrong with a reply of the session of `lines`.
    fn of(stop: StopReason, blocks: &[Block], lines: &[Line]) -> Option<Unusable> {
        match stop {
            StopReason::OutputLimit => Some(Unusable::CutOff),
            StopReason::ContextFull | StopReason::Refused => None,
            StopReason::EndTurn | StopReason::ToolUse if !holds_something(blocks) => {
                Some(Unusable::Empty)
            }
            StopReason::EndTurn | StopReason::ToolUse => {
                is_typed_call(blocks, lines).then_some(Unusable::TypedCall)
            }
        }
    }

    /// Why a prompt ends that such a reply ends.
    pub(crate) fn end(self) -> EndReason {
        match self {
            Unusable::CutOff => EndReason::OutputLimit,
            Unusable::Empty | Unusable::TypedCall => EndReason::NoUsableReply,
        }
    }

    /// The guard that tells the model of it, and what it says.
    pub(crate) fn reminder(self) -> (Guard, &'static str) {
        match self {
            Unusable::CutOff => (Guard::CutOffReply, CUT_OFF_REPLY_TEXT),
            Unusable::Empty => (Guard::EmptyReply, EMPTY_REPLY_TEXT),
            Unusable::TypedCall => (Guard::TypedCall, TYPED_CALL_TEXT),
        }
    }
}

/// Why a prompt ends at the last reply in `lines`, or none when that reply can be used.
pub(crate) fn end_at_last_reply(lines: &[Line]) -> Option<EndReason> {
    let (stop, _) = lines.iter().rev().find_map(reply_of)?;
    match stop {
        StopReason::ContextFull => Some(EndReason::ContextFull { largest: None }),
        StopReason::Refused => Some(EndReason::Refused),
        StopReason::EndTurn | StopReason::ToolUse | StopReason::OutputLimit => {
            Unusable::last_reply(lines).map(Unusable::end)
        }
    }
}

/// Whether the prompt has had all its reminders since its last reply that could be used.
pub(crate) fn had_its_reminders(lines: &[Line], prompt: u32) -> bool {
    let since_usable_reply = prompt_lines(lines, prompt).iter().rev().take_while(|line| {
        reply_of(line).is_none_or(|(stop, blocks)| Unusable::of(stop, blocks, lines).is_some())
    });
    let reminders = since_usable_reply.filter(|line| is_reminder(line));
    reminders.count() >= MOST_IN_A_ROW
}

/// Whether the reminder that the last reply called for was written.
pub(crate) fn is_told(lines: &[Line]) -> bool {
    lines
        .iter()
        .rev()
        .take_while(|line| reply_of(line).is_none())
        .any(is_reminder)
}

/// Whether a reply of the session of `lines` has a call written as text in place of a call.
pub(crate) fn is_typed_call(blocks: &[Block], lines: &[Line]) -> bool {
    holds_typed_call(blocks, &tool_names(lines))
}

fn reply_of(line: &Line) -> Option<(StopReason, &[Block])> {
    match &line.entry {
        Entry::AssistantMessage { stop, blocks, .. } => Some((*stop, blocks)),
        _ => None,
    }
}

fn is_reminder(line: &Line) -> bool {
    matches!(
        line.entry,
        Entry::GuardMessage {
            guard: Guard::CutOffReply | Guard::EmptyReply | Guard::TypedCall,
            ..
        }
    )
}

/// The names of the tools that the session of `lines` offers its model.
fn tool_names(lines: &[Line]) -> Vec<&str> {
    let at_start = match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) => manifest.tools.as_slice(),
        _ => &[],
    };
    let since = added(lines).flat_map(|more| &more.specs);
    at_start
        .iter()
        .chain(since)
        .map(|tool| tool.name.as_str())
        .collect()
}
