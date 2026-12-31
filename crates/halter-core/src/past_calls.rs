//! The tool calls that ended in a session, each with the number a digest gives it and how it ended.

use std::collections::BTreeMap;

use crate::approval::{DecidedBy, Decision};
use crate::context::{id_and_name, is_complete};
use crate::event::{Entry, Line, ToolStatus};
use crate::extensions::{HookEnding, HookTime};
use crate::model::Block;
use crate::run_outside::RUN_OUTSIDE;

/// A tool call that has its result.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PastCall<'a> {
    /// The call's number: the `seq` of its `tool_call_started` line, which its saved output is named
    /// after too. A call that never started has the `seq` of its result.
    pub(crate) number: u64,
    /// The call as the model wrote it.
    pub(crate) block: &'a Block,
    /// Whether a tool ran, or may have.
    pub(crate) started: bool,
    /// Whether neither the tool nor a hook after it can change the workspace.
    pub(crate) cannot_write: bool,
    /// How it ended.
    pub(crate) status: ToolStatus,
    /// The command's exit code, if it has one.
    pub(crate) exit_code: Option<i32>,
    /// What the model was shown.
    pub(crate) output: &'a str,
    /// Whether a stranger can have written that.
    pub(crate) outside_text: bool,
    /// Who did not let it run, or none when nobody said no.
    pub(crate) refused_by: Option<RefusedBy>,
}

/// Who did not let a call run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusedBy {
    /// One of the user's hooks.
    Hook,
    /// Who answered the last question about it with a no.
    Answer(DecidedBy),
}

impl PastCall<'_> {
    /// Whether it asked for a shell command, in the sandbox or outside it.
    pub(crate) fn is_command(&self) -> bool {
        id_and_name(self.block).is_some_and(|(_, name)| name == "shell" || name == RUN_OUTSIDE)
    }

    /// Whether the call may have changed a file of the workspace, for all that its lines say.
    pub(crate) fn may_have_changed_files(&self) -> bool {
        self.started && !self.cannot_write
    }
}

/// What the lines so far say about a call that has no result yet.
struct OpenCall<'a> {
    block: &'a Block,
    started: Option<u64>,
    cannot_write: bool,
    refused_by: Option<DecidedBy>,
    stopped_by_hook: bool,
}

/// The calls on `path`, by the `seq` of the line that holds their result.
///
/// A result belongs to a call of the reply it follows, as in a request: a provider can use one id
/// again in a later reply. A call with no result is not here.
pub(crate) fn past_calls<'a>(path: &[&'a Line]) -> BTreeMap<u64, PastCall<'a>> {
    let mut ended = BTreeMap::new();
    let mut open: BTreeMap<&str, OpenCall<'a>> = BTreeMap::new();
    for line in path.iter().copied() {
        match &line.entry {
            Entry::AssistantMessage { stop, blocks, .. } => {
                open = if is_complete(*stop) {
                    opened(blocks)
                } else {
                    BTreeMap::new()
                };
            }
            Entry::ToolCallStarted {
                call_id,
                cannot_write_workspace,
                ..
            } => {
                if let Some(call) = open.get_mut(call_id.as_str()) {
                    call.started = Some(line.seq);
                    call.cannot_write = *cannot_write_workspace;
                }
            }
            Entry::ApprovalDecided {
                call_id,
                decision,
                decided_by,
                ..
            } => {
                if let Some(call) = open.get_mut(call_id.as_str()) {
                    call.refused_by = match decision {
                        Decision::Allowed => None,
                        Decision::Refused => Some(*decided_by),
                    };
                }
            }
            Entry::HookFinished {
                call_id,
                when: HookTime::BeforeCall,
                ending,
                ..
            } => {
                if let Some(call) = open.get_mut(call_id.as_str()) {
                    call.stopped_by_hook = *ending != HookEnding::Exited { code: 0 };
                }
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                exit_code,
                output,
                outside_text,
                ..
            } => {
                if let Some(call) = open.remove(call_id.as_str()) {
                    ended.insert(
                        line.seq,
                        PastCall {
                            number: call.started.unwrap_or(line.seq),
                            block: call.block,
                            started: call.started.is_some(),
                            cannot_write: call.cannot_write,
                            status: *status,
                            exit_code: *exit_code,
                            output,
                            outside_text: *outside_text,
                            refused_by: if call.stopped_by_hook {
                                Some(RefusedBy::Hook)
                            } else {
                                call.refused_by.map(RefusedBy::Answer)
                            },
                        },
                    );
                }
            }
            _ => {}
        }
    }
    ended
}

fn opened(blocks: &[Block]) -> BTreeMap<&str, OpenCall<'_>> {
    blocks
        .iter()
        .filter_map(|block| {
            let (id, _) = id_and_name(block)?;
            let call = OpenCall {
                block,
                started: None,
                cannot_write: false,
                refused_by: None,
                stopped_by_hook: false,
            };
            Some((id, call))
        })
        .collect()
}
