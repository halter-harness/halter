//! What the editor is told of each thing a session does.

use std::collections::HashMap;
use std::path::PathBuf;

use agent_client_protocol::v1::schema::{ContentChunk, MessageId, SessionUpdate, StopReason};
use halter_core::approval::{DecidedBy, Decision, Question};
use halter_core::boundary::Boundary;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::event::{EndReason, Entry, Line};
use halter_core::hook::failure_after_a_call;
use halter_core::model::{Block, ModelFailure, StopReason as ReplyStop};
use halter_core::session::Event;
use halter_core::web_tools::{WHAT_IS_SENT, WebTool};
use halter_core::when_asked::WhenAsked;
use serde_json::Value;

use crate::question::AskedQuestion;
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
    /// A question the session waits on, for the editor's user.
    Question(Box<AskedQuestion>),
    /// The last question has its answer, from the editor or from elsewhere.
    Decided {
        /// The answer the user gave in the editor, or none when it came from elsewhere.
        in_the_editor: Option<Decision>,
    },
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
    /// The turn that runs, and the attempt at its model call.
    turn: u32,
    attempt: u32,
    /// What the editor was shown of the reply that is on its way.
    streamed: String,
    /// The call that runs.
    running: Option<RunningCall>,
    /// Whether a web tool was called, which its first call tells the user something of.
    used_the_web: bool,
    /// What the session's commands can reach, and who answers its questions.
    boundary: Option<Box<Boundary>>,
    /// The hosts of the question that waits for an answer, if it is about hosts.
    hosts_asked: Vec<String>,
    /// What each call of the last reply was made with, by the id the model gave it.
    called_with: HashMap<String, String>,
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
            turn: 0,
            attempt: 0,
            streamed: String::new(),
            running: None,
            used_the_web: false,
            boundary: None,
            hosts_asked: Vec::new(),
            called_with: HashMap::new(),
        }
    }

    /// What `event` tells the editor, in order, and nothing for one that is not for its user.
    pub(crate) fn of(&mut self, event: Event) -> Vec<Told> {
        match event {
            Event::Recorded(line) => self.of_line(line),
            Event::MessageDelta { text, .. } => {
                self.streamed.push_str(&text);
                vec![self.message(text)]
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
            | Event::Changes(_)
            | Event::RewindRefused { .. } => Vec::new(),
        }
    }

    fn of_line(&mut self, line: Line) -> Vec<Told> {
        match line.entry {
            Entry::PromptStarted { prompt, .. } => {
                self.prompt = prompt;
                Vec::new()
            }
            Entry::TurnStarted { turn, .. } => {
                self.turn = turn;
                self.attempt = 1;
                Vec::new()
            }
            Entry::AssistantMessage { stop, blocks, .. } => self.reply(stop, blocks),
            Entry::ModelCallStopped { .. } => {
                self.streamed.clear();
                Vec::new()
            }
            Entry::ModelCallFailed {
                attempt,
                failure,
                retry_in_ms,
                ..
            } => {
                let cut_off = !std::mem::take(&mut self.streamed).is_empty();
                self.attempt = attempt + 1;
                // A failure with no retry ends the prompt, and the prompt's answer says so.
                retry_in_ms
                    .map(|wait| Told::Notice(retry_words(&failure, wait, cut_off)))
                    .into_iter()
                    .collect()
            }
            Entry::ToolCallStarted { call_id, name, .. } => {
                let first_web_call = WebTool::named(&name).is_some() && !self.used_the_web;
                self.used_the_web |= first_web_call;
                let update = started(&self.shown_id(&call_id));
                self.running = Some(RunningCall {
                    seq: line.seq,
                    id: self.shown_id(&call_id),
                    edit: name == "edit",
                    output: String::new(),
                    cut: false,
                });
                let notice = first_web_call.then(|| Told::Notice(WHAT_IS_SENT.to_owned()));
                let update = Told::update(SessionUpdate::ToolCallUpdate(update));
                notice.into_iter().chain([update]).collect()
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                output,
                ..
            } => {
                let edit = self.running.take().is_some_and(|call| call.edit);
                let update = finished(&self.shown_id(&call_id), status, &output, edit);
                vec![Told::update(SessionUpdate::ToolCallUpdate(update))]
            }
            Entry::SessionStarted(manifest) => {
                self.boundary = manifest.boundary.map(Box::new);
                Vec::new()
            }
            Entry::ApprovalRequested {
                call_id, question, ..
            } => {
                if let Question::Hosts { hosts } = &question {
                    self.hosts_asked.clone_from(hosts);
                }
                self.question(call_id, question).into_iter().collect()
            }
            Entry::ApprovalDecided {
                decision,
                decided_by,
                ..
            } => vec![self.decided(decision, decided_by)],
            entry @ Entry::HookFinished { .. } => failure_after_a_call(&entry)
                .map(Told::Notice)
                .into_iter()
                .collect(),
            // The rest is what the editor sent, what shows in a call's own result, what only the
            // terminal's settings change, or a checkpoint the user stopped with their prompt.
            Entry::CheckpointFailed {
                failure: CheckpointFailure::Stopped,
                ..
            }
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::SessionChanged(_)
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

    /// The reply's tool calls, after the part of its text that did not come as it was written.
    /// The calls of a reply that was cut short never run, so the editor is not told of them.
    fn reply(&mut self, stop: ReplyStop, blocks: Vec<Block>) -> Vec<Told> {
        let shown = std::mem::take(&mut self.streamed);
        let runs = match stop {
            ReplyStop::EndTurn | ReplyStop::ToolUse => true,
            ReplyStop::OutputLimit | ReplyStop::ContextFull | ReplyStop::Refused => false,
        };
        let mut words = String::new();
        let mut calls = Vec::new();
        self.called_with.clear();
        for block in blocks {
            let call = match block {
                Block::Text { text } => {
                    words.push_str(&text);
                    continue;
                }
                Block::ToolCall { id, name, input } => {
                    let command = input["command"].as_str().filter(|_| name == "shell");
                    let called_with = command.map_or_else(|| input.to_string(), str::to_owned);
                    self.called_with.insert(id.clone(), called_with);
                    asked(&self.shown_id(&id), &name, &input, &self.workspace)
                }
                Block::MalformedToolCall {
                    id,
                    name,
                    arguments,
                    ..
                } => {
                    let arguments = Value::String(arguments);
                    asked(&self.shown_id(&id), &name, &arguments, &self.workspace)
                }
            };
            if runs {
                calls.push(Told::update(SessionUpdate::ToolCall(call)));
            }
        }
        // Text that differs from what was shown is sent whole, since a repeat loses nothing.
        let rest = words.strip_prefix(&shown).unwrap_or(&words);
        let rest = (!rest.is_empty()).then(|| self.message(rest.to_owned()));
        rest.into_iter().chain(calls).collect()
    }

    /// Takes in the answer to the last question.
    fn decided(&mut self, decision: Decision, decided_by: DecidedBy) -> Told {
        // Commands reach an allowed host from here on, so later questions say so.
        let hosts = std::mem::take(&mut self.hosts_asked);
        if decision == Decision::Allowed
            && let Some(boundary) = &mut self.boundary
        {
            boundary.allowed_hosts.extend(hosts);
        }
        Told::Decided {
            in_the_editor: (decided_by == DecidedBy::Editor).then_some(decision),
        }
    }

    /// The question about `call_id`, when the user of the editor answers it. A setting or the
    /// reviewer model answers the others by itself.
    fn question(&self, call_id: String, question: Question) -> Option<Told> {
        let boundary = self.boundary.as_ref()?;
        (boundary.when_asked == Some(WhenAsked::Ask)).then(|| {
            Told::Question(Box::new(AskedQuestion {
                shown_id: self.shown_id(&call_id),
                called_with: self.called_with.get(&call_id).cloned().unwrap_or_default(),
                call_id,
                question,
                boundary: Some(boundary.clone()),
            }))
        })
    }

    /// The id the editor knows a call of this turn by. A model may give a call of a later
    /// reply the same id again, and the editor would then take the two for one.
    fn shown_id(&self, call_id: &str) -> String {
        format!("{}.{}.{call_id}", self.prompt, self.turn)
    }

    /// Text of the reply on its way. Each attempt at a model call has an id of its own, so the
    /// editor starts a new message with it.
    fn message(&self, text: String) -> Told {
        let id = MessageId::new(format!("{}.{}.{}", self.prompt, self.turn, self.attempt));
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

#[cfg(test)]
mod tests {
    use agent_client_protocol::v1::schema::ContentBlock;
    use halter_core::extensions::{HookEnding, HookTime};
    use halter_core::model::{Provider, ProviderContent};
    use serde_json::json;

    use super::*;

    fn recorded(entry: Entry) -> Event {
        Event::Recorded(Line {
            seq: 1,
            parent: Some(0),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry,
        })
    }

    fn turn(turn: u32) -> Event {
        recorded(Entry::TurnStarted {
            turn,
            request_sha256: "0".repeat(64),
        })
    }

    fn delta(text: &str) -> Event {
        Event::MessageDelta {
            turn: 1,
            attempt: 1,
            text: text.to_owned(),
        }
    }

    fn text(text: &str) -> Block {
        Block::Text {
            text: text.to_owned(),
        }
    }

    fn replied(stop: ReplyStop, blocks: Vec<Block>) -> Event {
        recorded(Entry::AssistantMessage {
            turn: 1,
            stop,
            blocks,
            usage: None,
            cost_usd: None,
            model: "example-model-1".to_owned(),
            backend: None,
            provider_content: Box::new(ProviderContent {
                provider: Provider::OpenaiResponses,
                message: json!([]),
            }),
        })
    }

    /// The text of each message `events` add to the conversation, with its id, and how many
    /// other things the editor is told.
    fn messages(updates: &mut EventUpdates, events: Vec<Event>) -> (Vec<(String, String)>, usize) {
        let mut messages = Vec::new();
        let mut others = 0;
        for told in events.into_iter().flat_map(|event| updates.of(event)) {
            if let Told::Update(update) = &told
                && let SessionUpdate::AgentMessageChunk(chunk) = update.as_ref()
                && let (Some(id), ContentBlock::Text(text)) = (&chunk.message_id, &chunk.content)
            {
                messages.push((id.to_string(), text.text.clone()));
            } else {
                others += 1;
            }
        }
        (messages, others)
    }

    fn said(id: &str, text: &str) -> (String, String) {
        (id.to_owned(), text.to_owned())
    }

    #[test]
    fn the_part_of_a_reply_that_did_not_stream_is_shown_with_the_reply() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"));
        let events = vec![
            turn(1),
            delta("Let me look."),
            replied(
                ReplyStop::Refused,
                vec![text("Let me look."), text("I can't help with that.")],
            ),
        ];
        assert_eq!(
            messages(&mut updates, events),
            (
                vec![
                    said("0.1.1", "Let me look."),
                    said("0.1.1", "I can't help with that.")
                ],
                0
            )
        );
    }

    #[test]
    fn a_hook_that_failed_after_a_call_is_told_in_a_sentence() {
        let told = |when, code| {
            let mut updates = EventUpdates::new(PathBuf::from("/work"));
            let ended = recorded(Entry::HookFinished {
                call_id: "call_1".to_owned(),
                when,
                command: vec!["/opt/format.sh".to_owned()],
                ending: HookEnding::Exited { code },
                duration_ms: 12,
            });
            let told = updates.of(ended);
            told.into_iter()
                .map(|told| match told {
                    Told::Notice(text) => text,
                    other @ (Told::Update(_) | Told::Question(_) | Told::Decided { .. }) => {
                        panic!("{other:?}")
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            told(HookTime::AfterCall, 3),
            [
                "The hook /opt/format.sh failed after this call: it ended with exit status 3. \
                 What it does to files may be missing or half done. The model was told, and the \
                 work goes on."
            ]
        );
        let nothing: [String; 0] = [];
        assert_eq!(told(HookTime::AfterCall, 0), nothing);
        assert_eq!(told(HookTime::BeforeCall, 3), nothing);
    }

    #[test]
    fn a_reply_after_one_that_was_stopped_is_shown_whole() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"));
        let stopped = recorded(Entry::ModelCallStopped {
            turn: 1,
            attempt: 1,
            usage: None,
            cost_usd: None,
        });
        let events = vec![
            turn(1),
            delta("Let me"),
            stopped,
            recorded(Entry::PromptStarted {
                prompt: 2,
                text: "Go on.".to_owned(),
            }),
            turn(1),
            replied(ReplyStop::Refused, vec![text("Let me not.")]),
        ];
        assert_eq!(
            messages(&mut updates, events).0,
            [said("0.1.1", "Let me"), said("2.1.1", "Let me not.")]
        );
    }

    #[test]
    fn a_reply_that_did_not_stream_after_one_that_failed_is_a_new_message() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"));
        let failed = recorded(Entry::ModelCallFailed {
            turn: 1,
            attempt: 1,
            failure: ModelFailure::ConnectionLost,
            retry_in_ms: Some(1000),
            usage: None,
            cost_usd: None,
        });
        let events = vec![
            turn(1),
            delta("I am al"),
            failed,
            replied(ReplyStop::EndTurn, vec![text("I am all ears.")]),
        ];
        assert_eq!(
            messages(&mut updates, events),
            (
                vec![said("0.1.1", "I am al"), said("0.1.2", "I am all ears.")],
                1
            )
        );
    }

    #[test]
    fn the_calls_of_a_reply_that_was_cut_short_are_not_shown() {
        for (stop, shown) in [
            (ReplyStop::ToolUse, 1),
            (ReplyStop::EndTurn, 1),
            (ReplyStop::OutputLimit, 0),
            (ReplyStop::ContextFull, 0),
            (ReplyStop::Refused, 0),
        ] {
            let mut updates = EventUpdates::new(PathBuf::from("/work"));
            let call = Block::ToolCall {
                id: "call_1".to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": "ls"}),
            };
            let told = messages(&mut updates, vec![turn(1), replied(stop, vec![call])]);
            assert_eq!(told, (Vec::new(), shown), "{stop:?}");
        }
    }

    #[test]
    fn the_first_web_call_of_a_session_comes_with_word_of_where_it_goes() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"));
        let mut told_of = |name: &str| {
            let told = updates.of(call_started(name));
            told.contains(&Told::Notice(WHAT_IS_SENT.to_owned()))
        };
        assert_eq!(
            ["shell", "web_fetch", "web_search"].map(&mut told_of),
            [false, true, false]
        );
    }

    fn call_started(name: &str) -> Event {
        recorded(Entry::ToolCallStarted {
            call_id: "call_1".to_owned(),
            name: name.to_owned(),
            input: Box::new(json!({"command": "ls"})),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: false,
        })
    }

    /// What the editor shows of a command's output after each of `pieces`, each with the bytes
    /// that were dropped before it.
    fn output_shown(pieces: &[(&str, u64)]) -> Vec<String> {
        let mut updates = EventUpdates::new(PathBuf::from("/work"));
        updates.of(call_started("shell"));
        let outputs = pieces.iter().map(|&(text, bytes_skipped)| {
            updates.of(Event::ToolOutput {
                call_seq: 1,
                text: text.to_owned(),
                bytes_skipped,
            })
        });
        outputs
            .map(|told| {
                let [Told::Update(update)] = told.as_slice() else {
                    panic!("a piece of output is one update: {told:?}");
                };
                let update = serde_json::to_value(update).unwrap();
                let text = update["content"][0]["content"]["text"].as_str().unwrap();
                text.trim_matches('`').trim().to_owned()
            })
            .collect()
    }

    #[test]
    fn live_output_says_when_some_of_it_was_dropped_and_keeps_saying_so() {
        let left_out = "[some output is left out here]\n";
        assert_eq!(
            output_shown(&[("one ", 0), ("two ", 3), ("three", 0)]),
            [
                "one".to_owned(),
                format!("{left_out}one two"),
                format!("{left_out}one two three"),
            ]
        );
    }

    #[test]
    fn live_output_keeps_its_newest_8_kib() {
        let full = "a".repeat(8192);
        let shown = output_shown(&[(&full, 0), ("bcd", 0)]);
        assert_eq!(shown[0], full);
        let kept = format!("{}bcd", "a".repeat(8189));
        assert_eq!(shown[1], format!("[some output is left out here]\n{kept}"));
    }

    #[test]
    fn a_host_the_user_allowed_is_named_in_what_later_questions_say_commands_reach() {
        for (decision, reached) in [
            (Decision::Allowed, vec!["metrics.example.org".to_owned()]),
            (Decision::Refused, Vec::new()),
        ] {
            let mut updates = EventUpdates::new(PathBuf::from("/work"));
            let boundary = json!({
                "sandbox": "os", "when_asked": "ask", "sandbox_tool": null, "writable": [],
                "protected": [], "hidden": [], "allowed_hosts": [], "loopback": false, "rules": [],
                "policy_files": [],
                "environment": {"passed": [], "held_back": [], "granted": []},
            });
            updates.boundary = Some(serde_json::from_value(boundary).unwrap());
            let asks = |call_id: &str, question| {
                recorded(Entry::ApprovalRequested {
                    call_id: call_id.to_owned(),
                    input_sha256: String::new(),
                    question,
                })
            };
            let hosts = vec!["metrics.example.org".to_owned()];
            updates.of(asks("call_1", Question::Hosts { hosts }));
            updates.of(recorded(Entry::ApprovalDecided {
                call_id: "call_1".to_owned(),
                decision,
                decided_by: DecidedBy::Editor,
                editor: None,
                waited_ms: 0,
            }));

            let question = Question::Command {
                findings: Vec::new(),
                script_files: Vec::new(),
                changed_beside: Vec::new(),
                more_changed_beside: 0,
                runs_unshown_code: false,
            };
            let told = updates.of(asks("call_2", question));
            let [Told::Question(asked)] = told.as_slice() else {
                panic!("the editor is asked: {told:?}");
            };
            let boundary = asked.boundary.as_ref().unwrap();
            assert_eq!(boundary.allowed_hosts, reached, "{decision:?}");
        }
    }
}
