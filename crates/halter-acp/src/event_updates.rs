//! What the editor is told of each thing a session does.

use std::path::PathBuf;

use agent_client_protocol::v1::schema::{ContentChunk, MessageId, SessionUpdate, StopReason};
use halter_core::checkpoints::CheckpointFailure;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::model::{Block, ModelFailure};
use halter_core::session::Event;
use serde_json::Value;

use crate::tool_call_view::{asked, finished, output_so_far, started};

/// The most bytes of a running command's output the editor is shown. Each update carries all of
/// it again, so this stays small; the call's result brings the rest.
const MOST_LIVE_BYTES: usize = 8 * 1024;

/// One thing the editor is told.
#[derive(Debug, PartialEq)]
pub(crate) enum Told {
    /// A part of the conversation. Boxed, since it is far larger than a notice.
    Update(Box<SessionUpdate>),
    /// Something Halter itself has to say, in a sentence.
    Notice(String),
}

impl Told {
    fn update(update: SessionUpdate) -> Told {
        Told::Update(Box::new(update))
    }
}

/// Turns a session's events into what the editor is told.
#[derive(Debug)]
pub(crate) struct EventUpdates {
    /// The folder a relative path in an edit starts from.
    workspace: PathBuf,
    /// The prompt that runs, or that ran last.
    prompt: u32,
    /// The turn and the attempt whose text the editor has begun to show.
    streamed: Option<(u32, u32)>,
    /// The call that runs.
    running: Option<RunningCall>,
}

#[derive(Debug)]
struct RunningCall {
    /// The `seq` of the line that started it, which its live output is known by.
    seq: u64,
    id: String,
    edit: bool,
    /// The newest part of its output.
    output: String,
    /// Whether some output before that part is not shown.
    cut: bool,
}

impl EventUpdates {
    pub(crate) fn new(workspace: PathBuf) -> EventUpdates {
        EventUpdates {
            workspace,
            prompt: 0,
            streamed: None,
            running: None,
        }
    }

    /// What `event` tells the editor, in order, and nothing for one that is not for its user.
    pub(crate) fn of(&mut self, event: Event) -> Vec<Told> {
        match event {
            Event::Recorded(line) => self.of_line(line),
            Event::MessageDelta {
                turn,
                attempt,
                text,
            } => {
                self.streamed = Some((turn, attempt));
                vec![self.message(turn, attempt, text)]
            }
            Event::ToolOutput {
                call_seq,
                text,
                bytes_skipped,
            } => self.live_output(call_seq, &text, bytes_skipped),
            Event::CheckpointProgress(_)
            | Event::CheckpointStore(_)
            | Event::RewindPreview { .. }
            | Event::RewindDifferences { .. }
            | Event::RewindRefused { .. } => Vec::new(),
        }
    }

    fn of_line(&mut self, line: Line) -> Vec<Told> {
        match line.entry {
            Entry::PromptStarted { prompt, .. } => {
                self.prompt = prompt;
                Vec::new()
            }
            Entry::AssistantMessage { turn, blocks, .. } => self.reply(turn, blocks),
            Entry::ModelCallFailed {
                failure,
                retry_in_ms,
                ..
            } => {
                let cut_off = self.streamed.take().is_some();
                // A failure with no retry ends the prompt, and the prompt's answer says so.
                retry_in_ms
                    .map(|wait| Told::Notice(retry_words(&failure, wait, cut_off)))
                    .into_iter()
                    .collect()
            }
            Entry::ToolCallStarted { call_id, name, .. } => {
                let update = started(&call_id);
                self.running = Some(RunningCall {
                    seq: line.seq,
                    id: call_id,
                    edit: name == "edit",
                    output: String::new(),
                    cut: false,
                });
                vec![Told::update(SessionUpdate::ToolCallUpdate(update))]
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                output,
                ..
            } => {
                let edit = self.running.take().is_some_and(|call| call.edit);
                let update = finished(&call_id, status, &output, edit);
                vec![Told::update(SessionUpdate::ToolCallUpdate(update))]
            }
            // The rest is what the editor sent, what shows in a call's own result, or a checkpoint
            // the user stopped with their prompt.
            Entry::CheckpointFailed {
                failure: CheckpointFailure::Stopped,
                ..
            }
            | Entry::SessionStarted(_)
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::TurnStarted { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::HookFinished { .. }
            | Entry::RewindStarted { .. }
            | Entry::Rewound { .. }
            | Entry::ContextCleared { .. }
            | Entry::SessionResumed { .. }
            | Entry::PromptEnded { .. } => Vec::new(),
            Entry::CheckpointFailed { failure, .. } => vec![Told::Notice(format!(
                "Halter could not take a checkpoint, so what changes now can't be undone: \
                 {failure}."
            ))],
        }
    }

    /// The reply's tool calls, after its text when none of it was shown as it arrived.
    fn reply(&mut self, turn: u32, blocks: Vec<Block>) -> Vec<Told> {
        let shown = self.streamed.take().is_some();
        let mut told = Vec::new();
        for block in blocks {
            let call = match block {
                Block::Text { text } => {
                    if !shown {
                        told.push(self.message(turn, 1, text));
                    }
                    continue;
                }
                Block::ToolCall { id, name, input } => asked(&id, &name, &input, &self.workspace),
                Block::MalformedToolCall {
                    id,
                    name,
                    arguments,
                    ..
                } => asked(&id, &name, &Value::String(arguments), &self.workspace),
            };
            told.push(Told::update(SessionUpdate::ToolCall(call)));
        }
        told
    }

    /// Text of the reply to one attempt at a model call. Its id differs from any other's, so the
    /// editor starts a new message with it.
    fn message(&self, turn: u32, attempt: u32, text: String) -> Told {
        let id = MessageId::new(format!("{}.{turn}.{attempt}", self.prompt));
        let chunk = ContentChunk::new(text.into()).message_id(id);
        Told::update(SessionUpdate::AgentMessageChunk(chunk))
    }

    fn live_output(&mut self, call_seq: u64, text: &str, bytes_skipped: u64) -> Vec<Told> {
        let Some(call) = self.running.as_mut().filter(|call| call.seq == call_seq) else {
            return Vec::new();
        };
        call.cut |= bytes_skipped > 0;
        call.output.push_str(text);
        if call.output.len() > MOST_LIVE_BYTES {
            let start = call.output.len() - MOST_LIVE_BYTES;
            call.output = call.output[call.output.ceil_char_boundary(start)..].to_owned();
            call.cut = true;
        }
        let update = if call.cut {
            let output = format!("[some output is left out here]\n{}", call.output);
            output_so_far(&call.id, &output)
        } else {
            output_so_far(&call.id, &call.output)
        };
        vec![Told::update(SessionUpdate::ToolCallUpdate(update))]
    }
}

/// Why a model call is made again, and what that means for text the editor already shows.
fn retry_words(failure: &ModelFailure, wait_ms: u64, cut_off: bool) -> String {
    let again = if cut_off {
        " The reply above was cut off, and the next one takes its place."
    } else {
        ""
    };
    format!(
        "The model call failed: {failure}. Trying again in {} s.{again}",
        wait_ms.div_ceil(1000)
    )
}

/// How a prompt's end is told: the protocol's reason, with a sentence where that reason says too
/// little. `Err` is why the prompt failed.
pub(crate) fn prompt_end(end: &EndReason) -> Result<(StopReason, Option<&'static str>), String> {
    Ok(match end {
        EndReason::Completed => (StopReason::EndTurn, None),
        EndReason::Cancelled => (StopReason::Cancelled, None),
        EndReason::TurnCap => (
            StopReason::MaxTurnRequests,
            Some("Stopped at the cap on model calls."),
        ),
        EndReason::TimeCap => (
            StopReason::MaxTurnRequests,
            Some("Stopped at the time cap."),
        ),
        EndReason::CostCap => (
            StopReason::MaxTurnRequests,
            Some("Stopped at the cost cap."),
        ),
        EndReason::CostUnknown => (
            StopReason::MaxTurnRequests,
            Some("Stopped: a reply's cost was not reported, so the cost cap can't be kept."),
        ),
        EndReason::OutputLimit => (
            StopReason::MaxTokens,
            Some("The reply was cut off at its length limit."),
        ),
        EndReason::ContextFull => (
            StopReason::MaxTokens,
            Some("The conversation is longer than the model's window. Start a new session."),
        ),
        // The protocol's own `refusal` would also say that the prompt is left out of the
        // conversation from here on, and Halter keeps it.
        EndReason::Refused => (StopReason::EndTurn, Some("The model declined to answer.")),
        EndReason::ModelError { failure } => {
            return Err(format!("the model call failed: {failure}"));
        }
    })
}
