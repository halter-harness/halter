//! Runs a helper: starts a session of its own inside this one, waits for it and writes its lines.

use std::future::{Future, pending};
use std::ops::ControlFlow;
use std::panic::resume_unwind;
use std::path::Path;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc::{self, Sender, UnboundedReceiver};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use super::{
    Command, Event, Parts, Session, SessionError, SessionHandle, StartedBy, Watched, granted_terms,
    only_when_sent, spawn, until_done,
};
use crate::added_tool::{CallEnding, ToolAnswer};
use crate::advisor::{ASKED_TOO_OFTEN, asked_too_often};
use crate::boundary::Boundary;
use crate::call_gate::CallGate;
use crate::checkpoints::CheckpointsOff;
use crate::clock::Clock;
use crate::context::last_words;
use crate::event::{EndReason, Entry, Line, SCHEMA_VERSION, SessionChange, SwitchedHook, Totals};
use crate::helper::{Helper, SharedModel, question_in};
use crate::helper_run::{HELPERS_FOLDER, HelperOutcome, HelperRole, helper_record};
use crate::inspector::{ToInspect, report_tool};
use crate::limits::Limits;
use crate::manifest::{BuildInfo, Manifest, Mode, check_cost_cap};
use crate::model::{ModelClient, Usage};
use crate::network_use::NetworkUse;
use crate::person_at::PersonAt;
use crate::prompt::helper_prompt;
use crate::record::{Record, RecordError, read_lines};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sandbox_setting::SandboxSetting;
use crate::session_checkpoints::CheckpointSetup;
use crate::tool::{ToolSpec, shell_alone};
use crate::tool_findings::has_outside_text;
use crate::totals::session_totals;
use crate::when_asked::WhenAsked;

/// The helpers that run now. Dropping it stops them.
#[derive(Default)]
pub(super) struct RunningHelpers {
    runs: JoinSet<(u32, Result<HelperRun, SessionError>)>,
    /// How to tell each one to stop, until they were told.
    stops: Vec<oneshot::Sender<()>>,
}

impl RunningHelpers {
    /// Follows the helper number `number` on `handle` until it ends. It gets each change to the
    /// user's hooks that comes from `hooks_changed`.
    fn add(
        &mut self,
        number: u32,
        handle: SessionHandle,
        hooks_changed: UnboundedReceiver<Vec<SwitchedHook>>,
        events: Sender<Event>,
    ) {
        let (stop, stopped) = oneshot::channel();
        self.stops.push(stop);
        self.runs.spawn(async move {
            let progress = Progress {
                helper: number,
                events,
            };
            let run = followed(handle, only_when_sent(stopped), hooks_changed, &progress).await;
            (number, run)
        });
    }

    /// The number of the next helper to end, and what came of it. Once `stop` resolves, every one is
    /// told to end. It never resolves when none runs.
    async fn next_end(
        &mut self,
        stop: impl Future<Output = ()>,
    ) -> (u32, Result<HelperRun, SessionError>) {
        let mut stop = pin!(stop);
        loop {
            tokio::select! {
                biased;
                () = &mut stop, if !self.stops.is_empty() => {
                    for stop in self.stops.drain(..) {
                        // It fails only once that helper has ended by itself.
                        let _ = stop.send(());
                    }
                }
                Some(ended) = self.runs.join_next() => match ended {
                    Ok(ended) => return ended,
                    Err(error) => resume_unwind(error.into_panic()),
                },
                else => return pending().await,
            }
        }
    }
}

/// What came of a helper.
pub(super) struct HelperRun {
    /// Why its conversation ended.
    pub(super) end: EndReason,
    /// Its own record.
    pub(super) lines: Vec<Line>,
}

/// What is said to a helper.
pub(super) enum Said {
    /// This question. It answers in one prompt.
    Question(String),
    /// The two messages of an inspection of this work.
    Work(Arc<ToInspect>),
}

/// What a helper needs to start.
pub(super) struct Start {
    /// The helper's number.
    pub(super) number: u32,
    said: Said,
    /// The snapshot of the workspace just before it, or none when none was taken.
    pub(super) workspace_before: Option<String>,
    limits: Limits,
    /// Where its commands run, or none in the `outside` setting.
    sandbox: Option<SessionSandbox>,
}

/// What a helper's own record adds up to, for the line that ends it.
struct Reckoning {
    used: Totals,
    outside_text: bool,
    network: Option<Box<NetworkUse>>,
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Asks `helper` the question in `input`, for the call `call_id`, and gives it `limit`, or what is
    /// left of the prompt's time by then. Returns what the call answers, and whether the user stopped
    /// it.
    pub(super) async fn answer_of_helper(
        &mut self,
        helper: &Helper,
        call_id: &str,
        input: &serde_json::Value,
        limit: Duration,
    ) -> Result<(ToolAnswer, bool), SessionError> {
        let not_sent = |why| Ok((answer(CallEnding::NotSent { why }), false));
        let question = match question_in(input) {
            Ok(question) => question,
            Err(why) => return not_sent(why),
        };
        let said = match helper.role {
            HelperRole::Advisor if asked_too_often(&self.log.lines, self.prompt) => {
                return not_sent(ASKED_TOO_OFTEN.to_owned());
            }
            HelperRole::Advisor => match self.for_the_advisor(call_id, question).await? {
                ControlFlow::Continue(message) => message,
                ControlFlow::Break(stopped) => {
                    let why = "The advisor was not asked, since the prompt was over first.";
                    let not_asked = CallEnding::NotSent {
                        why: why.to_owned(),
                    };
                    return Ok((answer(not_asked), stopped));
                }
            },
            HelperRole::Explorer | HelperRole::Inspector => question.to_owned(),
        };
        let limit = limit.min(self.limits.time_left(self.prompt_time()));
        let start = match self.prepared(helper, Said::Question(said), limit, 1) {
            Ok(start) => start,
            Err(why) => return not_sent(why),
        };
        let (run, asked_to_stop) = self.run_helper(helper, Some(call_id), start).await?;
        // Whether the helper read a stranger's text stands on the line that ends it.
        Ok((answer(ending_of(&run)), asked_to_stop))
    }

    /// What `helper` needs to start on what is `said` to it with `limit`, or why it can't, as a
    /// sentence. It is one of `at_once` helpers that run side by side. Nothing is written yet.
    pub(super) fn prepared(
        &self,
        helper: &Helper,
        said: Said,
        limit: Duration,
        at_once: u32,
    ) -> Result<Start, String> {
        let limits = self.limits_for(helper, limit, at_once);
        check_cost_cap(&helper.profile, &limits)
            .map_err(|error| format!("No helper was started: {error}."))?;
        let number = next_number(&self.log.lines);
        let sandbox = self
            .sandbox
            .as_ref()
            .map(|sandbox| sandbox.for_helper(number, helper.role, self.log.record.folder()))
            .transpose()
            .map_err(|error| {
                format!("No helper was started, since the proxy for its commands did not: {error}.")
            })?;
        Ok(Start {
            number,
            said,
            workspace_before: None,
            limits,
            sandbox,
        })
    }

    /// The caps on `helper` for one question. The cost is an equal share of what the session has
    /// left for each of the `at_once` helpers, so all of them together stay under its cap. Nobody
    /// waits for an advisor's model that can't be reached, since the session can go on without it.
    fn limits_for(&self, helper: &Helper, limit: Duration, at_once: u32) -> Limits {
        let spent = self.used().session_cost_usd;
        Limits {
            max_turns: helper.max_turns,
            max_seconds: limit.as_secs(),
            max_cost_usd: self
                .limits
                .max_cost_usd
                .map(|cap| (cap - spent.unwrap_or(cap)).max(0.0) / f64::from(at_once)),
            wait_for_model_minutes: match helper.role {
                HelperRole::Advisor => 0,
                HelperRole::Explorer | HelperRole::Inspector => self.limits.wait_for_model_minutes,
            },
        }
    }

    /// Runs `helper` until it ends. Returns what came of it, and whether it was asked to stop.
    pub(super) async fn run_helper(
        &mut self,
        helper: &Helper,
        call_id: Option<&str>,
        start: Start,
    ) -> Result<(HelperRun, bool), SessionError> {
        let mut running = RunningHelpers::default();
        self.begin_helper(helper, call_id, start, &mut running)
            .await?;
        let (_, run, asked_to_stop) = self.next_helper_end(&mut running).await?;
        Ok((run, asked_to_stop))
    }

    /// Starts `helper` for the call `call_id` and adds it to the ones that are `running`.
    pub(super) async fn begin_helper(
        &mut self,
        helper: &Helper,
        call_id: Option<&str>,
        start: Start,
        running: &mut RunningHelpers,
    ) -> Result<(), SessionError> {
        let number = start.number;
        // Before the helper has a folder, so no later process gives another one its number.
        self.write(Entry::HelperStarted {
            helper: number,
            role: helper.role,
            model: helper.profile.model.id.clone(),
            call_id: call_id.map(str::to_owned),
            record: helper_record(number),
            workspace_before: start.workspace_before.clone(),
        })
        .await?;
        let handle = self.start_helper(helper, start)?;
        let (hook_changes, hooks_changed) = mpsc::unbounded_channel();
        self.log.hook_changes.push(hook_changes);
        running.add(number, handle, hooks_changed, self.log.events.clone());
        Ok(())
    }

    /// Waits for the first of the `running` helpers to end and writes its line. A cancel stops all
    /// of them, and each still ends its record as any session does. A message that comes meanwhile
    /// is written at once. Returns the helper's number, what came of it, and whether they were asked
    /// to stop.
    pub(super) async fn next_helper_end(
        &mut self,
        running: &mut RunningHelpers,
    ) -> Result<(u32, HelperRun, bool), SessionError> {
        let (stop, stopped) = oneshot::channel::<()>();
        let ((number, run), asked_to_stop) = until_done(
            running.next_end(only_when_sent(stopped)),
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        self.log.hook_changes.retain(|helper| !helper.is_closed());
        let run = run?;
        let outcome = HelperOutcome::Ended {
            end: run.end.clone(),
        };
        let call_id = call_of_helper(&self.log.lines, number);
        self.tell_of_git(call_id.as_deref(), &run.lines).await?;
        self.write_helper_ended(number, outcome, reckoning(&run.lines))
            .await?;
        Ok((number, run, asked_to_stop))
    }

    /// Starts the helper's session, in a task of its own.
    // Not async. The future of a helper's session would otherwise hold one of its own kind.
    fn start_helper(&self, helper: &Helper, start: Start) -> Result<SessionHandle, SessionError> {
        let Start {
            number,
            said,
            workspace_before,
            limits,
            sandbox,
        } = start;
        let (tools, added_tools, checkpoints) = match &said {
            Said::Question(_) => {
                let has_a_shell = helper.role.runs_commands();
                let tools = has_a_shell.then(|| shell_alone(self.gate.sandbox));
                (
                    tools.unwrap_or_default(),
                    Vec::new(),
                    self.no_snapshots_of_its_own(),
                )
            }
            // It gets its tools once it has read the task.
            Said::Work(work) => (
                Vec::new(),
                vec![report_tool(Arc::clone(work))],
                self.checkpoints_of_inspector(workspace_before.is_some()),
            ),
        };
        let keeps_repository = matches!(said, Said::Work(_));
        let (mut parts, first_line) =
            self.helper_parts(helper, number, limits, sandbox, (tools, checkpoints))?;
        parts.added_tools = added_tools;
        parts.gate.keeps_repository_of = keeps_repository.then(|| self.workspace.clone());
        Ok(spawn(parts, move |mut session| async move {
            session.announce(first_line).await;
            let ended = match said {
                Said::Question(question) => session.run_prompt(1, question.into()).await,
                Said::Work(work) => session.inspect_and_put_back(&work).await,
            };
            session.close_jobs(ended).await
        }))
    }

    /// Creates the record of the helper number `number`, which is offered `tools` and takes
    /// `checkpoints`, and what its session is made from.
    fn helper_parts(
        &self,
        helper: &Helper,
        number: u32,
        limits: Limits,
        sandbox: Option<SessionSandbox>,
        (tools, checkpoints): (Vec<ToolSpec>, CheckpointSetup),
    ) -> Result<(Parts<C, SharedModel>, Line), SessionError> {
        let folder = self.log.record.folder();
        let gate = CallGate {
            when_asked: WhenAsked::Refuse,
            refuses_unreadable: self.gate_now().asks_about_unreadable(),
            grants: granted_terms(sandbox.as_ref()),
            ..self.gate.clone()
        };
        let manifest = Manifest {
            schema_version: SCHEMA_VERSION,
            session_id: number.to_string(),
            mode: Mode::Headless,
            halter: build_now(&self.log.lines),
            profile_sha256: helper.profile.sha256(),
            profile: helper.profile.clone(),
            prompt: helper_prompt(
                &helper.instructions,
                match helper.role {
                    // It runs no command that a sandbox could stop.
                    HelperRole::Advisor => SandboxSetting::Outside,
                    HelperRole::Explorer | HelperRole::Inspector => gate.sandbox,
                },
                &sandbox
                    .as_ref()
                    .map_or_default(SessionSandbox::prompt_facts),
            ),
            tools,
            limits,
            workspace: self.workspace.to_string_lossy().into_owned(),
            project_instructions: None,
            profile_defaults: None,
            boundary: helper_boundary(&self.log.lines, sandbox.as_ref()),
            checkpoints: Some(checkpoints.recorded()),
            extensions: None,
        };
        let (record, first_line) =
            Record::create(&folder.join(HELPERS_FOLDER), self.clock.now(), manifest)?;
        let parts = Parts {
            record,
            started: first_line.ts,
            lines: Vec::new(),
            allowed_hosts: None,
            id: format!("{}-helper-{number}", self.id),
            workspace: self.workspace.clone(),
            hidden_env: self.hidden_env.clone(),
            sandbox,
            gate,
            limits,
            clock: self.clock.clone(),
            model: helper.model.clone(),
            review: None,
            finish_check: false,
            reads_pictures: helper.profile.model.reads_pictures,
            offers_jobs: false,
            stays_open: false,
            person: PersonAt::Nowhere,
            checkpoints,
            started_by: Some(StartedBy {
                id: self.id.clone(),
                sessions_dir: self.log.record.sessions_dir().to_owned(),
            }),
            added_tools: Vec::new(),
            hooks: self.hooks_now(),
        };
        Ok((parts, first_line))
    }

    /// A helper takes no snapshots, since the session takes one before it and one after it. Where the
    /// session looks out for files that no snapshot holds, so does the helper, and it is refused
    /// what would delete them.
    fn no_snapshots_of_its_own(&self) -> CheckpointSetup {
        CheckpointSetup::Off(if self.checkpoints.asks_before_loss {
            CheckpointsOff::StoreFailed {
                problem: "a helper takes no snapshots of its own".to_owned(),
            }
        } else {
            CheckpointsOff::Flag
        })
    }

    /// Writes that each helper was cut off that ran when an earlier process was killed, with what
    /// it had used by its own record. None is started again.
    pub(super) async fn write_cut_off_helpers(&mut self) -> Result<(), SessionError> {
        for number in helpers_without_an_end(&self.log.lines) {
            let folder = self.log.record.folder().join(HELPERS_FOLDER);
            let reckoning = left_by(&folder, number);
            // One whose record can't be read has nothing to say.
            let lines = read_lines(&folder, &number.to_string()).unwrap_or_default();
            let call_id = call_of_helper(&self.log.lines, number);
            self.tell_of_git(call_id.as_deref(), &lines).await?;
            if was_running_a_call(&lines) {
                self.write_nobody_looked(call_id.as_deref()).await?;
            }
            self.write_helper_ended(number, HelperOutcome::CutOff, reckoning)
                .await?;
        }
        Ok(())
    }

    /// Writes again what `lines`, those of a helper that the call `call_id` asked, say about Git
    /// repositories. The user reads the session and not the helper's record.
    async fn tell_of_git(
        &mut self,
        call_id: Option<&str>,
        lines: &[Line],
    ) -> Result<(), SessionError> {
        for line in lines {
            if let Entry::GitChecked { findings, .. } = &line.entry {
                self.write(Entry::GitChecked {
                    call_id: call_id.map(str::to_owned),
                    findings: findings.clone(),
                })
                .await?;
            }
        }
        Ok(())
    }

    async fn write_helper_ended(
        &mut self,
        helper: u32,
        outcome: HelperOutcome,
        reckoning: Reckoning,
    ) -> Result<(), SessionError> {
        self.write(Entry::HelperEnded {
            helper,
            outcome,
            used: reckoning.used,
            outside_text: reckoning.outside_text,
            network: reckoning.network,
        })
        .await
    }
}

/// Tells the client how far a helper is.
struct Progress {
    /// The helper's number.
    helper: u32,
    events: Sender<Event>,
}

impl Progress {
    /// Tells of the model calls in `lines`, the helper's own record so far.
    fn tell(&self, lines: &[Line]) {
        let is_call = |line: &&Line| matches!(line.entry, Entry::TurnStarted { .. });
        let calls = u32::try_from(lines.iter().filter(is_call).count()).unwrap_or(u32::MAX);
        // A client that is behind misses this one, and the next one says more.
        let _ = self.events.try_send(Event::HelperProgress {
            helper: self.helper,
            calls,
        });
    }
}

/// Reads what a helper's session does until it has ended, and tells of its model calls by `progress`.
/// Once `stop` resolves, the session is told to end. Each change to the user's hooks that comes from
/// `hooks_changed` is one for the helper's session too.
async fn followed(
    mut handle: SessionHandle,
    stop: impl Future<Output = ()>,
    mut hooks_changed: UnboundedReceiver<Vec<SwitchedHook>>,
    progress: &Progress,
) -> Result<HelperRun, SessionError> {
    let mut lines = Vec::new();
    let mut stop = pin!(stop);
    let mut is_stopped = false;
    loop {
        tokio::select! {
            biased;
            () = &mut stop, if !is_stopped => {
                is_stopped = true;
                // It fails only once the session has ended by itself.
                let _ = handle.commands.send(Command::Close).await;
            }
            Some(hooks) = hooks_changed.recv() => {
                let change = SessionChange { hooks, ..SessionChange::default() };
                // It fails only once the session has ended by itself.
                let _ = handle.commands.send(Command::Change(change)).await;
            }
            event = handle.events.recv() => match event {
                Some(Event::Recorded(line)) => {
                    let is_call = matches!(line.entry, Entry::TurnStarted { .. });
                    lines.push(line);
                    if is_call {
                        progress.tell(&lines);
                    }
                }
                Some(_) => {}
                None => break,
            },
        }
    }
    let end = handle.finish().await?;
    Ok(HelperRun { end, lines })
}

/// What the call that asked a helper answers with, once the helper has ended as `run` says.
pub(super) fn ending_of(run: &HelperRun) -> CallEnding {
    let said = last_words(&run.lines.iter().collect::<Vec<_>>());
    let stopped = |why: &str| {
        let mut text = format!("The helper stopped before it was done: {why}.");
        if !said.is_empty() {
            text.push_str(" The last it wrote was:\n");
            text.push_str(&said);
        }
        CallEnding::Answered {
            text,
            is_error: true,
        }
    };
    match &run.end {
        EndReason::Completed => CallEnding::Answered {
            text: said,
            is_error: false,
        },
        // What a stopped helper found is not worth a turn: the user has ended the prompt.
        EndReason::Cancelled => CallEnding::NotSent {
            why: "The user stopped the helper.".to_owned(),
        },
        EndReason::TurnCap => stopped("it used all its turns"),
        EndReason::TimeCap => stopped("it ran out of time"),
        EndReason::CostCap => stopped("it has spent all it may"),
        EndReason::CostUnknown => stopped("its server did not say what a call cost"),
        EndReason::Refused => stopped("its model declined to answer"),
        EndReason::OutputLimit => stopped("its reply was cut off at the output limit"),
        EndReason::NoUsableReply => {
            stopped("its model gave an empty reply or wrote a tool call as text")
        }
        EndReason::ContextFull { .. } => stopped("its conversation outgrew the context window"),
        EndReason::CheckFailed | EndReason::CheckNotRun => stopped("its work was not accepted"),
        EndReason::ModelError { failure } => stopped(&format!("its model call failed: {failure}")),
    }
}

/// An answer that ended as `ending`, and says nothing more.
pub(super) fn answer(ending: CallEnding) -> ToolAnswer {
    ToolAnswer {
        ending,
        files: Vec::new(),
        outside_text: false,
        addresses: Vec::new(),
        network: None,
    }
}

/// What a helper's own record adds up to.
fn reckoning(lines: &[Line]) -> Reckoning {
    let mut network: Option<Box<NetworkUse>> = None;
    for line in lines {
        if let Entry::ToolCallFinished {
            network: Some(used),
            ..
        } = &line.entry
        {
            network.get_or_insert_default().add(NetworkUse::clone(used));
        }
    }
    Reckoning {
        used: session_totals(lines),
        outside_text: has_outside_text(lines),
        network,
    }
}

/// The same for a helper that was cut off, from what it left in `folder`. A helper that never got to
/// its first line did nothing. What another one did whose record can't be read is not known, so it
/// counts as having read outside text and as one call whose cost nobody told, so that a cap
/// on the cost holds.
fn left_by(folder: &Path, number: u32) -> Reckoning {
    match read_lines(folder, &number.to_string()) {
        Ok(lines) => reckoning(&lines),
        Err(RecordError::NotFound { .. } | RecordError::NotStarted { .. }) => reckoning(&[]),
        Err(_) => Reckoning {
            used: Totals {
                turns: 1,
                usage: Usage::default(),
                cost_usd: None,
            },
            outside_text: true,
            network: None,
        },
    }
}

/// Whether the record `lines` of a helper ends during one of its calls.
fn was_running_a_call(lines: &[Line]) -> bool {
    let last = lines.iter().rev().find_map(|line| match line.entry {
        Entry::ToolCallStarted { .. } => Some(true),
        Entry::ToolCallFinished { .. } => Some(false),
        _ => None,
    });
    last == Some(true)
}

/// The call that asked the helper number `number`, if one did.
fn call_of_helper(lines: &[Line], number: u32) -> Option<String> {
    lines.iter().find_map(|line| match &line.entry {
        Entry::HelperStarted {
            helper, call_id, ..
        } if *helper == number => call_id.clone(),
        _ => None,
    })
}

/// The number for the session's next helper. A rewind gives none back.
fn next_number(lines: &[Line]) -> u32 {
    let numbers = lines.iter().filter_map(|line| match line.entry {
        Entry::HelperStarted { helper, .. } => Some(helper),
        _ => None,
    });
    numbers.max().unwrap_or(0) + 1
}

/// The helpers in `lines` that started and have no line that ends them, in the order of the record.
fn helpers_without_an_end(lines: &[Line]) -> Vec<u32> {
    let mut running = Vec::new();
    for line in lines {
        match line.entry {
            Entry::HelperStarted { helper, .. } => running.push(helper),
            Entry::HelperEnded { helper, .. } => running.retain(|started| *started != helper),
            _ => {}
        }
    }
    running
}

/// The build that runs the session of `lines` now.
fn build_now(lines: &[Line]) -> BuildInfo {
    let build = lines.iter().rev().find_map(|line| match &line.entry {
        Entry::SessionResumed { halter, .. } => Some(BuildInfo::clone(halter)),
        Entry::SessionStarted(manifest) => Some(manifest.halter.clone()),
        _ => None,
    });
    build.expect("line 0 names the build")
}

/// The boundary of the session of `lines` as it holds for a helper in `sandbox`.
fn helper_boundary(lines: &[Line], sandbox: Option<&SessionSandbox>) -> Option<Boundary> {
    let first = lines.first().and_then(|line| match &line.entry {
        Entry::SessionStarted(manifest) => manifest.boundary.as_ref(),
        _ => None,
    });
    let resumed = lines.iter().rev().find_map(|line| match &line.entry {
        Entry::SessionResumed { boundary, .. } => Some(boundary.as_deref()),
        _ => None,
    });
    // A resume names its boundary only when that is not line 0's.
    let mut boundary = resumed.flatten().or(first)?.clone();
    boundary.when_asked = Some(WhenAsked::Refuse);
    boundary.reviewer = None;
    if let Some(sandbox) = sandbox {
        sandbox.describe(&mut boundary);
    }
    Some(boundary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up_lines() -> Vec<Line> {
        include_str!("../../tests/fixtures/helper_record.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("the made-up record is valid"))
            .collect()
    }

    #[test]
    fn a_helper_belongs_to_the_call_that_asked_it() {
        let lines = made_up_lines();
        assert_eq!(call_of_helper(&lines, 1).as_deref(), Some("call_1"));
        assert_eq!(call_of_helper(&lines, 4).as_deref(), Some("call_4"));
        assert_eq!(call_of_helper(&lines, 2), None);
    }

    #[test]
    fn a_record_that_ends_during_a_call_is_told_from_one_that_ends_between_two() {
        let lines = made_up_lines();
        let is_running = |type_of_last: fn(&Entry) -> bool| {
            let last = lines.iter().rposition(|line| type_of_last(&line.entry));
            was_running_a_call(&lines[..=last.expect("the record holds one")])
        };
        assert!(is_running(|entry| matches!(
            entry,
            Entry::ToolCallStarted { .. }
        )));
        assert!(is_running(|entry| matches!(
            entry,
            Entry::SessionResumed { .. }
        )));
        assert!(!is_running(|entry| matches!(
            entry,
            Entry::ToolCallFinished { .. }
        )));
        assert!(!was_running_a_call(&lines[..4]));
    }
}
