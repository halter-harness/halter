//! A session: the loop that sends the conversation to the model, runs the tools it asks for and
//! writes every step to the record, until something ends the prompt.

use std::future::{Future, pending};
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::mpsc::{self, Receiver, Sender};
use tokio::task::JoinHandle;

use crate::clock::Clock;
use crate::context::{ContextError, build_request, request_sha256};
use crate::event::{EndReason, Entry, Line, ToolStatus};
use crate::limits::{Limits, Used};
use crate::manifest::{BuildInfo, Manifest, ManifestError};
use crate::model::{
    DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest, StopReason, Usage,
};
use crate::profile::{Prices, Profile};
use crate::record::{Record, RecordError};
use crate::resume::{EditLanding, InDoubt, Step, edit_landing};
use crate::retry::{retry_wait, spread_permille};
use crate::tool::edit::{EditError, EditInput, EditPlan, apply_edit, plan_edit};
use crate::tool::output_file::{OutputFolder, OutputLimits};
use crate::tool::shell::{Ending, Shell, TimeLimit};
use crate::tool_call::{Call, Checked, calls};
use crate::totals::{cost_usd, prompt_and_session_totals};

/// How many events wait for a slow client before the loop waits for it.
const EVENT_BUFFER: usize = 64;

/// How many commands wait for the loop before a sender waits.
const COMMAND_BUFFER: usize = 8;

/// Everything a new session needs besides its prompt and its model.
#[derive(Debug, Clone)]
pub struct SessionSetup<C> {
    /// The profile, with any command-line values already applied.
    pub profile: Profile,
    /// The folder the tools work in.
    pub workspace: PathBuf,
    /// The caps on this run.
    pub limits: Limits,
    /// The folder that holds one folder per session.
    pub sessions_dir: PathBuf,
    /// The build that runs the session.
    pub halter: BuildInfo,
    /// The new session's id: lowercase letters, digits, `-` and `_`. Each session needs its
    /// own, and the waits between retries are spread by it.
    pub session_id: String,
    /// The clock every line is stamped with and every wait is measured by.
    pub clock: C,
}

/// What a session tells its client.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A line of the record. It is on disk before the client sees it.
    Recorded(Line),
    /// Text from the model as it arrives, before its reply is complete.
    ///
    /// The text belongs to no reply, and a client drops what it showed of it, when the next
    /// recorded line is not the reply: a `model_call_failed` line for the same attempt, or a
    /// `model_call_stopped` line after a cancel or the prompt's time ran out during the call.
    MessageDelta {
        /// The turn the text belongs to.
        turn: u32,
        /// The attempt the text belongs to, counted from 1.
        attempt: u32,
        /// The new text.
        text: String,
    },
}

/// What a client may ask of a running session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// End the prompt now. A model call is dropped, a running command is stopped and its call
    /// ends as cancelled, the calls after it end as not run, and the prompt ends as cancelled.
    Cancel,
}

/// Why a session could not start or carry on.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    /// The workspace is not a folder that can be used.
    #[error("the workspace {} cannot be used: {problem}", .path.display())]
    Workspace {
        /// The workspace as given.
        path: PathBuf,
        /// What is wrong with it.
        problem: String,
    },
    /// The manifest could not be built from the setup.
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    /// The record could not be created or written. The session stops before the step the line
    /// was for.
    #[error(transparent)]
    Record(#[from] RecordError),
    /// The record could not be turned into a request, which means a bug in Halter.
    #[error(transparent)]
    Context(#[from] ContextError),
    /// A resume found the last prompt ended and was given no new one.
    #[error("the session's last prompt ended as {}, so there is nothing to carry on; give a prompt to start the next one", end_name(.end))]
    NothingToResume {
        /// How the last prompt ended.
        end: EndReason,
    },
    /// A resume was given a new prompt while the last one has not ended.
    #[error(
        "prompt {prompt} has not ended, so a new prompt cannot start; resume with no prompt to finish it"
    )]
    PromptUnfinished {
        /// The unfinished prompt.
        prompt: u32,
    },
    /// A resume found no prompt in the record and was given none.
    #[error("the session has no prompt yet; give one to start it")]
    NoPrompt,
    /// The record's lines do not fit together the way the loop writes them, so a resume could
    /// repeat or skip an action.
    #[error("the record cannot be carried on: {problem}")]
    RecordDoesNotFit {
        /// What does not fit.
        problem: String,
    },
    /// The session's task was stopped from outside before its prompt ended, as when the async
    /// runtime shuts down.
    #[error("the session stopped before its prompt ended")]
    Stopped,
}

/// A running session.
///
/// Dropping it stops the session at once: a running command's process group is killed, and the
/// record ends wherever the session was, as after a crash.
#[derive(Debug)]
pub struct SessionHandle {
    /// Everything the session does, in order. It closes after the `prompt_ended` line.
    pub events: Receiver<Event>,
    /// Where a client sends commands.
    pub commands: Sender<Command>,
    // Taken only by `finish`, which consumes the handle.
    task: Option<JoinHandle<Result<EndReason, SessionError>>>,
}

impl SessionHandle {
    /// Waits for the prompt to end, and says why it ended.
    ///
    /// Events not yet read are dropped, so read them first. No event waits for a client after
    /// this is called, so a client that stopped reading cannot hold the session up. An `Err`
    /// means the session stopped part way, and the record ends where it stopped.
    ///
    /// # Panics
    ///
    /// When the session's task panicked, which is a bug in Halter, the panic carries on here.
    pub async fn finish(mut self) -> Result<EndReason, SessionError> {
        self.events.close();
        let task = self
            .task
            .take()
            .expect("the task is taken only here, and this consumes the handle");
        match task.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => resume_unwind(error.into_panic()),
            Err(_) => Err(SessionError::Stopped),
        }
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

/// Starts a new session and runs its first prompt in a task of its own.
///
/// A caller can rely on this:
/// - When this returns `Ok`, the session's folder and line 0 are on disk. Anything wrong with
///   the setup is an `Err` before anything is created.
/// - Every recorded event is on disk before it is sent, and events arrive in the record's order.
/// - Every tool call in a complete reply gets one `tool_call_finished` line before
///   `prompt_ended`, unless the session stops part way, which `finish` reports.
/// - The API key's variable, if the profile names one, is taken out of every command's
///   environment.
///
/// # Panics
///
/// When called outside a Tokio runtime, as `tokio::spawn` does.
pub fn start<C, M>(
    setup: SessionSetup<C>,
    prompt: String,
    model: M,
) -> Result<SessionHandle, SessionError>
where
    C: Clock + 'static,
    M: ModelClient + Send + Sync + 'static,
{
    let workspace = workspace_folder(&setup.workspace)?;
    let Some(workspace_text) = workspace.to_str() else {
        return Err(SessionError::Workspace {
            path: setup.workspace,
            problem: "its path is not valid UTF-8".to_owned(),
        });
    };
    let workspace_text = workspace_text.to_owned();
    let prices = setup.profile.price_usd_per_million_tokens;
    let hidden_env: Vec<String> = setup.profile.model.api_key_env.iter().cloned().collect();
    let manifest = Manifest::new(
        setup.session_id.clone(),
        setup.halter,
        setup.profile,
        setup.limits,
        workspace_text,
    )?;
    let (record, first_line) = Record::create(&setup.sessions_dir, setup.clock.now(), manifest)?;
    let parts = Parts {
        record,
        lines: Vec::new(),
        id: setup.session_id,
        workspace,
        hidden_env,
        limits: setup.limits,
        prices,
        clock: setup.clock,
        model,
    };
    Ok(spawn(parts, move |mut session| async move {
        session.announce(first_line).await;
        session.run_prompt(1, prompt).await
    }))
}

/// What a session's task is made from, for a new session or a resumed one.
pub(crate) struct Parts<C, M> {
    pub(crate) record: Record,
    /// The lines already in the record, every request is built from them.
    pub(crate) lines: Vec<Line>,
    pub(crate) id: String,
    pub(crate) workspace: PathBuf,
    /// Variables taken out of every command's environment.
    pub(crate) hidden_env: Vec<String>,
    pub(crate) limits: Limits,
    pub(crate) prices: Option<Prices>,
    pub(crate) clock: C,
    pub(crate) model: M,
}

/// Starts a session's task, which runs `body` on the session, and returns its handle.
pub(crate) fn spawn<C, M, F, Fut>(parts: Parts<C, M>, body: F) -> SessionHandle
where
    C: Clock + 'static,
    M: ModelClient + Send + Sync + 'static,
    F: FnOnce(Session<C, M>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<EndReason, SessionError>> + Send + 'static,
{
    let (events, events_receiver) = mpsc::channel(EVENT_BUFFER);
    let (commands_sender, commands) = mpsc::channel(COMMAND_BUFFER);
    let outputs = OutputFolder::new(parts.record.folder(), OutputLimits::DEFAULT);
    let session = Session {
        record: parts.record,
        lines: parts.lines,
        id: parts.id,
        shell: Shell::new(parts.workspace.clone(), parts.hidden_env, outputs),
        workspace: parts.workspace,
        limits: parts.limits,
        prices: parts.prices,
        clock: parts.clock,
        model: parts.model,
        events,
        cancel: CancelSignal {
            commands,
            open: true,
        },
        prompt: 0,
        prompt_started: Timestamp::UNIX_EPOCH,
    };
    let task = tokio::spawn(body(session));
    SessionHandle {
        events: events_receiver,
        commands: commands_sender,
        task: Some(task),
    }
}

/// The workspace as an absolute path with no links in it, once it is known to be a folder.
pub(crate) fn workspace_folder(given: &Path) -> Result<PathBuf, SessionError> {
    let problem = |problem: String| SessionError::Workspace {
        path: given.to_owned(),
        problem,
    };
    let folder = given
        .canonicalize()
        .map_err(|error| problem(error.to_string()))?;
    if !folder.is_dir() {
        return Err(problem("it is not a folder".to_owned()));
    }
    Ok(folder)
}

/// One session's state while its task runs.
pub(crate) struct Session<C, M> {
    record: Record,
    // Every line written so far, so each request is built from the record alone.
    lines: Vec<Line>,
    id: String,
    shell: Shell,
    workspace: PathBuf,
    limits: Limits,
    prices: Option<Prices>,
    clock: C,
    model: M,
    events: Sender<Event>,
    cancel: CancelSignal,
    prompt: u32,
    prompt_started: Timestamp,
}

/// How one model call ended, retries included.
enum CallOutcome {
    Reply(ModelReply),
    Ended(EndReason),
}

/// One attempt at a model call: how it ended, and the token counts it reported before then.
struct Attempt {
    ended: AttemptEnd,
    usage: Option<Usage>,
}

/// How one attempt at a model call ended.
enum AttemptEnd {
    Done(Result<ModelReply, ModelFailure>),
    Cancelled,
    OutOfTime,
}

impl<C: Clock, M: ModelClient> Session<C, M> {
    /// Runs the prompt with this number until something ends it, and returns why it ended.
    async fn run_prompt(&mut self, number: u32, text: String) -> Result<EndReason, SessionError> {
        self.prompt = number;
        self.prompt_started = self.clock.now();
        self.write(Entry::PromptStarted {
            prompt: self.prompt,
            text,
        })
        .await?;
        self.run_turns(1).await
    }

    /// Writes the `session_resumed` line, then takes the step a resume worked out and carries
    /// the prompt on from there.
    pub(crate) async fn resume(
        &mut self,
        resumed: Entry,
        step: Step,
    ) -> Result<EndReason, SessionError> {
        self.write(resumed).await?;
        // The prompt's time starts again in each process.
        self.prompt_started = self.clock.now();
        match step {
            Step::NewPrompt { number, text } => self.run_prompt(number, text).await,
            Step::EndPrompt { prompt, end } => {
                self.prompt = prompt;
                self.end_prompt(end).await
            }
            Step::CallModel { prompt, turn } => {
                self.prompt = prompt;
                self.run_turns(turn).await
            }
            Step::CloseCalls {
                prompt,
                turn,
                in_doubt,
                not_started,
            } => {
                self.prompt = prompt;
                if let Some(in_doubt) = in_doubt {
                    self.close_in_doubt(in_doubt).await?;
                }
                match self.run_calls(not_started).await? {
                    Some(end) => self.end_prompt(end).await,
                    None => self.run_turns(turn + 1).await,
                }
            }
        }
    }

    /// Writes the result line of a call that was running when the harness stopped.
    async fn close_in_doubt(&mut self, in_doubt: InDoubt) -> Result<(), SessionError> {
        let call_id = in_doubt.call.id;
        let line = match in_doubt.call.checked {
            Checked::Shell { .. } => finished(
                call_id,
                ToolStatus::Unknown,
                "the harness stopped while this command was running, so it may have run in part \
                 or in full"
                    .to_owned(),
            ),
            Checked::Edit { edit, .. } => {
                let landing = edit_landing(
                    &edit,
                    &self.workspace,
                    &self.id,
                    &call_id,
                    in_doubt.before_sha256.as_deref(),
                    in_doubt.after_sha256.as_deref(),
                );
                match landing {
                    EditLanding::NotLanded(plan) => {
                        return self.apply_planned(call_id, &plan).await;
                    }
                    EditLanding::Landed => finished(
                        call_id,
                        ToolStatus::Completed,
                        format!(
                            "edited {}; the harness stopped before it could say so",
                            edit.path
                        ),
                    ),
                    EditLanding::Unknown(why) => finished(
                        call_id,
                        ToolStatus::Unknown,
                        format!(
                            "the harness stopped during this edit, and {why}, so it may or may not \
                             have been made"
                        ),
                    ),
                }
            }
            // A rejected call writes no intent line, so it is never in doubt.
            Checked::Rejected(reason) => finished(call_id, ToolStatus::Rejected, reason),
        };
        self.write(line).await
    }

    /// Runs turns from `turn` on until something ends the prompt.
    async fn run_turns(&mut self, mut turn: u32) -> Result<EndReason, SessionError> {
        loop {
            // Checked before each turn rather than after, so a cap of 0 allows no turn at all.
            if let Some(cap) = self.limits.reached(&self.used()) {
                return self.end_prompt(cap).await;
            }
            if let Some(reason) = self.run_turn(turn).await? {
                return self.end_prompt(reason).await;
            }
            turn += 1;
        }
    }

    /// Runs one turn: the request, the model's reply and the tools it asks for. Returns the
    /// reason the prompt ends, or none when the model is waiting for the tools' results.
    async fn run_turn(&mut self, turn: u32) -> Result<Option<EndReason>, SessionError> {
        let request = build_request(&self.lines)?;
        self.write(Entry::TurnStarted {
            turn,
            request_sha256: request_sha256(&request),
        })
        .await?;
        let reply = match self.call_with_retries(&request, turn).await? {
            CallOutcome::Reply(reply) => reply,
            CallOutcome::Ended(reason) => return Ok(Some(reason)),
        };
        let calls = calls(&reply.blocks);
        let cut_short = match reply.stop {
            StopReason::EndTurn | StopReason::ToolUse => None,
            StopReason::OutputLimit => Some(EndReason::OutputLimit),
            StopReason::ContextFull => Some(EndReason::ContextFull),
            StopReason::Refused => Some(EndReason::Refused),
        };
        self.write(Entry::AssistantMessage {
            turn,
            stop: reply.stop,
            cost_usd: self.cost_of(reply.usage.as_ref()),
            blocks: reply.blocks,
            usage: reply.usage,
            model: reply.model,
            backend: reply.backend,
            provider_content: reply.provider_content,
        })
        .await?;
        // A reply cut short is never sent back, so none of its calls run: an input cut off at
        // the output limit may be half written.
        if cut_short.is_some() {
            return Ok(cut_short);
        }
        if calls.is_empty() {
            return Ok(Some(EndReason::Completed));
        }
        self.run_calls(calls).await
    }

    /// Runs a reply's calls one at a time, in order. Once one ends the prompt, the rest are
    /// closed as not run, so every call has a result.
    async fn run_calls(&mut self, calls: Vec<Call>) -> Result<Option<EndReason>, SessionError> {
        let mut ends = None;
        for call in calls {
            if ends.is_none() && self.cancel.is_waiting() {
                ends = Some(EndReason::Cancelled);
            }
            if ends.is_none() && self.limits.time_left(self.prompt_time()).is_zero() {
                ends = Some(EndReason::TimeCap);
            }
            if ends.is_some() {
                self.write(not_run(call.id)).await?;
                continue;
            }
            ends = self.run_call(call).await?;
        }
        Ok(ends)
    }

    /// Runs one call and writes its lines. Returns the reason the prompt ends, if the call was
    /// cut off by a cancel or by the prompt's time running out.
    async fn run_call(&mut self, call: Call) -> Result<Option<EndReason>, SessionError> {
        match call.checked {
            Checked::Rejected(reason) => {
                self.write(finished(call.id, ToolStatus::Rejected, reason))
                    .await?;
                Ok(None)
            }
            Checked::Shell {
                input,
                command,
                limit,
            } => {
                self.write(started(&call.id, call.name, input, None, None))
                    .await?;
                self.run_shell(call.id, &command, limit).await
            }
            Checked::Edit { input, edit } => {
                self.run_edit(call.id, call.name, input, &edit).await?;
                Ok(None)
            }
        }
    }

    async fn run_shell(
        &mut self,
        call_id: String,
        command: &str,
        limit: Duration,
    ) -> Result<Option<EndReason>, SessionError> {
        let left = self.limits.time_left(self.prompt_time());
        // When both run out together, the prompt's time is out too, so the calls after this one
        // must not run.
        let limit = if left <= limit {
            TimeLimit::PromptTime(left)
        } else {
            TimeLimit::Command(limit)
        };
        let seq = self
            .lines
            .last()
            .expect("the call's tool_call_started line was just written")
            .seq;
        let run = self
            .shell
            .run(command, seq, limit, &self.clock, self.cancel.cancelled())
            .await;
        let ends = match run.ending {
            Ending::Cancelled => Some(EndReason::Cancelled),
            Ending::TimedOut(TimeLimit::PromptTime(_)) => Some(EndReason::TimeCap),
            Ending::TimedOut(TimeLimit::Command(_))
            | Ending::Exited(_)
            | Ending::Signalled(_)
            | Ending::CouldNotStart(_)
            | Ending::Abandoned(_) => None,
        };
        self.write(Entry::ToolCallFinished {
            call_id,
            status: run.status(),
            exit_code: run.exit_code(),
            duration_ms: Some(millis(run.duration)),
            bytes_left_out: run.bytes_left_out,
            output: run.output,
            output_file: run.output_file,
        })
        .await?;
        Ok(ends)
    }

    /// Plans an edit, writes its intent line with both hashes, then makes it. An edit that
    /// cannot be planned changes nothing, so it gets only its result line.
    async fn run_edit(
        &mut self,
        call_id: String,
        name: String,
        input: serde_json::Value,
        edit: &EditInput,
    ) -> Result<(), SessionError> {
        let plan = match plan_edit(edit, &self.workspace, &self.id, &call_id) {
            Ok(plan) => plan,
            Err(error) => {
                let line = finished(call_id, ToolStatus::Failed, error.to_string());
                return self.write(line).await;
            }
        };
        let intent = started(
            &call_id,
            name,
            input,
            plan.before_sha256.clone(),
            Some(plan.after_sha256.clone()),
        );
        self.write(intent).await?;
        self.apply_planned(call_id, &plan).await
    }

    /// Makes a planned edit whose intent line is on disk, and writes its result line.
    async fn apply_planned(
        &mut self,
        call_id: String,
        plan: &EditPlan,
    ) -> Result<(), SessionError> {
        let began = self.clock.now();
        let (status, output) = match apply_edit(plan) {
            Ok(summary) => (ToolStatus::Completed, summary),
            // The file was changed, so the edit did its job; the text says it may not last.
            Err(error @ EditError::NotFlushed { .. }) => (ToolStatus::Completed, error.to_string()),
            Err(error) => (ToolStatus::Failed, error.to_string()),
        };
        self.write(Entry::ToolCallFinished {
            call_id,
            status,
            output,
            exit_code: None,
            duration_ms: Some(millis(self.since(began))),
            bytes_left_out: 0,
            output_file: None,
        })
        .await
    }

    /// Calls the model until it replies, the failure is not worth another try, the attempts run
    /// out, the prompt's time would run out during the wait, or the prompt is cancelled.
    async fn call_with_retries(
        &mut self,
        request: &ModelRequest,
        turn: u32,
    ) -> Result<CallOutcome, SessionError> {
        let mut attempt = 1;
        loop {
            let Attempt { ended, usage } = self.call_once(request, turn, attempt).await;
            let failure = match ended {
                AttemptEnd::Done(Ok(reply)) => return Ok(CallOutcome::Reply(reply)),
                AttemptEnd::Done(Err(failure)) => failure,
                AttemptEnd::Cancelled => {
                    self.write_stopped(turn, attempt, usage).await?;
                    return Ok(CallOutcome::Ended(EndReason::Cancelled));
                }
                AttemptEnd::OutOfTime => {
                    self.write_stopped(turn, attempt, usage).await?;
                    return Ok(CallOutcome::Ended(EndReason::TimeCap));
                }
            };
            let spread = spread_permille(&self.id, self.prompt, turn, attempt);
            let time_left = self.limits.time_left(self.prompt_time());
            let (wait, ends) = match retry_wait(&failure, attempt, spread) {
                // A failed attempt can be billed, so it can use up the cost cap too.
                Some(wait) if wait < time_left => match self.cap_after(usage.as_ref()) {
                    Some(cap) => (None, Some(cap)),
                    None => (Some(wait), None),
                },
                // A wait that would outlast the prompt's time is not started.
                Some(_) => (None, Some(EndReason::TimeCap)),
                None => (None, Some(end_after(&failure))),
            };
            self.write(Entry::ModelCallFailed {
                turn,
                attempt,
                failure,
                retry_in_ms: wait.map(millis),
                cost_usd: self.cost_of(usage.as_ref()),
                usage,
            })
            .await?;
            if let Some(reason) = ends {
                return Ok(CallOutcome::Ended(reason));
            }
            if let Some(wait) = wait {
                tokio::select! {
                    biased;
                    () = self.cancel.cancelled() => {
                        return Ok(CallOutcome::Ended(EndReason::Cancelled));
                    }
                    () = self.clock.sleep(wait) => {}
                }
            }
            attempt += 1;
        }
    }

    /// Writes that an attempt was stopped part way, with what it had used by then.
    async fn write_stopped(
        &mut self,
        turn: u32,
        attempt: u32,
        usage: Option<Usage>,
    ) -> Result<(), SessionError> {
        self.write(Entry::ModelCallStopped {
            turn,
            attempt,
            cost_usd: self.cost_of(usage.as_ref()),
            usage,
        })
        .await
    }

    /// The cap that would end the prompt once an attempt that used `usage` is counted, before
    /// its line is written.
    fn cap_after(&self, usage: Option<&Usage>) -> Option<EndReason> {
        let mut used = self.used();
        used.session_cost_usd = used
            .session_cost_usd
            .map(|cost| cost + self.cost_of(usage).unwrap_or_default());
        self.limits.reached(&used)
    }

    /// What tokens cost, or none without prices or without the tokens.
    fn cost_of(&self, usage: Option<&Usage>) -> Option<f64> {
        cost_usd(usage?, self.prices.as_ref())
    }

    /// Makes one model call, passing its text on as it arrives, unless the prompt is cancelled
    /// or its time runs out first. Either way the attempt carries the token counts the call
    /// reported, since the provider bills a call cut off part way too.
    async fn call_once(&mut self, request: &ModelRequest, turn: u32, attempt: u32) -> Attempt {
        let time_left = self.limits.time_left(self.prompt_time());
        let out_of_time = self.clock.sleep(time_left);
        let (sink, mut deltas) = DeltaSink::channel();
        let call = self.model.call(request, &sink);
        tokio::pin!(out_of_time, call);
        let ended = loop {
            tokio::select! {
                biased;
                () = self.cancel.cancelled() => break AttemptEnd::Cancelled,
                () = &mut out_of_time => break AttemptEnd::OutOfTime,
                Some(text) = deltas.recv() => {
                    // A client that has fallen behind holds up the stream, but not a cancel.
                    tokio::select! {
                        biased;
                        () = self.cancel.cancelled() => break AttemptEnd::Cancelled,
                        () = send(&self.events, Event::MessageDelta { turn, attempt, text }) => {}
                    }
                }
                result = &mut call => {
                    // Text pushed just before the reply came back is still waiting.
                    while let Ok(text) = deltas.try_recv() {
                        send(&self.events, Event::MessageDelta { turn, attempt, text }).await;
                    }
                    break AttemptEnd::Done(result);
                }
            }
        };
        Attempt {
            ended,
            usage: sink.usage_seen(),
        }
    }

    /// Writes `prompt_ended` with the totals counted from the record.
    async fn end_prompt(&mut self, end: EndReason) -> Result<EndReason, SessionError> {
        let (prompt_totals, session_totals) =
            prompt_and_session_totals(&self.lines, self.prices.as_ref());
        self.write(Entry::PromptEnded {
            prompt: self.prompt,
            end: end.clone(),
            prompt_totals,
            session_totals,
        })
        .await?;
        Ok(end)
    }

    /// What the prompt and the session have used, counted from the record, so a resumed prompt
    /// keeps the turns it used before.
    fn used(&self) -> Used {
        let (prompt, session) = prompt_and_session_totals(&self.lines, self.prices.as_ref());
        Used {
            prompt_turns: prompt.turns,
            prompt_time: self.prompt_time(),
            session_cost_usd: session.cost_usd,
        }
    }

    fn prompt_time(&self) -> Duration {
        self.since(self.prompt_started)
    }

    /// The time since `then`. A clock stepped back counts as no time.
    fn since(&self, then: Timestamp) -> Duration {
        Duration::try_from(self.clock.now().duration_since(then)).unwrap_or_default()
    }

    /// Writes a line to the record, then passes it to the client.
    async fn write(&mut self, entry: Entry) -> Result<(), SessionError> {
        let line = self.record.append(self.clock.now(), entry)?;
        self.announce(line).await;
        Ok(())
    }

    /// Keeps a line that is already on disk and passes it to the client.
    async fn announce(&mut self, line: Line) {
        self.lines.push(line.clone());
        send(&self.events, Event::Recorded(line)).await;
    }
}

/// Passes an event to the client, waiting while its buffer is full.
async fn send(events: &Sender<Event>, event: Event) {
    // The send fails only once the client has stopped listening. The record on disk still gets
    // every line, so the event can go.
    let _ = events.send(event).await;
}

/// The commands channel, read only for cancels.
struct CancelSignal {
    commands: Receiver<Command>,
    // False once every sender is gone, after which no cancel can come.
    open: bool,
}

impl CancelSignal {
    /// Resolves when a cancel arrives, and never once no cancel can come.
    async fn cancelled(&mut self) {
        while self.open {
            match self.commands.recv().await {
                Some(Command::Cancel) => return,
                None => self.open = false,
            }
        }
        pending::<()>().await;
    }

    /// Whether a cancel has arrived and not been acted on.
    fn is_waiting(&mut self) -> bool {
        match self.commands.try_recv() {
            Ok(Command::Cancel) => true,
            Err(_) => false,
        }
    }
}

/// How a prompt ends when a model call fails and is not tried again.
pub(crate) fn end_after(failure: &ModelFailure) -> EndReason {
    match failure {
        ModelFailure::ContextTooLong => EndReason::ContextFull,
        ModelFailure::RateLimited { .. }
        | ModelFailure::Overloaded
        | ModelFailure::ServerError
        | ModelFailure::ConnectionLost
        | ModelFailure::Stalled
        | ModelFailure::QuotaExhausted
        | ModelFailure::AuthFailed
        | ModelFailure::ModelNotFound { .. }
        | ModelFailure::CertificateRejected { .. }
        | ModelFailure::BadRequest { .. }
        | ModelFailure::BadReply { .. } => EndReason::ModelError {
            failure: failure.clone(),
        },
    }
}

fn started(
    call_id: &str,
    name: String,
    input: serde_json::Value,
    before_sha256: Option<String>,
    after_sha256: Option<String>,
) -> Entry {
    Entry::ToolCallStarted {
        call_id: call_id.to_owned(),
        name,
        input,
        before_sha256,
        after_sha256,
    }
}

/// The result line of a call that never ran a tool.
fn finished(call_id: String, status: ToolStatus, output: String) -> Entry {
    Entry::ToolCallFinished {
        call_id,
        status,
        output,
        exit_code: None,
        duration_ms: None,
        bytes_left_out: 0,
        output_file: None,
    }
}

fn not_run(call_id: String) -> Entry {
    finished(
        call_id,
        ToolStatus::NotRun,
        "not run: the prompt ended before this call's turn came".to_owned(),
    )
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// An end reason by its name in the record, such as `turn_cap`.
fn end_name(end: &EndReason) -> String {
    let value = serde_json::to_value(end)
        .expect("an end reason holds no map, so it always converts to JSON");
    value["reason"].as_str().unwrap_or("unknown").to_owned()
}
