//! What the editor is told of each thing a session does.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::PathBuf;

use agent_client_protocol::v1::schema::{ContentChunk, MessageId, SessionUpdate, StopReason};
use halter_core::active_path::active_path;
use halter_core::approval::{DecidedBy, Decision, Question};
use halter_core::attached_files::{attached_list, own_words};
use halter_core::boundary::Boundary;
use halter_core::checkpoints::CheckpointFailure;
use halter_core::event::{EndReason, Entry, Guard, Line, ToolStatus};
use halter_core::hook::failure_after_a_call;
use halter_core::inspection::left_changed;
use halter_core::job_input::{JOB, ports_of_a_start};
use halter_core::message_file::{MessageFile, sent_as_pictures};
use halter_core::model::{Block, ModelFailure, StopReason as ReplyStop};
use halter_core::open_folders::recorded_open_folders;
use halter_core::page_comments::commented_page;
use halter_core::picture::SavedPicture;
use halter_core::session::{Event, recorded_allowed_hosts};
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
    /// The same with pictures, which are read as it is sent.
    WithPictures {
        update: Box<SessionUpdate>,
        pictures: Vec<SavedPicture>,
    },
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

    /// `update` with `pictures`, if there are any.
    fn with_pictures(update: SessionUpdate, pictures: Vec<SavedPicture>) -> Told {
        if pictures.is_empty() {
            return Told::update(update);
        }
        Told::WithPictures {
            update: Box::new(update),
            pictures,
        }
    }
}

/// Turns a session's events into what the editor is told.
#[derive(Debug)]
pub(crate) struct EventUpdates {
    /// The folder a relative path in an edit starts from.
    workspace: PathBuf,
    /// Who answers its questions.
    when_asked: WhenAsked,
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
    /// What the session's commands could reach when it began, or none in a record from before
    /// that was written down.
    boundary_at_start: Option<Box<Boundary>>,
    /// The same in the process that runs it now.
    boundary: Option<Box<Boundary>>,
    /// The hosts the user has allowed since the session began.
    hosts_allowed: Vec<String>,
    /// The question it stopped on before it was opened again. The user is asked it once a prompt
    /// carries that work on.
    left_open: Option<(String, Question)>,
    /// The background jobs that run.
    jobs_running: BTreeSet<u32>,
    /// The folders the user has opened to commands since the session began.
    folders_opened: Vec<String>,
    /// The folder of the question that waits for an answer, if it is about one.
    folder_asked: Option<String>,
    /// The hosts of the question that waits for an answer, if it is about hosts.
    hosts_asked: Vec<String>,
    /// The calls of the last reply that have not ended, in the order that they run in. A provider
    /// can give two of them one id, so an id means the first that has it.
    calls: Vec<WaitingCall>,
}

/// A call that has not ended.
#[derive(Debug)]
struct WaitingCall {
    /// The id the model gave it.
    id: String,
    /// The id the editor knows it by.
    shown_id: String,
    /// What it was made with, for a question about it.
    called_with: String,
    /// The ports it names, when it starts a background job.
    job_ports: Option<Vec<u16>>,
}

#[derive(Debug)]
struct RunningCall {
    /// The `seq` of the line that started it, which its live output is known by.
    seq: u64,
    id: String,
    name: String,
    /// The newest part of its output.
    output: String,
    /// Whether some output before that part is not shown.
    cut: bool,
}

impl EventUpdates {
    pub(crate) fn new(workspace: PathBuf, when_asked: WhenAsked) -> EventUpdates {
        EventUpdates {
            workspace,
            when_asked,
            prompt: 0,
            turn: 0,
            attempt: 0,
            streamed: String::new(),
            running: None,
            used_the_web: false,
            boundary_at_start: None,
            boundary: None,
            hosts_allowed: Vec::new(),
            folders_opened: Vec::new(),
            folder_asked: None,
            left_open: None,
            jobs_running: BTreeSet::new(),
            hosts_asked: Vec::new(),
            calls: Vec::new(),
        }
    }

    /// Goes over the conversation so far of a session that is opened again, whose whole record is
    /// `lines`. Returns it as an editor that has none of it shows it. Halter's notices of that
    /// time are left out, but for the ones that say how a prompt ended.
    pub(crate) fn catch_up(&mut self, lines: &[Line]) -> Vec<Told> {
        let mut shown = Vec::new();
        for line in active_path(lines) {
            shown.extend(self.earlier(line));
        }
        // No job outlives the process that ran it, and a rewind leaves the line about its end behind
        // on another branch.
        self.jobs_running.clear();
        // The process that runs the session says in its own line what commands reach, and a
        // rewind it finished first leaves that line behind on another branch.
        let resumed = lines.iter().rev().find_map(|line| match &line.entry {
            Entry::SessionResumed { boundary, .. } => Some(boundary.clone()),
            _ => None,
        });
        if let Some(now) = resumed {
            self.runs_under(now);
        }
        // What the user took back stays so on every branch of the record.
        self.hosts_allowed = recorded_allowed_hosts(lines, self.when_asked);
        self.folders_opened = recorded_open_folders(lines, self.when_asked);
        shown
    }

    /// Decides whether the question the session stopped on is asked again, once a message
    /// carries its prompt on, and returns what the user should know of it. None when it stopped
    /// on no question, or on one about hosts or a folder, which the session asks again when a command
    /// wants them. `certain_person` says that nothing in the editor answers by itself.
    pub(crate) fn settle_left_open(&mut self, certain_person: bool) -> Option<&'static str> {
        let (call_id, question) = self.left_open.take()?;
        if let Question::Hosts { .. } | Question::Folder { .. } = question {
            return None;
        }
        match self.when_asked {
            WhenAsked::Ask if certain_person || !question.needs_a_certain_person() => {
                self.left_open = Some((call_id, question));
                Some("It had a question for you, which Halter then asks again.")
            }
            WhenAsked::Ask => Some(
                "It had a question that only a person can answer, and your editor may answer by \
                 itself, so the answer is no.",
            ),
            WhenAsked::Review if matches!(question, Question::Keys { .. }) => {
                self.left_open = Some((call_id, question));
                Some("It had a question for you, which Halter then asks again.")
            }
            WhenAsked::Review => {
                Some("It had a question for you, which the reviewer you set answers this time.")
            }
            WhenAsked::Refuse => Some(
                "It had a question for you. The answer is no this time, as you set it with \
                 when_asked.",
            ),
            WhenAsked::Allow => Some(
                "It had a question for you. The answer is yes this time, as you set it with \
                 when_asked.",
            ),
            WhenAsked::Bypass => Some(
                "It had a question for you. The answer is yes this time, since you started Halter in \
                 bypass mode.",
            ),
            // Halter refuses this setting for an editor.
            WhenAsked::Wait => None,
        }
    }

    /// What `line` of an earlier process shows of the conversation.
    fn earlier(&mut self, line: &Line) -> Vec<Told> {
        // A question that was open then can still be open now.
        if let Entry::UserMessage { text, attached, .. } = &line.entry {
            return vec![user_message(line.seq, text, attached)];
        }
        let told = self.of_line(line.clone());
        if let Entry::PromptStarted { text, attached, .. } = &line.entry {
            return vec![user_message(line.seq, text, attached)];
        }
        if let Entry::PromptEnded { end, .. } = &line.entry {
            let words = match prompt_end(end) {
                Ok((_, words)) => words.map(Cow::into_owned),
                Err(problem) => Some(format!("The prompt failed: {problem}.")),
            };
            return words.map(Told::Notice).into_iter().collect();
        }
        if let Entry::ApprovalRequested {
            call_id, question, ..
        } = &line.entry
        {
            self.left_open = Some((call_id.clone(), question.clone()));
        }
        if let Entry::ApprovalDecided { .. } = &line.entry {
            self.left_open = None;
        }
        told.into_iter()
            .filter(|told| matches!(told, Told::Update(_) | Told::WithPictures { .. }))
            .collect()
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
            Event::ModelProgress(_)
            | Event::CheckpointProgress(_)
            | Event::CheckpointStore(_)
            | Event::WorkspaceCopy(_)
            | Event::RewindPreview { .. }
            | Event::RewindDifferences { .. }
            | Event::Changes(_)
            | Event::NotesDone
            | Event::HelperProgress { .. }
            | Event::InspectionDone(_)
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
                let notice = self.call_failed(attempt, &failure, retry_in_ms);
                notice.into_iter().collect()
            }
            Entry::ToolCallStarted { call_id, name, .. } => {
                self.call_started(line.seq, &call_id, &name)
            }
            Entry::ToolCallFinished {
                call_id,
                status,
                output,
                pictures,
                ..
            } => {
                let update = self.ended(&call_id, status, &output);
                vec![Told::with_pictures(update, pictures)]
            }
            Entry::SessionStarted(manifest) => {
                self.boundary_at_start = manifest.boundary.map(Box::new);
                self.boundary.clone_from(&self.boundary_at_start);
                Vec::new()
            }
            Entry::SessionResumed { boundary, .. } => {
                self.runs_under(boundary);
                Vec::new()
            }
            // The message carries on the work of the prompt that waits for this answer.
            Entry::UserMessage { .. } => {
                let left_open = self.left_open.take();
                left_open
                    .and_then(|(call_id, question)| self.question(call_id, question))
                    .into_iter()
                    .collect()
            }
            Entry::ApprovalRequested {
                call_id, question, ..
            } => self.asked(call_id, question).into_iter().collect(),
            Entry::ApprovalDecided {
                decision,
                decided_by,
                ..
            } => vec![self.decided(decision, decided_by)],
            Entry::JobStarted { job, .. } => {
                self.jobs_running.insert(job);
                Vec::new()
            }
            Entry::JobEnded { job, .. } => {
                self.jobs_running.remove(&job);
                Vec::new()
            }
            entry @ (Entry::HookFinished { .. } | Entry::Inspected { .. }) => {
                let words = failure_after_a_call(&entry).or_else(|| left_by_an_inspection(&entry));
                words.map(Told::Notice).into_iter().collect()
            }
            Entry::GuardMessage { guard, .. } => guard_notice(guard).into_iter().collect(),
            Entry::GitChecked { findings, .. } => vec![Told::Notice(findings.for_the_user())],
            // The rest is what the editor sent, what shows in a call's own result, what only the
            // terminal's settings or the next request change, what the prompt's end says, or a
            // checkpoint the user stopped with their prompt.
            Entry::CheckpointFailed {
                failure: CheckpointFailure::Stopped,
                ..
            }
            | Entry::ApprovalReviewed { .. }
            | Entry::SessionChanged(_)
            | Entry::RewindStarted { .. }
            | Entry::Rewound { .. }
            | Entry::ContextCleared { .. }
            | Entry::PicturesCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::NotesWritten { .. }
            | Entry::PartTitled { .. }
            | Entry::Compacted { .. }
            | Entry::CheckStarted { .. }
            | Entry::CheckFinished { .. }
            | Entry::HelperStarted { .. }
            | Entry::HelperEnded { .. }
            | Entry::PromptEnded { .. } => Vec::new(),
            Entry::CheckpointFailed { failure, .. } => vec![Told::Notice(format!(
                "Halter could not take a checkpoint, so what changes now can't be undone: \
                 {failure}."
            ))],
        }
    }

    /// The `attempt` to ask the model failed, and the next one starts after `retry_in_ms`.
    fn call_failed(
        &mut self,
        attempt: u32,
        failure: &ModelFailure,
        retry_in_ms: Option<u64>,
    ) -> Option<Told> {
        let cut_off = !std::mem::take(&mut self.streamed).is_empty();
        self.attempt = attempt + 1;
        // A failure with no retry ends the prompt, and the prompt's answer says so.
        retry_in_ms.map(|wait| Told::Notice(retry_words(failure, wait, cut_off)))
    }

    /// The call that the line `seq` started, with word of what a web search sends before the first.
    fn call_started(&mut self, seq: u64, call_id: &str, name: &str) -> Vec<Told> {
        let first_web_call = WebTool::named(name).is_some() && !self.used_the_web;
        self.used_the_web |= first_web_call;
        let update = started(&self.shown_id(call_id));
        self.running = Some(RunningCall {
            seq,
            id: self.shown_id(call_id),
            name: name.to_owned(),
            output: String::new(),
            cut: false,
        });
        let notice = first_web_call.then(|| Told::Notice(WHAT_IS_SENT.to_owned()));
        let update = Told::update(SessionUpdate::ToolCallUpdate(update));
        notice.into_iter().chain([update]).collect()
    }

    /// The call `call_id` has ended with `output`.
    fn ended(&mut self, call_id: &str, status: ToolStatus, output: &str) -> SessionUpdate {
        let running = self.running.take();
        let name = running.map_or_else(String::new, |call| call.name);
        let update = finished(&self.shown_id(call_id), status, output, &name);
        if let Some(ended) = self.calls.iter().position(|call| call.id == call_id) {
            self.calls.remove(ended);
        }
        SessionUpdate::ToolCallUpdate(update)
    }

    /// The call that `call_id` means now.
    fn waiting(&self, call_id: &str) -> Option<&WaitingCall> {
        self.calls.iter().find(|call| call.id == call_id)
    }

    /// Adds a call of the reply, made with `called_with`, and gives the id the editor knows it by.
    /// It comes with its `job_ports` when it starts a background job.
    /// A model may give a call of a later reply the same id again, and a provider may give two of
    /// one reply the same, and the editor would then take the two for one.
    fn add_call(&mut self, id: String, called_with: String, job_ports: Option<Vec<u16>>) -> String {
        let shown_id = match self.calls.iter().filter(|call| call.id == id).count() {
            0 => self.id_of_a_first(&id),
            before => format!("{}#{}", self.id_of_a_first(&id), before + 1),
        };
        self.calls.push(WaitingCall {
            id,
            shown_id: shown_id.clone(),
            called_with,
            job_ports,
        });
        shown_id
    }

    /// The id the editor knows the first call of this turn by that has the id `call_id`.
    fn id_of_a_first(&self, call_id: &str) -> String {
        format!("{}.{}.{call_id}", self.prompt, self.turn)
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
        self.calls.clear();
        for block in blocks {
            let call = match block {
                Block::Text { text } => {
                    words.push_str(&text);
                    continue;
                }
                Block::ToolCall { id, name, input } => {
                    let is_run = matches!(name.as_str(), "shell" | JOB);
                    let command = input["command"].as_str().filter(|_| is_run);
                    let called_with = command.map_or_else(|| input.to_string(), str::to_owned);
                    asked(
                        &self.add_call(id, called_with, ports_of_a_start(&name, &input)),
                        &name,
                        &input,
                        &self.workspace,
                    )
                }
                Block::MalformedToolCall {
                    id,
                    name,
                    arguments,
                    ..
                } => {
                    let shown_id = self.add_call(id, arguments.clone(), None);
                    let arguments = Value::String(arguments);
                    asked(&shown_id, &name, &arguments, &self.workspace)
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

    /// Takes in the boundary of the process that resumed the session. None says that it is the
    /// one the session began with.
    fn runs_under(&mut self, resumed: Option<Box<Boundary>>) {
        self.boundary = resumed.or_else(|| self.boundary_at_start.clone());
    }

    /// Takes in a question the session asks now.
    fn asked(&mut self, call_id: String, question: Question) -> Option<Told> {
        self.hosts_asked = match &question {
            Question::Hosts { hosts } => hosts.clone(),
            Question::Command { .. }
            | Question::Keys { .. }
            | Question::Folder { .. }
            | Question::ToolCall { .. } => Vec::new(),
        };
        self.folder_asked = match &question {
            Question::Folder { folder } => Some(folder.clone()),
            Question::Command { .. }
            | Question::Keys { .. }
            | Question::Hosts { .. }
            | Question::ToolCall { .. } => None,
        };
        self.question(call_id, question)
    }

    /// Takes in the answer to the last question.
    fn decided(&mut self, decision: Decision, decided_by: DecidedBy) -> Told {
        // Commands reach an allowed host and an opened folder from here on, so later questions say
        // so.
        let hosts = std::mem::take(&mut self.hosts_asked);
        let folder = self.folder_asked.take();
        if decision == Decision::Allowed {
            self.hosts_allowed.extend(hosts);
            self.folders_opened.extend(folder);
        }
        Told::Decided {
            in_the_editor: (decided_by == DecidedBy::Editor).then_some(decision),
        }
    }

    /// The question about `call_id`, when the user of the editor answers it. A setting or the
    /// reviewer model answers the others by itself.
    fn question(&self, call_id: String, question: Question) -> Option<Told> {
        let mut boundary = self.boundary.clone();
        if let Some(boundary) = &mut boundary {
            let allowed = &mut boundary.allowed_hosts;
            allowed.extend_from_slice(&self.hosts_allowed);
            boundary.writable.extend_from_slice(&self.folders_opened);
        }
        let only_the_user =
            self.when_asked == WhenAsked::Review && matches!(question, Question::Keys { .. });
        (self.when_asked == WhenAsked::Ask || only_the_user).then(|| {
            let (called_with, job_ports) = self
                .waiting(&call_id)
                .map_or_else(Default::default, |call| {
                    (call.called_with.clone(), call.job_ports.clone())
                });
            Told::Question(Box::new(AskedQuestion {
                shown_id: self.shown_id(&call_id),
                called_with,
                job_ports,
                jobs_run: !self.jobs_running.is_empty(),
                call_id,
                question,
                boundary,
            }))
        })
    }

    /// The id the editor knows the call by that `call_id` means now.
    fn shown_id(&self, call_id: &str) -> String {
        self.waiting(call_id)
            .map_or_else(|| self.id_of_a_first(call_id), |call| call.shown_id.clone())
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

/// The user's own words in the prompt or message `text`, which the line `seq` holds, with the
/// names of what they attached, what their comments are on and the pictures the model got.
fn user_message(seq: u64, text: &str, files: &[MessageFile]) -> Told {
    let attached = attached_list(text);
    let mut words = own_words(text).to_owned();
    if !attached.is_empty() {
        words = format!("{words}\n\n{}", attached.join("\n"));
    }
    if let Some(page) = commented_page(text) {
        words = format!("{words}\n\n{page}");
    }
    let id = MessageId::new(format!("user.{seq}"));
    let chunk = ContentChunk::new(words.into()).message_id(id);
    let pictures = sent_as_pictures(files).map(|(_, picture)| picture.clone());
    Told::with_pictures(SessionUpdate::UserMessageChunk(chunk), pictures.collect())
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
pub(crate) fn prompt_end(
    end: &EndReason,
) -> Result<(StopReason, Option<Cow<'static, str>>), String> {
    let (stop, words) = match end {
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
        EndReason::NoUsableReply => (
            StopReason::EndTurn,
            Some(
                "Stopped: the model gave an empty reply or wrote a tool call as text, so the work \
                 may not be done.",
            ),
        ),
        EndReason::ContextFull {
            largest: Some(largest),
        } => {
            let words = format!(
                "The next request is over the context limit even with the older turns compacted. \
                 Its largest part is {largest}. Start a new session."
            );
            return Ok((StopReason::MaxTokens, Some(words.into())));
        }
        EndReason::ContextFull { largest: None } => (
            StopReason::MaxTokens,
            Some("The conversation is longer than the model's window. Start a new session."),
        ),
        EndReason::CheckFailed => (
            StopReason::EndTurn,
            Some("Stopped: the check still fails after the model's last try."),
        ),
        EndReason::CheckNotRun => (
            StopReason::EndTurn,
            Some(
                "Stopped: the check did not run to its end, so nothing shows that the work is done.",
            ),
        ),
        // The protocol's own `refusal` would also say that the prompt is left out of the
        // conversation from here on, and Halter keeps it.
        EndReason::Refused => (StopReason::EndTurn, Some("The model declined to answer.")),
        EndReason::ModelError { failure } => {
            return Err(format!("the model call failed: {failure}"));
        }
    };
    Ok((stop, words.map(Cow::Borrowed)))
}

/// What an inspection left changed, or none when `entry` does not end one that did.
fn left_by_an_inspection(entry: &Entry) -> Option<String> {
    match entry {
        Entry::Inspected {
            not_put_back,
            repository_moved,
            ..
        } => left_changed(not_put_back, *repository_moved),
        _ => None,
    }
}

/// What the editor is told of a guard's message, or none for one whose cause shows elsewhere.
fn guard_notice(guard: Guard) -> Option<Told> {
    match guard {
        // Such a reply would otherwise be followed by another with no word of why.
        Guard::CutOffReply => Some(Told::Notice(
            "The reply was cut off at the output limit. Asked the model to go on.".to_owned(),
        )),
        Guard::EmptyReply => Some(Told::Notice(
            "The reply was empty. Asked the model to go on.".to_owned(),
        )),
        Guard::TypedCall => Some(Told::Notice(
            "The reply held a tool call written as text, so nothing ran. Asked the model to make \
             the call."
                .to_owned(),
        )),
        Guard::FinishCheck
        | Guard::CheckSet
        | Guard::Check
        | Guard::RunningJobs
        | Guard::Inspection => None,
    }
}

#[cfg(test)]
mod tests {
    use agent_client_protocol::v1::schema::ContentBlock;
    use halter_core::approval::Finding;
    use halter_core::event::{LargestPart, RequestPart, SessionChange, ToolStatus};
    use halter_core::extensions::{HookEnding, HookTime};
    use halter_core::job_ending::JobEnding;
    use halter_core::model::{Provider, ProviderContent};
    use halter_core::nested_git::{GitFinding, GitFindings};
    use halter_core::page_comments::{PageComment, PageComments};
    use serde_json::json;

    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn an_editor_shows_what_the_comments_of_a_prompt_are_on() {
        let all = PageComments {
            title: "Report".to_owned(),
            version: 1,
            comments: vec![PageComment {
                quote: Some("The gap grew".to_owned()),
                words: "Say when.".to_owned(),
            }],
        };
        let told = user_message(3, &all.prompt(), &[]);
        let (Told::WithPictures { update, .. } | Told::Update(update)) = told else {
            panic!("a message is an update");
        };
        let SessionUpdate::UserMessageChunk(chunk) = *update else {
            panic!("it is a message of the user's");
        };
        assert_eq!(chunk.content, all.prompt().into());
    }

    fn recorded(entry: Entry) -> Event {
        Event::Recorded(line(1, entry))
    }

    /// The line `seq` of a record that was never rewound.
    fn line(seq: u64, entry: Entry) -> Line {
        Line {
            seq,
            parent: seq.checked_sub(1),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry,
        }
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
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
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
    fn an_inspection_is_told_of_only_when_it_left_something_changed() {
        let inspected = |files: &[&str], moved: bool| {
            let entry = json!({"type": "inspected", "helper": 1, "points": [], "findings": [],
                "dropped": [], "put_back": ["a"], "not_put_back": files,
                "repository_moved": moved});
            serde_json::from_value(entry).unwrap()
        };
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let nothing = updates.of(recorded(inspected(&[], false)));
        assert!(nothing.is_empty(), "{nothing:?}");
        let told = updates.of(recorded(inspected(&["a.db"], true)));
        let words = left_changed(&["a.db".to_owned()], true).unwrap();
        assert!(
            matches!(&told[..], [Told::Notice(notice)] if *notice == words),
            "{told:?}"
        );
    }

    #[test]
    fn a_hook_that_failed_after_a_call_is_told_in_a_sentence() {
        let told = |when, code| {
            let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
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
                    other @ (Told::Update(_)
                    | Told::WithPictures { .. }
                    | Told::Question(_)
                    | Told::Decided { .. }) => panic!("{other:?}"),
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
    fn what_was_taken_out_of_a_repository_is_told_in_a_sentence() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let findings = GitFindings {
            undone: vec![GitFinding {
                folder: "lib".to_owned(),
                names: vec!["core.pager".to_owned()],
            }],
            ..GitFindings::default()
        };
        let words = findings.for_the_user();
        let told = updates.of(recorded(Entry::GitChecked {
            call_id: None,
            findings,
        }));
        assert!(
            matches!(&told[..], [Told::Notice(notice)] if *notice == words),
            "{told:?}"
        );
    }

    #[test]
    fn a_reply_after_one_that_was_stopped_is_shown_whole() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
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
                attached: Vec::new(),
                pasted: Vec::new(),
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
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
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
    fn a_prompt_whose_request_stays_too_large_says_what_takes_the_room() {
        let end = EndReason::ContextFull {
            largest: Some(LargestPart {
                part: RequestPart::UserMessage,
                seq: Some(1),
                tokens: 350_000,
            }),
        };
        let words = "The next request is over the context limit even with the older turns \
                     compacted. Its largest part is one of your messages, about 350K tokens. \
                     Start a new session.";
        assert_eq!(
            prompt_end(&end),
            Ok((StopReason::MaxTokens, Some(words.into())))
        );
    }

    #[test]
    fn a_prompt_that_the_check_ended_ends_the_turn_and_says_that_it_did_not_pass() {
        let failed = "Stopped: the check still fails after the model's last try.";
        let not_run =
            "Stopped: the check did not run to its end, so nothing shows that the work is done.";
        for (end, words) in [
            (EndReason::CheckFailed, failed),
            (EndReason::CheckNotRun, not_run),
        ] {
            assert_eq!(
                prompt_end(&end),
                Ok((StopReason::EndTurn, Some(words.into())))
            );
        }
    }

    #[test]
    fn a_look_at_a_picture_ends_with_what_was_sent_and_the_picture() {
        let picture = json!({
            "file": "outputs/4-1.png", "sha256": "0".repeat(64), "bytes": 900, "format": "png",
            "size": {"width": 8, "height": 8}, "source_sha256": "1".repeat(64),
        });
        let entry = |value| recorded(serde_json::from_value(value).unwrap());
        for name in ["view", "shell"] {
            let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
            updates.of(entry(json!({
                "type": "tool_call_started", "call_id": "call_1", "name": name,
                "input": {"path": "red.png"},
            })));
            let output = "red.png: picture, 8x8, shown to you at 8x8.";
            let told = updates.of(entry(json!({
                "type": "tool_call_finished", "call_id": "call_1", "status": "completed",
                "output": output, "bytes_left_out": 0, "pictures": [picture],
            })));
            let [Told::WithPictures { update, pictures }] = told.as_slice() else {
                panic!("{told:?}");
            };
            assert_eq!(serde_json::to_value(pictures).unwrap(), json!([picture]));
            let shown = serde_json::to_value(update).unwrap()["content"][0].to_string();
            assert_eq!(
                shown.contains("8x8, sent at 8x8."),
                name == "view",
                "{shown}"
            );
        }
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
            let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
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
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let mut told_of = |name: &str| {
            let told = updates.of(call_started(name));
            told.contains(&Told::Notice(WHAT_IS_SENT.to_owned()))
        };
        assert_eq!(
            ["shell", "web_fetch", "web_search"].map(&mut told_of),
            [false, true, false]
        );
    }

    #[test]
    fn the_end_of_an_edit_leaves_its_change_on_show_and_the_end_of_a_command_brings_its_output() {
        let brings_text = |name: &str| {
            let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
            updates.of(call_started(name));
            let told = updates.of(call_finished());
            let [Told::Update(update)] = told.as_slice() else {
                panic!("the end of a call is one update: {told:?}");
            };
            !serde_json::to_value(update).unwrap()["content"].is_null()
        };
        assert_eq!(["edit", "shell"].map(brings_text), [false, true]);
    }

    fn call_finished() -> Event {
        recorded(Entry::ToolCallFinished {
            page: None,
            call_id: "call_1".to_owned(),
            status: ToolStatus::Completed,
            output: "done".to_owned(),
            exit_code: None,
            duration_ms: None,
            bytes_left_out: 0,
            output_file: None,
            pictures: Vec::new(),
            network: None,
            workspace_after: None,
            closed_late: false,
            outside_text: false,
            addresses: Vec::new(),
        })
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
            settled_by: None,
        })
    }

    /// What the editor shows of a command's output after each of `pieces`, each with the bytes
    /// that were dropped before it.
    fn output_shown(pieces: &[(&str, u64)]) -> Vec<String> {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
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

    /// A boundary whose policy allows `host` and under which a person is asked.
    fn boundary(host: &str) -> Box<Boundary> {
        let boundary = json!({
            "sandbox": "os", "when_asked": "ask", "sandbox_tool": null, "writable": [],
            "protected": [], "hidden": [], "allowed_hosts": [host], "loopback": false,
            "rules": [], "policy_files": [],
            "environment": {"passed": [], "held_back": [], "granted": []},
        });
        serde_json::from_value(boundary).unwrap()
    }

    fn requested(call_id: &str, question: Question) -> Entry {
        Entry::ApprovalRequested {
            call_id: call_id.to_owned(),
            input_sha256: String::new(),
            question,
        }
    }

    fn decided(decision: Decision) -> Entry {
        Entry::ApprovalDecided {
            call_id: "call_1".to_owned(),
            decision,
            decided_by: DecidedBy::Editor,
            editor: None,
            waited_ms: 0,
        }
    }

    fn about_a_command() -> Question {
        Question::Command {
            findings: Vec::new(),
            script_files: Vec::new(),
            changed_beside: Vec::new(),
            more_changed_beside: 0,
            runs_unshown_code: false,
        }
    }

    fn about_a_host() -> Question {
        Question::Hosts {
            hosts: vec!["metrics.example.org".to_owned()],
        }
    }

    /// The hosts that the only thing told, a question, says commands reach.
    fn reached(told: &[Told]) -> Vec<String> {
        let [Told::Question(asked)] = told else {
            panic!("the editor is asked: {told:?}");
        };
        asked.boundary.as_ref().unwrap().allowed_hosts.clone()
    }

    #[test]
    fn a_job_is_shown_as_the_calls_about_it_and_its_question_names_its_command() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let call = |id: &str, input: Value| Block::ToolCall {
            id: id.to_owned(),
            name: "job".to_owned(),
            input,
        };
        let start = call(
            "call_1",
            json!({"action": "start", "command": "npm run dev", "ports": [5173]}),
        );
        let stop = call("call_2", json!({"action": "stop", "job": 1}));
        let told = updates.of(replied(ReplyStop::ToolUse, vec![start, stop]));
        let titles: Vec<&str> = told
            .iter()
            .filter_map(|told| match told {
                Told::Update(update) => match update.as_ref() {
                    SessionUpdate::ToolCall(call) => Some(call.title.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["Start job: npm run dev", "Stop job 1"]);

        let told = updates.of(recorded(requested("call_1", about_a_command())));
        let [Told::Question(asked)] = told.as_slice() else {
            panic!("the editor is asked: {told:?}");
        };
        assert_eq!(asked.called_with, "npm run dev");
        assert_eq!(asked.job_ports, Some(vec![5173]));
    }

    #[test]
    fn a_question_says_whether_background_jobs_run() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let started = |job| {
            recorded(Entry::JobStarted {
                job,
                call_id: format!("call_{job}"),
                command: "npm run dev".to_owned(),
                ports: Vec::new(),
                output_file: format!("outputs/job-{job}.txt"),
                workspace_before: None,
            })
        };
        let ended = |job| {
            recorded(Entry::JobEnded {
                job,
                ending: JobEnding::StoppedByUser,
                ran_ms: None,
                output_bytes: None,
                network: None,
                workspace_after: None,
            })
        };
        let events = [started(1), started(2), ended(1), ended(2)];

        let jobs_run = events.map(|event| {
            assert_eq!(updates.of(event).len(), 0);
            let told = updates.of(recorded(requested("call_9", about_a_command())));
            let [Told::Question(asked)] = told.as_slice() else {
                panic!("the editor is asked: {told:?}");
            };
            asked.jobs_run
        });

        assert_eq!(jobs_run, [true, true, true, false]);
    }

    #[test]
    fn no_job_of_before_runs_in_a_session_that_is_opened_again() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        // A rewind leaves the line about the job's end on another branch, so it is missing here.
        let started = Entry::JobStarted {
            job: 1,
            call_id: "call_1".to_owned(),
            command: "npm run dev".to_owned(),
            ports: Vec::new(),
            output_file: "outputs/job-1.txt".to_owned(),
            workspace_before: None,
        };
        updates.catch_up(&[line(0, started)]);

        let told = updates.of(recorded(requested("call_9", about_a_command())));

        assert!(matches!(&told[..], [Told::Question(asked)] if !asked.jobs_run));
    }

    #[test]
    fn a_question_shows_the_call_it_is_about_when_a_reply_gives_calls_one_id() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let shell = |command: &str| Block::ToolCall {
            id: "call_1".to_owned(),
            name: "shell".to_owned(),
            input: json!({"command": command}),
        };
        let malformed = Block::MalformedToolCall {
            id: "call_1".to_owned(),
            name: "shell".to_owned(),
            arguments: "{".to_owned(),
            error: "it ends too early".to_owned(),
        };
        let calls = vec![shell("terraform destroy"), malformed, shell("npm run dev")];
        let told = updates.of(replied(ReplyStop::ToolUse, calls));
        let shown = told.iter().map(|told| match told {
            Told::Update(update) => match update.as_ref() {
                SessionUpdate::ToolCall(call) => call.tool_call_id.to_string(),
                other => panic!("the editor is shown a call: {other:?}"),
            },
            other => panic!("the editor is shown a call: {other:?}"),
        });
        assert_eq!(
            shown.collect::<Vec<_>>(),
            ["0.0.call_1", "0.0.call_1#2", "0.0.call_1#3"]
        );
        let mut asked = Vec::new();
        for _ in 0..3 {
            let told = updates.of(recorded(requested("call_1", about_a_command())));
            let [Told::Question(question)] = told.as_slice() else {
                panic!("the editor is asked: {told:?}");
            };
            let ended = updates.of(call_finished());
            let ended = match ended.as_slice() {
                [Told::Update(update)] => serde_json::to_value(update).unwrap(),
                other => panic!("the end of a call is one update: {other:?}"),
            };
            assert_eq!(ended["toolCallId"], question.shown_id.as_str());
            asked.push((question.called_with.clone(), question.shown_id.clone()));
        }
        let expected = [
            ("terraform destroy", "0.0.call_1"),
            ("{", "0.0.call_1#2"),
            ("npm run dev", "0.0.call_1#3"),
        ];
        assert_eq!(
            asked,
            expected.map(|(command, id)| (command.to_owned(), id.to_owned()))
        );
    }

    #[test]
    fn a_host_the_user_allowed_is_named_in_what_later_questions_say_commands_reach() {
        for (decision, more) in [
            (Decision::Allowed, Some("metrics.example.org")),
            (Decision::Refused, None),
        ] {
            let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
            updates.boundary = Some(boundary("a.example"));
            updates.of(recorded(requested("call_1", about_a_host())));
            updates.of(recorded(decided(decision)));

            let told = updates.of(recorded(requested("call_2", about_a_command())));
            let expected: Vec<_> = ["a.example"].into_iter().chain(more).collect();
            assert_eq!(reached(&told), expected, "{decision:?}");
        }
    }

    fn about_a_folder() -> Question {
        Question::Folder {
            folder: "/home/user/Desktop".to_owned(),
        }
    }

    #[test]
    fn a_folder_the_user_opened_is_named_in_what_later_questions_say_commands_write() {
        let written = |told: &[Told]| {
            let [Told::Question(asked)] = told else {
                panic!("the editor is asked: {told:?}");
            };
            asked.boundary.as_ref().unwrap().writable.clone()
        };
        for (decision, folders) in [
            (Decision::Allowed, &["/home/user/Desktop"][..]),
            (Decision::Refused, &[]),
        ] {
            let new = || {
                let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
                updates.boundary = Some(boundary("a.example"));
                updates.boundary_at_start = updates.boundary.clone();
                updates
            };
            let answers = [requested("call_1", about_a_folder()), decided(decision)];

            let mut updates = new();
            for entry in answers.clone() {
                updates.of(recorded(entry));
            }
            let told = updates.of(recorded(requested("call_2", about_a_command())));
            assert_eq!(written(&told), folders, "{decision:?}");

            let mut opened_again = new();
            let lines = (0..).zip(answers).map(|(seq, entry)| line(seq, entry));
            let lines: Vec<_> = lines.collect();
            opened_again.catch_up(&lines);
            let told = opened_again.of(recorded(requested("call_2", about_a_command())));
            assert_eq!(written(&told), folders, "{decision:?}");
        }
    }

    fn resumed(boundary: Option<Box<Boundary>>) -> Entry {
        let entry = json!({
            "type": "session_resumed", "bytes_cut": 0, "calls_in_doubt": [],
            "halter": {"version": "0.0.1", "commit": "2".repeat(40), "dirty": false},
            "limits": {"max_turns": 1, "max_seconds": 1, "max_cost_usd": null},
        });
        let mut entry: Entry = serde_json::from_value(entry).unwrap();
        if let Entry::SessionResumed {
            boundary: of_the_line,
            ..
        } = &mut entry
        {
            *of_the_line = boundary;
        }
        entry
    }

    #[test]
    fn a_question_after_a_resume_says_what_commands_reach_now() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        updates.boundary_at_start = Some(boundary("at-start.example"));
        updates.of(recorded(requested("call_1", about_a_host())));
        updates.of(recorded(decided(Decision::Allowed)));

        // A resume with nothing to say of its boundary goes by the one the session began with.
        for (now, policy) in [
            (Some(boundary("now.example")), "now.example"),
            (None, "at-start.example"),
        ] {
            updates.of(recorded(resumed(now)));
            let told = updates.of(recorded(requested("call_2", about_a_command())));
            assert_eq!(reached(&told), [policy, "metrics.example.org"]);
        }
    }

    #[test]
    fn what_a_rewind_left_behind_still_says_what_commands_reach() {
        let taken_back = Entry::SessionChanged(Box::new(SessionChange {
            hosts_taken_back: vec!["back.example".to_owned()],
            ..SessionChange::default()
        }));
        let hosts = vec!["back.example".to_owned(), "kept.example".to_owned()];
        let lines = [
            line(0, requested("call_1", Question::Hosts { hosts })),
            line(1, decided(Decision::Allowed)),
            line(2, taken_back),
            line(3, resumed(Some(boundary("now.example")))),
            Line {
                parent: Some(1),
                ..line(4, decided(Decision::Refused))
            },
        ];
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        updates.catch_up(&lines);

        let told = updates.of(recorded(requested("call_2", about_a_command())));
        assert_eq!(reached(&told), ["now.example", "kept.example"]);
    }

    #[test]
    fn only_the_first_use_of_a_key_is_put_to_the_user_while_the_reviewer_answers() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Review);
        let about_a_key = Question::Keys {
            names: vec!["DEPLOY_TOKEN".to_owned()],
            servers: BTreeMap::new(),
        };
        let told = updates.of(recorded(requested("call_1", about_a_key)));
        assert!(matches!(&told[..], [Told::Question(_)]), "{told:?}");
        updates.of(recorded(decided(Decision::Allowed)));
        let told = updates.of(recorded(requested("call_1", about_a_command())));
        assert!(!matches!(&told[..], [Told::Question(_)]), "{told:?}");
    }

    #[test]
    fn a_question_is_asked_in_a_session_whose_record_has_no_boundary() {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), WhenAsked::Ask);
        let told = updates.of(recorded(requested("call_1", about_a_command())));
        assert!(matches!(&told[..], [Told::Question(asked)] if asked.boundary.is_none()));
    }

    /// What is said of `question`, left open before the session was opened again, and whether
    /// it is asked again.
    fn left_open(
        question: Question,
        when_asked: WhenAsked,
        certain_person: bool,
    ) -> (Option<&'static str>, bool) {
        let mut updates = EventUpdates::new(PathBuf::from("/work"), when_asked);
        updates.catch_up(&[line(0, requested("call_1", question))]);
        let said = updates.settle_left_open(certain_person);
        let carried_on = recorded(Entry::UserMessage {
            prompt: 1,
            text: "Go on.".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        });
        let asked = matches!(updates.of(carried_on)[..], [Told::Question(_)]);
        (said, asked)
    }

    #[test]
    fn only_a_question_the_editor_may_answer_is_asked_again() {
        let about_the_search = || Question::ToolCall {
            name: "web_search".to_owned(),
            server: None,
            findings: vec![Finding::SearchNotChosen],
        };
        let again = (
            Some("It had a question for you, which Halter then asks again."),
            true,
        );
        let ask = WhenAsked::Ask;
        assert_eq!(left_open(about_a_command(), ask, false), again);
        assert_eq!(left_open(about_the_search(), ask, true), again);
        let about_a_key = || Question::Keys {
            names: vec!["DEPLOY_TOKEN".to_owned()],
            servers: BTreeMap::new(),
        };
        assert_eq!(left_open(about_a_key(), ask, false), again);
        assert_eq!(left_open(about_a_key(), WhenAsked::Review, false), again);
        assert_eq!(left_open(about_a_host(), ask, true), (None, false));
        assert_eq!(left_open(about_a_folder(), ask, true), (None, false));
        for (question, when_asked, part) in [
            (about_the_search(), ask, "only a person can answer"),
            (about_a_command(), WhenAsked::Allow, "The answer is yes"),
            (about_a_command(), WhenAsked::Bypass, "The answer is yes"),
            (about_a_command(), WhenAsked::Refuse, "The answer is no"),
            (about_a_command(), WhenAsked::Review, "the reviewer you set"),
        ] {
            let (said, asked) = left_open(question, when_asked, false);
            assert!(said.unwrap().contains(part), "{said:?}");
            assert!(!asked, "{when_asked:?}");
        }

        let answered = [
            line(0, requested("call_1", about_a_command())),
            line(1, decided(Decision::Allowed)),
        ];
        let mut updates = EventUpdates::new(PathBuf::from("/work"), ask);
        updates.catch_up(&answered);
        assert_eq!(updates.settle_left_open(true), None);
    }
}
