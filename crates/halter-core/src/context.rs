//! The context builder: turns a session record into the next model request.
//!
//! It keeps no memory of its own. The same lines always give the same request, byte for byte.
//! In a record with no branches, each request only adds to the end of the one before it, which
//! keeps a provider's reasoning blocks valid and its prompt cache warm.

use std::collections::BTreeMap;

use crate::active_path::active_path;
use crate::event::{Entry, Line, ToolStatus};
use crate::manifest::Manifest;
use crate::model::{
    Block, CLEARED_NOT_SAVED_LINE, CLEARED_SAVED_LINE, Message, ModelRequest, StopReason,
    ToolResult,
};
use crate::more_tools::{offered_tools, system_prompt_now};
use crate::notes;
use crate::project_instructions::ProjectInstructions;
use crate::session_skills::told_before_words;
use crate::sha256::sha256_hex;
use crate::skills;
use crate::tool::{BUILT_IN_TOOLS, ToolSpec};

/// Why a record cannot be turned into a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    /// The lines do not start with the session's manifest.
    #[error("the record does not start with a session_started line")]
    NoManifest,
    /// A line's parent is not one of the lines before it.
    #[error("line {seq} names a parent that is not in the record")]
    BrokenChain {
        /// The line with the bad parent.
        seq: u64,
    },
    /// A tool call in a reply has no result yet, and both API formats refuse such a history.
    #[error("tool call {call_id:?} has no result")]
    MissingResult {
        /// The call with no result.
        call_id: String,
    },
    /// A result answers no tool call of the reply before it.
    #[error(
        "line {seq} is a result for tool call {call_id:?}, which the reply before it did not make"
    )]
    StrayResult {
        /// The result line.
        seq: u64,
        /// The call id it names.
        call_id: String,
    },
}

/// Builds the request for the next model call from the record's lines.
///
/// A caller can rely on this:
/// - The history is the record's active path, so lines a rewind left behind are not in it.
/// - `system`, `tools`, the output limit and the effort come from line 0, never from the build
///   that is running, so a resumed session sends what it sent before.
/// - The project instructions line 0 holds, if it holds any, go in a labelled block at the top
///   of the first user message, whether that is a prompt or a message. The user's notes follow
///   them in a block of their own.
/// - Where the user switched skills since they last wrote, a block at the top of their next prompt
///   or message says which are on and off now.
/// - Each prompt becomes a user message, and so does each message the user added while a
///   prompt ran. Such a message goes after the reply of the turn it arrived in and after that
///   reply's results, even when its line sits between a call and its result, so the history
///   keeps every result right after its call and each request still only adds to the end of
///   the last one. A message whose turn ended with no complete reply goes in before whatever
///   comes next.
/// - What a `rewound` line tells the model becomes a user message where that line stands.
/// - Each complete reply, one that stopped as `end_turn`
///   or `tool_use` with text or a tool call in it, becomes an assistant message, followed by
///   one message holding a result for every tool call it made, in the order of the calls. A
///   reply that was cut off or refused is left out, and so is one with no text and no call,
///   which both API formats refuse in the middle of a history. Lines that are not messages,
///   such as `turn_started`, are left out too.
/// - Results are paired with calls only within the reply they follow, so a call id that a
///   provider reuses in a later reply cannot pick up an earlier result.
/// - A result is marked as an error unless its status is `completed`.
/// - A result whose line is at or before the `through_seq` of a `context_cleared` line on the
///   path is marked as cleared, so the adapter has it cleared: by showing the cleared line in
///   place of its output, or by asking the provider's server to clear it. The line for a tool
///   beyond the shell and the edit tool names the saved output. A clear changes the
///   request once, at its first cleared result, and each later request only adds to the end
///   again.
pub fn build_request(lines: &[Line]) -> Result<ModelRequest, ContextError> {
    let path = active_path(lines);
    let Some((first, rest)) = path.split_first() else {
        return Err(ContextError::NoManifest);
    };
    if first.parent.is_some() {
        return Err(ContextError::BrokenChain { seq: first.seq });
    }
    let Entry::SessionStarted(manifest) = &first.entry else {
        return Err(ContextError::NoManifest);
    };
    let tools = offered_tools(manifest, lines);
    let mut messages = Messages {
        opening: opening(manifest),
        cleared_through: cleared_through(rest),
        before_words: told_before_words(lines, &path),
        offered: &tools,
        ..Messages::default()
    };
    for line in rest {
        messages.add(line)?;
    }
    let messages = messages.finish()?;
    Ok(ModelRequest {
        system: system_prompt_now(manifest, lines),
        tools: tools.into_owned(),
        messages,
        max_output_tokens: manifest.profile.model.max_output_tokens,
        effort: manifest.profile.model.effort,
    })
}

/// What goes at the top of the first user message: the project instructions, the list of skills
/// and the notes, in the order of how seldom each changes.
fn opening(manifest: &Manifest) -> String {
    let instructions = manifest
        .project_instructions
        .as_ref()
        .and_then(ProjectInstructions::block);
    let extensions = manifest.extensions.as_ref();
    let skills = extensions.and_then(|extensions| skills::block(&extensions.skills));
    let notes = extensions.and_then(|extensions| notes::block(&extensions.notes));
    [instructions, skills, notes]
        .into_iter()
        .flatten()
        .collect()
}

/// The SHA-256 of a request's JSON form, in lowercase hex, as `turn_started` stores it.
///
/// # Panics
///
/// Never: only a map with keys that are not strings fails to convert, and the only maps in a
/// request are JSON values, whose keys are strings.
pub fn request_sha256(request: &ModelRequest) -> String {
    let json = serde_json::to_vec(request)
        .expect("a request's only maps are JSON values with string keys, so it converts to JSON");
    sha256_hex(&json)
}

/// The newest line whose output a `context_cleared` line on the path clears, if any.
fn cleared_through(path: &[&Line]) -> Option<u64> {
    path.iter()
        .filter_map(|line| {
            let Entry::ContextCleared { through_seq, .. } = line.entry else {
                return None;
            };
            Some(through_seq)
        })
        .max()
}

/// The messages built so far, with the calls of the last reply still waiting for results.
#[derive(Default)]
struct Messages<'a> {
    done: Vec<Message>,
    open: Vec<OpenCall>,
    /// Whether a turn has started whose reply and results are not all in yet. A message the
    /// user adds then waits for them.
    in_turn: bool,
    /// Messages from the user that wait for the current turn's reply and results.
    waiting: Vec<String>,
    /// The blocks that go at the top of the first user message, until they are there.
    opening: String,
    /// What goes above the user's words in a prompt or a message, by its line.
    before_words: BTreeMap<u64, String>,
    /// The newest result line whose output is cleared.
    cleared_through: Option<u64>,
    /// The tools the model is offered.
    offered: &'a [ToolSpec],
}

struct OpenCall {
    id: String,
    /// Whether it calls a tool beyond the shell and the edit tool.
    to_added_tool: bool,
    result: Option<ToolResult>,
}

impl Messages<'_> {
    fn add(&mut self, line: &Line) -> Result<(), ContextError> {
        match &line.entry {
            Entry::PromptStarted { text, .. } => {
                self.close_reply()?;
                self.end_turn();
                let text = self.with_what_goes_above(line.seq, text);
                self.push_user(&text);
            }
            // A rewind runs between two prompts, so a turn still open when it came has ended.
            Entry::Rewound { message, .. } => {
                self.close_reply()?;
                self.end_turn();
                if let Some(text) = message {
                    self.push_user(text);
                }
            }
            // A guard's message reaches the model the way a user's message does.
            Entry::UserMessage { text, .. } | Entry::GuardMessage { text, .. } => {
                let text = self.with_what_goes_above(line.seq, text);
                if self.in_turn {
                    self.waiting.push(text);
                } else {
                    self.push_user(&text);
                }
            }
            Entry::TurnStarted { .. } => {
                // A turn that got no reply, as when the harness stopped during its call, has
                // still ended: the messages that waited for it come before the new one.
                self.end_turn();
                self.in_turn = true;
            }
            Entry::AssistantMessage {
                stop,
                blocks,
                provider_content,
                ..
            } => {
                self.close_reply()?;
                if is_complete(*stop) && !blocks.is_empty() {
                    self.open = blocks
                        .iter()
                        .filter_map(id_and_name)
                        .map(|(id, name)| OpenCall {
                            id: id.to_owned(),
                            to_added_tool: is_added_tool(name, self.offered),
                            result: None,
                        })
                        .collect();
                    self.done.push(Message::Assistant {
                        blocks: blocks.clone(),
                        provider_content: provider_content.as_ref().clone(),
                    });
                }
                if self.open.is_empty() {
                    self.end_turn();
                }
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                output,
                output_file,
                ..
            } => self.answer(line.seq, call_id, *status, output, output_file.as_deref())?,
            Entry::SessionStarted(_)
            | Entry::ModelCallFailed { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::ToolCallStarted { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::SessionChanged(_)
            | Entry::HookFinished { .. }
            | Entry::RewindStarted { .. }
            | Entry::ContextCleared { .. }
            | Entry::SessionResumed { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::PromptEnded { .. } => {}
        }
        Ok(())
    }

    /// The user's words of the line `seq`, below what the model is told with them.
    fn with_what_goes_above(&mut self, seq: u64, words: &str) -> String {
        self.before_words.remove(&seq).unwrap_or_default() + words
    }

    fn answer(
        &mut self,
        seq: u64,
        call_id: &str,
        status: ToolStatus,
        output: &str,
        output_file: Option<&str>,
    ) -> Result<(), ContextError> {
        let stray = || ContextError::StrayResult {
            seq,
            call_id: call_id.to_owned(),
        };
        let call = self
            .open
            .iter_mut()
            .find(|call| call.id == call_id && call.result.is_none())
            .ok_or_else(stray)?;
        let cleared = self.cleared_through.is_some_and(|through| seq <= through);
        call.result = Some(ToolResult {
            call_id: call_id.to_owned(),
            output: output.to_owned(),
            is_error: status != ToolStatus::Completed,
            cleared,
            cleared_line: (cleared && call.to_added_tool).then(|| cleared_line(output_file)),
        });
        if self.open.iter().all(|call| call.result.is_some()) {
            self.close_reply()?;
            self.end_turn();
        }
        Ok(())
    }

    /// Adds a message from the user. The first one gets the opening blocks at its top.
    fn push_user(&mut self, text: &str) {
        let mut message = std::mem::take(&mut self.opening);
        message.push_str(text);
        self.done.push(Message::User { text: message });
    }

    /// Ends the current turn: the messages that waited for its reply and results follow them.
    fn end_turn(&mut self) {
        self.in_turn = false;
        self.done
            .extend(self.waiting.drain(..).map(|text| Message::User { text }));
    }

    /// Puts the results of the last reply's calls into one message, once every call has one.
    fn close_reply(&mut self) -> Result<(), ContextError> {
        if self.open.is_empty() {
            return Ok(());
        }
        let mut results = Vec::with_capacity(self.open.len());
        for call in self.open.drain(..) {
            results.push(
                call.result
                    .ok_or(ContextError::MissingResult { call_id: call.id })?,
            );
        }
        self.done.push(Message::ToolResults { results });
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<Message>, ContextError> {
        self.close_reply()?;
        // The next request starts a new turn, so the messages that waited go in now.
        self.end_turn();
        Ok(self.done)
    }
}

/// Whether `name` is a tool of `offered` other than the shell and the edit tool. A name that is
/// not offered is a mistake of the model's, which no tool answered.
fn is_added_tool(name: &str, offered: &[ToolSpec]) -> bool {
    !BUILT_IN_TOOLS.contains(&name) && offered.iter().any(|spec| spec.name == name)
}

/// The line in place of a cleared result of a tool beyond the two, whose output is in
/// `output_file` of the session's folder, if it was saved.
fn cleared_line(output_file: Option<&str>) -> String {
    let name = output_file.and_then(|path| path.rsplit('/').next());
    name.map_or_else(
        || CLEARED_NOT_SAVED_LINE.to_owned(),
        |name| CLEARED_SAVED_LINE.replace("{file}", name),
    )
}

/// Whether a reply was finished, so its tool calls run and it is sent back on later turns.
fn is_complete(stop: StopReason) -> bool {
    match stop {
        StopReason::EndTurn | StopReason::ToolUse => true,
        StopReason::OutputLimit | StopReason::ContextFull | StopReason::Refused => false,
    }
}

/// The id of a block that asks for a tool and the tool's name, including one whose input is not
/// valid JSON, since that call also needs a result.
fn id_and_name(block: &Block) -> Option<(&str, &str)> {
    match block {
        Block::ToolCall { id, name, .. } | Block::MalformedToolCall { id, name, .. } => {
            Some((id, name))
        }
        Block::Text { .. } => None,
    }
}
