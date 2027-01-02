//! Resuming a session: reading its record to find where it stopped, and carrying it on.

use std::fs;
use std::future::ready;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;

use crate::active_path::active_path;
use crate::added_tool::AddedTool;
use crate::approval::{DecidedBy, Decision, Question, need_a_certain_person};
use crate::boundary::Boundary;
use crate::call_gate::findings_text;
use crate::changed_profile::{ChangedProfile, key_variables};
use crate::clock::Clock;
use crate::compaction::can_shorten;
use crate::event::{EndReason, Entry, FIRST_VERSION_WITH_CHECKPOINTS, Line, SessionChange};
use crate::explorer::EXPLORE;
use crate::extensions::{HookTime, OfferedServer, OfferedSkill, OfferedTool};
use crate::first_key_use::{KeyUse, uses_of};
use crate::gate_environment::GateEnvironment;
use crate::grant::Mask;
use crate::hook::Hook;
use crate::job_input::JOB;
use crate::limits::Limits;
use crate::manifest::{BuildInfo, Manifest, Mode, check_cost_cap};
use crate::model::{DeltaSink, ModelClient, ModelFailure, ModelReply, ModelRequest};
use crate::more_tools::{MoreTools, manifest_now, system_prompt_now};
use crate::person_at::PersonAt;
use crate::policy::Policy;
use crate::prompt::{ADDED_TOOLS_TEXT, EXPLORE_TEXT};
use crate::receipt::{Receipt, RewindKind};
use crate::record::{Record, Reopened};
use crate::reply_reminder::{Unusable, end_at_last_reply, had_its_reminders, is_told};
use crate::retry::retry_wait;
use crate::reviewer::Reviewer;
use crate::rewind::{RewindRefused, RewindTo, RewoundSession, check_target};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sandbox_setting::SandboxSetting;
use crate::session::{
    Asked, OpenSessionHandle, Parts, Review, SessionError, SessionHandle, Shown, StartingCall,
    added_tools_in, answering_reviewer, boundary_with_sandbox, checks_finish, end_after,
    hidden_keys, hooks_in, os_sandbox, recorded_allowed_hosts, review_setup, session_and_client,
    session_gate, spawn, spawn_open, workspace_folder,
};
use crate::session_boundary::session_boundary;
use crate::session_checkpoints::CheckpointSetup;
use crate::sha256::sha256_hex;
use crate::tool::edit::{EditInput, plan_edit, temporary_path};
use crate::tool_call::{Call, calls};
use crate::when_asked::WhenAsked;

/// A stopped session, its record open and locked, ready to resume.
#[derive(Debug)]
pub struct StoppedSession {
    reopened: Reopened,
    manifest: Manifest,
}

/// What a resume needs besides the stopped session, its prompt and its model.
#[derive(Debug, Clone)]
pub struct ResumeSetup<C> {
    /// The caps for this process. They replace the ones the session ran under before.
    pub limits: Limits,
    /// The build that takes the session over.
    pub halter: BuildInfo,
    /// The clock every line is stamped with and every wait is measured by.
    pub clock: C,
    /// The policy read again for the session's workspace. The `session_resumed` line records
    /// the boundary it makes when that differs from line 0's. The sandbox stays line 0's,
    /// whatever the policy now sets.
    pub policy: Policy,
    /// Who answers a call that needs a decision from here on. The `session_resumed` line
    /// records it with the boundary when it differs from line 0's.
    pub when_asked: WhenAsked,
    /// Whether a command that Halter can't read is refused, like any other question, when `when_asked` refuses.
    /// It runs otherwise.
    pub refuses_unreadable: bool,
    /// The names of the variables in this process's environment, for the same comparison.
    pub environment_names: Vec<String>,
    /// The values in Halter's environment of the variables the gate reads. In the `os`
    /// setting the gate reads only those the sandbox passes on to commands.
    pub gate_environment: GateEnvironment,
    /// The sandbox that runs the commands when line 0 records the `os` setting, already
    /// checked. The `outside` setting leaves it unused.
    pub os_sandbox: Option<SessionSandbox>,
    /// Whether this process takes checkpoints of the workspace, which the `session_resumed` line
    /// records. The record of a session that an older Halter started has no place for them, so
    /// it says nothing of them there and takes none.
    pub checkpoints: CheckpointSetup,
    /// The tools beyond the shell and the edit tool that this process has. A call to one that line
    /// 0 offers and this leaves out is refused. The `outside` setting leaves them unused.
    pub added_tools: Vec<AddedTool>,
    /// The skills of line 0 that commands can still read, when some were taken from them.
    /// The `session_resumed` line records it.
    pub skills: Option<Vec<OfferedSkill>>,
    /// The hooks this process runs, in order. The `outside` setting leaves them unused.
    pub hooks: Vec<Hook>,
    /// Where a person answers in the session that `reopen` opens. The others have nobody.
    pub person: PersonAt,
    /// The person's answer to the question the record waits on, if one was given. Only `resume`
    /// uses it.
    pub decision: Option<ResumeDecision>,
    /// The command that tells good work from bad from here on, if the user named one now. The
    /// session keeps the one it has without it. Only `resume` uses it.
    pub check: Option<String>,
}

/// A person's answer, given to a resume, to the question a waiting session stopped on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeDecision {
    /// The call the question is about. It must be the call the record waits on.
    pub call_id: String,
    /// Run it once, or don't run it.
    pub decision: Decision,
}

impl StoppedSession {
    /// Opens a session's record and takes its lock, cutting off a torn last line.
    ///
    /// Fails when the session does not exist, another process holds it, or its record is
    /// damaged or in another format.
    pub fn open(sessions_dir: &Path, session_id: &str) -> Result<StoppedSession, SessionError> {
        let reopened = Record::open(sessions_dir, session_id)?;
        let manifest = manifest_now(&reopened.lines).ok_or_else(no_manifest)?;
        Ok(StoppedSession { reopened, manifest })
    }

    /// Gives the session `more` tools, which the model is offered from its next request on. It is
    /// one line of the record, on disk when this returns. The request then starts another way than
    /// the last one, so the provider's cache misses once.
    ///
    /// The caller gives none that the session has already. What runs them comes with the setup that
    /// opens the session again.
    pub fn offer(&mut self, more: MoreTools, now: Timestamp) -> Result<(), SessionError> {
        let prompt = system_prompt_now(&self.manifest, self.lines());
        let mut end = String::new();
        if !prompt.contains(ADDED_TOOLS_TEXT) {
            end.push_str(ADDED_TOOLS_TEXT);
        }
        if more.specs.iter().any(|spec| spec.name == EXPLORE) {
            end.push_str(EXPLORE_TEXT);
        }
        let prompt_end = (!end.is_empty()).then_some(end);
        self.manifest.add(&more);
        let change = SessionChange {
            more_tools: Some(Box::new(MoreTools { prompt_end, ..more })),
            ..SessionChange::default()
        };
        self.write_change(change, now)
    }

    /// Makes the session go by the profile of `change` from its next request on, in place of the
    /// one before. It is one line of the record, on disk when this returns.
    ///
    /// A change to another model gets limits that fit that one's window, since they may have been
    /// written for the one before. The manifest has them afterwards.
    ///
    /// The model and the sandbox that open the session again are built from the manifest and the
    /// lines as they are after this. A prompt that was cut off keeps its model, and a record from
    /// before checkpoints has no such line, so with either this fails and changes nothing.
    pub fn change_profile(
        &mut self,
        change: &ChangedProfile,
        now: Timestamp,
    ) -> Result<(), SessionError> {
        if cut_off_step(self.lines())?.is_some() {
            let prompt = last_prompt_number(self.lines());
            return Err(SessionError::PromptUnfinished { prompt });
        }
        let change = change.applied_over(&self.manifest.profile);
        let written = SessionChange {
            profile: Some(Box::new(change.clone())),
            ..SessionChange::default()
        };
        self.write_change(written, now)?;
        self.manifest.take_profile(&change);
        Ok(())
    }

    fn write_change(&mut self, change: SessionChange, now: Timestamp) -> Result<(), SessionError> {
        let entry = Entry::SessionChanged(Box::new(change));
        let line = self.reopened.record.append(now, entry)?;
        self.reopened.lines.push(line);
        Ok(())
    }

    /// The session's run manifest, whose profile names the model to resume with. Its tools and its
    /// extensions are those of line 0 with what the session was given since.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Every complete line of the session's record, from line 0 on.
    pub fn lines(&self) -> &[Line] {
        &self.reopened.lines
    }
}

/// Resumes a stopped session in a task of its own, with the model its manifest names.
///
/// A caller can rely on this:
/// - With a prompt, the last prompt must have ended, and the prompt starts as the next one.
///   Without one, the last prompt must be unfinished, and it is carried on. Anything else is
///   an `Err`, and the only line written then is a `session_resumed` that keeps the count of
///   torn bytes `StoppedSession::open` cut, when it cut any.
/// - The first line written is `session_resumed`. Each background job that was running when the
///   harness stopped gets a line that says it was cut off, and none is started again. A process
///   of such a job can still be ending for up to 3 seconds after this function was called.
/// - Then a call that was running when the harness stopped gets its result line before anything
///   else happens: a shell command gets `unknown` with a list of what changed on disk since it
///   started, and an edit is made,
///   reported as made, or reported `unknown`, by the file's hash. When a snapshot was taken
///   before the call and this process takes them too, the line comes no sooner than 3 seconds
///   after this function was called and holds a snapshot from then, marked as closed late. Calls
///   of the same reply that never started then run.
/// - The prompt keeps the turns it used, its turn numbers carry on, and its time starts again.
/// - Everything `session::start` promises about events and tool calls holds here too.
///
/// # Panics
///
/// When called outside a Tokio runtime, as `tokio::spawn` does.
pub fn resume<C, M>(
    stopped: StoppedSession,
    mut setup: ResumeSetup<C>,
    prompt: Option<String>,
    model: M,
    reviewer: Option<Reviewer<M>>,
) -> Result<SessionHandle, SessionError>
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
{
    let decision = setup.decision.take();
    let check = setup.check.take();
    let step = next_step(stopped.lines(), prompt).and_then(|mut step| {
        answer_open_question(&mut step, decision, setup.when_asked)?;
        let in_doubt = call_in_doubt(&step);
        Ok((step, in_doubt))
    });
    let (parts, resumed, step) = take_over(stopped, setup, step, model, reviewer)?;
    Ok(spawn(parts, move |mut session| async move {
        let ended = session.resume(resumed, step, check).await;
        session.close_jobs(ended).await
    }))
}

/// Opens a stopped session again in a task of its own, so that it stays open for more prompts,
/// with the model its manifest names.
///
/// A caller can rely on this:
/// - The first line written is `session_resumed`, and the lines about background jobs that were
///   cut off follow as for `resume`. Nothing of the session's earlier prompts is sent as an event:
///   `StoppedSession::lines` has it.
/// - When the last prompt was cut off, nothing more happens until the client says what to do
///   with it. `CarryOn` does what `resume` with no prompt does, and a `Message` does the same
///   with one more message for the model. When only the prompt's last line was missing, that
///   line is written and a message starts the next prompt. `Cancel` ends the prompt as
///   cancelled and runs nothing more of it. `Close`, or every sender of commands going away,
///   leaves it cut off.
/// - A question about a command or a tool call that was open when the session stopped is
///   answered by the setting as it is when the prompt is carried on, after what the person
///   switched before that. Under `ask` they answer it with a `Decide` sent any time after. The
///   setup's `decision` is not used, since the person is there to give one. One that only a
///   certain person can answer, about the web search or an address, is refused when the setup's
///   `person` is not certain. A question about hosts is closed without an answer along with its
///   command, and asked again when a later command reaches those hosts.
/// - From then on the session is one that `session::open` started: the prompts keep counting
///   from the record's last, and the hosts the person allowed, the reviewer's denials and the
///   totals are the record's.
/// - Anything wrong with the setup or the record is an `Err`, and the only line written then is
///   a `session_resumed` that keeps the count of torn bytes `StoppedSession::open` cut, when it
///   cut any.
///
/// # Panics
///
/// When called outside a Tokio runtime, as `tokio::spawn` does.
pub fn reopen<C, M>(
    stopped: StoppedSession,
    setup: ResumeSetup<C>,
    model: M,
    reviewer: Option<Reviewer<M>>,
) -> Result<OpenSessionHandle, SessionError>
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
{
    let cut_off = cut_off_step(stopped.lines()).and_then(|mut step| {
        if let Some(step) = &mut step {
            if needs_a_person(step)
                && !setup.person.is_certain()
                && setup.when_asked != WhenAsked::Bypass
            {
                // An editor that may say yes by itself gets no question it could not have been asked.
                answer_open_question(step, None, WhenAsked::Refuse)?;
            } else if setup.when_asked == WhenAsked::Wait {
                answer_open_question(step, None, WhenAsked::Wait)?;
            }
        }
        let in_doubt = step.as_ref().and_then(call_in_doubt);
        Ok((step, in_doubt))
    });
    let person = setup.person.clone();
    let (mut parts, resumed, cut_off) = take_over(stopped, setup, cut_off, model, reviewer)?;
    parts.finish_check = false;
    parts.person = person;
    parts.stays_open = true;
    Ok(spawn_open(parts, move |mut session| async move {
        let ended = session.reopen(resumed, cut_off).await;
        session.close_jobs(ended).await
    }))
}

/// Takes a stopped session back to an earlier line and leaves it stopped. Returns the `rewound`
/// line, or why the rewind can't be done.
///
/// A caller can rely on this:
/// - When `to` names no line to go back to, nothing is written but a `session_resumed` that keeps
///   the count of torn bytes `StoppedSession::open` cut, when it cut any.
/// - Otherwise the first line written is `session_resumed`, and the lines about background jobs
///   that were cut off follow as for `resume`. A rewind that was cut off is finished then, and a
///   prompt that was cut off ends as cancelled, with nothing more of it run.
///   A rewind refused after that, as when no snapshot can be taken, touches no file.
/// - A rewind that is itself cut off, as when the future is dropped, is finished by the next
///   process that carries the session on.
/// - No model is called. The setup's `decision` is not used.
///
/// # Panics
///
/// When called outside a Tokio runtime.
pub async fn rewind<C>(
    stopped: StoppedSession,
    setup: ResumeSetup<C>,
    to: RewindTo,
) -> Result<Result<Line, RewindRefused>, SessionError>
where
    C: Clock + Clone + 'static,
{
    let mut stopped = stopped;
    if let Err(why) = check_target(stopped.lines(), to) {
        keep_cut_count(&mut stopped.reopened, &setup)?;
        return Ok(Err(why));
    }
    let planned = cut_off_step(stopped.lines()).map(|step| {
        let in_doubt = step.as_ref().and_then(call_in_doubt);
        (step, in_doubt)
    });
    let (parts, resumed, cut_off) = take_over(stopped, setup, planned, NoModel, None)?;
    // Nobody listens and nobody asks for anything.
    let (mut session, _, _) = session_and_client(parts);
    session.resume_to_rewind(resumed, cut_off, to).await
}

/// What the rewind `to` would do to the session whose whole record is `lines`: the receipt it
/// leaves when every path goes as planned, or why it can't be done.
///
/// It writes no line and changes no file. It takes one snapshot of the workspace, for which the
/// caller holds the session's lock. A credential granted to the commands of `sandbox` is hidden
/// in the receipt's names.
pub async fn preview_rewind(
    lines: &[Line],
    sessions_dir: &Path,
    checkpoints: &CheckpointSetup,
    sandbox: Option<&SessionSandbox>,
    to: RewindTo,
    clock: &impl Clock,
) -> Result<Result<Receipt, RewindRefused>, SessionError> {
    let Some(Entry::SessionStarted(manifest)) = lines.first().map(|line| &line.entry) else {
        return Err(no_manifest());
    };
    let workspace = workspace_folder(Path::new(&manifest.workspace))?;
    let mask = sandbox.map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    let session = RewoundSession {
        lines,
        id: &manifest.session_id,
        sessions_dir,
        workspace: &workspace,
        jobs: checkpoints.jobs(),
        mask: &mask,
    };
    if let Err(why) = check_target(lines, to) {
        return Ok(Err(why));
    }
    let taken = match to.kind {
        RewindKind::Conversation => None,
        RewindKind::FilesAndConversation | RewindKind::Files => {
            checkpoints.take_one(&manifest.session_id, clock).await
        }
    };
    let files = session.prepare(to, taken.as_ref(), clock).await;
    Ok(files.map(|files| session.preview(to, files)))
}

/// The model of a process that only rewinds, which calls none. A call would fail.
struct NoModel;

impl ModelClient for NoModel {
    fn call(
        &self,
        _: &ModelRequest,
        _: &DeltaSink,
    ) -> impl Future<Output = Result<ModelReply, ModelFailure>> + Send {
        ready(Err(ModelFailure::ConnectionLost))
    }
}

/// The step that carries on a prompt that was cut off, or none when no prompt was.
fn cut_off_step(lines: &[Line]) -> Result<Option<Step>, SessionError> {
    match next_step(lines, None) {
        Ok(step) => Ok(Some(step)),
        Err(SessionError::NoPrompt | SessionError::NothingToResume { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The error for a record that does not begin with the run manifest.
fn no_manifest() -> SessionError {
    SessionError::RecordDoesNotFit {
        problem: "line 0 is not the run manifest".to_owned(),
    }
}

/// The id of the call that was running when the harness stopped, if one was.
fn call_in_doubt(step: &Step) -> Option<String> {
    match step {
        Step::CloseCalls { in_doubt, .. } => {
            in_doubt.as_ref().map(|in_doubt| in_doubt.call.id.clone())
        }
        Step::NewPrompt { .. } | Step::EndPrompt { .. } | Step::CallModel { .. } => None,
    }
}

/// Makes a stopped session ready to run in this process: checks the setup against its record,
/// and gives the parts of its task, set as for a session with nobody at the terminal, the
/// `session_resumed` line to write first, and what was `planned` for it to do.
///
/// `planned` comes with the id of the call in doubt, if there is one. When it, or anything in
/// the setup, is an error, the count of torn bytes is kept as `keep_cut_count` says.
fn take_over<C: Clock, M, T>(
    stopped: StoppedSession,
    mut setup: ResumeSetup<C>,
    planned: Result<(T, Option<String>), SessionError>,
    model: M,
    reviewer: Option<Reviewer<M>>,
) -> Result<(Parts<C, M>, Entry, T), SessionError> {
    let StoppedSession {
        mut reopened,
        manifest,
    } = stopped;
    let given_sandbox = setup.os_sandbox.take();
    let checked = planned.and_then(|(planned, in_doubt)| {
        check_cost_cap(&manifest.profile, &setup.limits)?;
        let workspace = workspace_folder(Path::new(&manifest.workspace))?;
        let setting = manifest
            .boundary
            .as_ref()
            .map_or(SandboxSetting::Outside, |boundary| boundary.sandbox);
        let sandbox = os_sandbox(setting, given_sandbox)?;
        let review = review_setup(
            setup.when_asked,
            setting,
            &setup.policy,
            sandbox.as_ref().map(SessionSandbox::public_hosts),
            reviewer,
        )?;
        Ok((planned, in_doubt, workspace, setting, sandbox, review))
    });
    let (planned, in_doubt, workspace, setting, sandbox, review) = match checked {
        Ok(checked) => checked,
        Err(refused) => {
            keep_cut_count(&mut reopened, &setup)?;
            return Err(refused);
        }
    };
    let added_tools = added_tools_in(setting, std::mem::take(&mut setup.added_tools));
    let keys = key_variables(&reopened.lines);
    let hidden_env = hidden_keys(keys, review.as_ref(), &added_tools);
    let sandbox = sandbox.map(|sandbox| sandbox.holding_back(&hidden_env));
    let boundary = changed_boundary(
        &manifest,
        &setup,
        &hidden_env,
        sandbox.as_ref(),
        review.as_ref(),
    );
    let mut gate = session_gate(
        (setting, setup.when_asked),
        &setup.policy,
        &workspace,
        std::mem::take(&mut setup.gate_environment),
        sandbox.as_ref(),
    );
    gate.refuses_unreadable = setup.refuses_unreadable;
    let checkpoints = setup.checkpoints.for_a_record_of(manifest.schema_version);
    let recorded_checkpoints =
        (manifest.schema_version >= FIRST_VERSION_WITH_CHECKPOINTS).then(|| checkpoints.recorded());
    let resumed = Entry::SessionResumed {
        halter: Box::new(setup.halter),
        bytes_cut: reopened.bytes_cut,
        calls_in_doubt: in_doubt.into_iter().collect(),
        limits: setup.limits,
        boundary,
        checkpoints: recorded_checkpoints,
        servers: changed_servers(&manifest, &added_tools),
        skills: setup.skills,
    };
    let started = reopened
        .lines
        .first()
        .map_or(Timestamp::UNIX_EPOCH, |line| line.ts);
    let allowed_hosts = Some(recorded_allowed_hosts(&reopened.lines, setup.when_asked));
    let parts = Parts {
        started,
        checkpoints,
        record: reopened.record,
        lines: reopened.lines,
        id: manifest.session_id,
        workspace,
        hidden_env,
        sandbox,
        gate,
        limits: setup.limits,
        clock: setup.clock,
        model,
        review,
        // `halter resume` runs headless, whatever mode line 0 names.
        finish_check: checks_finish(&manifest.profile),
        reads_pictures: manifest.profile.model.reads_pictures,
        offers_jobs: manifest.tools.iter().any(|tool| tool.name == JOB),
        stays_open: false,
        person: PersonAt::Nowhere,
        added_tools,
        hooks: hooks_in(setting, setup.hooks),
        allowed_hosts,
        started_by: None,
    };
    Ok((parts, resumed, planned))
}

/// The MCP servers that the model is offered as far as `added_tools` can still use them, with the
/// user's words as they are now, or none when nothing about them changed. A server that is used has
/// the pin of `offered`, since one with another pin is left out.
fn changed_servers(offered: &Manifest, added_tools: &[AddedTool]) -> Option<Vec<OfferedServer>> {
    let at_start = &offered.extensions.as_ref()?.servers;
    let now: Vec<OfferedServer> = at_start
        .iter()
        .filter_map(|server| {
            let tools: Vec<OfferedTool> = server
                .tools
                .iter()
                .filter_map(|tool| {
                    let added = added_tools
                        .iter()
                        .find(|added| added.spec.name == tool.name)?;
                    Some(OfferedTool {
                        word: added.word,
                        ..tool.clone()
                    })
                })
                .collect();
            (!tools.is_empty()).then(|| OfferedServer {
                tools,
                ..server.clone()
            })
        })
        .collect();
    (now != *at_start).then_some(now)
}

/// Whether the question that `step` waits on is one that only a person can answer.
fn needs_a_person(step: &Step) -> bool {
    let Step::CloseCalls { not_started, .. } = step else {
        return false;
    };
    not_started.iter().any(|starting| match &starting.asked {
        Asked::Open { findings, .. } => need_a_certain_person(findings),
        Asked::Nothing
        | Asked::Allowed(_)
        | Asked::Refused { .. }
        | Asked::AnsweredOnResume { .. } => false,
    })
}

/// Answers the question the record waits on with `given`, or else with the `refuse`, `allow` or
/// `bypass` setting. Under `review` the question stays open for the reviewer. Fails with
/// `WaitingForDecision` when a question is open and nothing answers it, and with
/// `DecisionDoesNotFit` when `given` names another call or no question is open.
pub(crate) fn answer_open_question(
    step: &mut Step,
    given: Option<ResumeDecision>,
    when_asked: WhenAsked,
) -> Result<(), SessionError> {
    let not_started = match step {
        Step::CloseCalls { not_started, .. } => not_started.as_mut_slice(),
        Step::NewPrompt { .. } | Step::EndPrompt { .. } | Step::CallModel { .. } => &mut [],
    };
    let open = not_started
        .iter_mut()
        .find_map(|StartingCall { call, asked }| match asked {
            Asked::Open {
                findings,
                script_files,
                asked_at,
                about_keys,
                ..
            } => Some((
                call.id.clone(),
                (findings.clone(), script_files.clone(), *about_keys),
                *asked_at,
                asked,
            )),
            Asked::Nothing
            | Asked::Allowed(_)
            | Asked::Refused { .. }
            | Asked::AnsweredOnResume { .. } => None,
        });
    match (open, given) {
        (None, None) => Ok(()),
        (None, Some(given)) => Err(SessionError::DecisionDoesNotFit {
            problem: format!(
                "no question waits for a decision, so call {} can't be answered",
                given.call_id
            ),
        }),
        (Some((call_id, (findings, script_files, about_keys), asked_at, asked)), None) => {
            let decided = match when_asked {
                WhenAsked::Refuse => (Decision::Refused, DecidedBy::RefuseSetting),
                WhenAsked::Allow => (Decision::Allowed, DecidedBy::AllowSetting),
                WhenAsked::Bypass => (Decision::Allowed, DecidedBy::BypassSetting),
                // The call is put to the reviewer when it runs, unless it already answered.
                WhenAsked::Review => return Ok(()),
                WhenAsked::Ask | WhenAsked::Wait => {
                    return Err(SessionError::WaitingForDecision {
                        call_id,
                        finding: findings_text(&findings),
                    });
                }
            };
            *asked = Asked::AnsweredOnResume {
                findings,
                script_files,
                asked_at,
                about_keys,
                decided,
            };
            Ok(())
        }
        (Some((call_id, _, _, _)), Some(given)) if given.call_id != call_id => {
            Err(SessionError::DecisionDoesNotFit {
                problem: format!(
                    "the question waits on call {call_id}, not {}",
                    given.call_id
                ),
            })
        }
        (Some((_, (findings, script_files, about_keys), asked_at, asked)), Some(given)) => {
            *asked = Asked::AnsweredOnResume {
                findings,
                script_files,
                asked_at,
                about_keys,
                decided: (given.decision, DecidedBy::ResumeFlag),
            };
            Ok(())
        }
    }
}

/// The boundary this process runs the session under, when line 0 records one and this one
/// differs from it. The sandbox setting stays line 0's, so only the policy and the environment
/// can change.
fn changed_boundary<C, M>(
    manifest: &Manifest,
    setup: &ResumeSetup<C>,
    hidden_env: &[String],
    sandbox: Option<&SessionSandbox>,
    review: Option<&Review<M>>,
) -> Option<Box<Boundary>> {
    let first = manifest.boundary.as_ref()?;
    let mut now = boundary_with_sandbox(
        session_boundary(
            first.sandbox,
            setup.when_asked,
            &setup.policy,
            hidden_env,
            &setup.environment_names,
        ),
        sandbox,
    );
    // The search runs when a session starts, so a resume keeps what it found.
    now.credential_files.clone_from(&first.credential_files);
    now.reviewer = answering_reviewer(setup.when_asked, review, &manifest.profile);
    (now != *first).then(|| Box::new(now))
}

/// Writes a `session_resumed` line for a refused resume that cut a torn last line off the
/// record, so the record still says how many bytes were cut.
fn keep_cut_count<C: Clock>(
    reopened: &mut Reopened,
    setup: &ResumeSetup<C>,
) -> Result<(), SessionError> {
    if reopened.bytes_cut > 0 {
        let entry = Entry::SessionResumed {
            halter: Box::new(setup.halter.clone()),
            bytes_cut: reopened.bytes_cut,
            calls_in_doubt: Vec::new(),
            limits: setup.limits,
            boundary: None,
            checkpoints: None,
            servers: None,
            skills: None,
        };
        reopened.record.append(setup.clock.now(), entry)?;
    }
    Ok(())
}

/// What a resume does next, worked out from the record's last lines.
#[derive(Debug)]
pub(crate) enum Step {
    /// The last prompt ended, so the new one starts with this number.
    NewPrompt { number: u32, text: String },
    /// The prompt's last step was written, but not its `prompt_ended` line.
    EndPrompt { prompt: u32, end: EndReason },
    /// A turn's model call has no reply, so it is made again.
    CallModel { prompt: u32, turn: u32 },
    /// A complete reply's calls are not all closed. The one in doubt, if any, is closed first,
    /// then the ones that never started run, then the next turn starts.
    CloseCalls {
        prompt: u32,
        turn: u32,
        in_doubt: Option<Box<InDoubt>>,
        not_started: Vec<StartingCall>,
    },
}

/// A call whose intent line was written and whose result line was not.
#[derive(Debug)]
pub(crate) struct InDoubt {
    pub(crate) call: Call,
    /// The file's hash before the edit, from the intent line.
    pub(crate) before_sha256: Option<String>,
    /// The file's hash after the edit, from the intent line. None for a shell command.
    pub(crate) after_sha256: Option<String>,
    /// When the question about the hosts or a folder it wanted was asked, if that question is still open.
    pub(crate) asked_after_at: Option<Timestamp>,
    /// When its intent line was written.
    pub(crate) started: Timestamp,
    /// The snapshot taken just before it, if one was.
    pub(crate) workspace_before: Option<String>,
    /// Whether nothing it ran could change the workspace, from the intent line.
    pub(crate) cannot_write_workspace: bool,
    /// Whether a hook that runs after it has ended, so the call itself had ended too.
    pub(crate) hook_after_ended: bool,
}

/// Works out the next step from a record's lines and the prompt given, if any.
///
/// The record must hold line 0. A prompt is taken only once the last prompt has ended, and a
/// resume with no prompt needs an unfinished prompt to carry on. The last prompt is the last on
/// the active path, and a new one gets a number no prompt of the record has had.
///
/// An inspection has no next step. Its prompt is the user's own words to another agent, so a model
/// that got it would do the work again.
pub(crate) fn next_step(lines: &[Line], prompt: Option<String>) -> Result<Step, SessionError> {
    if is_inspection(lines) {
        return Err(SessionError::WasInspection);
    }
    let message_unseen = message_unseen(lines);
    let record = lines;
    let new_number = last_prompt_number(lines) + 1;
    let hook_after_ended = hook_ended_after_last_call(lines);
    // A process that took over and stopped again leaves only its `session_resumed` line, which
    // changes nothing about where the session is. A user's message can sit anywhere in a
    // prompt, even between a call and its result, and moves the loop on only where a prompt
    // would end, so it is set aside here. So is a clear: it changes what the next request
    // holds, not which step comes next. A failed snapshot leaves the step it was taken for as
    // it is, and a rewind sits between two prompts. A hook's line says nothing about whether its
    // call ran: the call's own lines do. A setting can change at any time, and no step depends
    // on it.
    let lines: Vec<Line> = active_path(lines)
        .into_iter()
        .filter(|line| {
            !matches!(
                line.entry,
                Entry::SessionResumed { .. }
                    | Entry::UserMessage { .. }
                    | Entry::GuardMessage { .. }
                    | Entry::ContextCleared { .. }
                    | Entry::PicturesCleared { .. }
                    | Entry::PicturesMissing { .. }
                    | Entry::NotesWritten { .. }
                    | Entry::PartTitled { .. }
                    | Entry::Compacted { .. }
                    | Entry::CheckStarted { .. }
                    | Entry::CheckFinished { .. }
                    | Entry::JobStarted { .. }
                    | Entry::JobEnded { .. }
                    | Entry::HelperStarted { .. }
                    | Entry::HelperEnded { .. }
                    | Entry::Inspected { .. }
                    | Entry::CheckpointFailed { .. }
                    | Entry::SessionChanged(_)
                    | Entry::HookFinished { .. }
                    | Entry::GitChecked { .. }
                    | Entry::RewindStarted { .. }
                    | Entry::Rewound { .. }
            )
        })
        .cloned()
        .collect();
    let lines = lines.as_slice();
    let last_prompt = lines.iter().enumerate().rev().find_map(|(at, line)| {
        let Entry::PromptStarted { prompt, .. } = line.entry else {
            return None;
        };
        Some((at, prompt))
    });
    let Some((start, number)) = last_prompt else {
        return match prompt {
            Some(text) => Ok(Step::NewPrompt {
                number: new_number,
                text,
            }),
            None => Err(SessionError::NoPrompt),
        };
    };
    if let Some(Entry::PromptEnded { end, .. }) = lines.last().map(|line| &line.entry) {
        return match prompt {
            Some(text) => Ok(Step::NewPrompt {
                number: new_number,
                text,
            }),
            None => Err(SessionError::NothingToResume { end: end.clone() }),
        };
    }
    if prompt.is_some() {
        return Err(SessionError::PromptUnfinished { prompt: number });
    }
    let mut step = step_in_prompt(number, &lines[start..], record, message_unseen)?;
    if let Step::CloseCalls {
        in_doubt: Some(in_doubt),
        ..
    } = &mut step
    {
        in_doubt.hook_after_ended = hook_after_ended;
    }
    Ok(step)
}

/// Whether `lines`, a session's whole record, are of an inspection.
#[must_use]
pub fn is_inspection(lines: &[Line]) -> bool {
    lines.first().is_some_and(|line| {
        matches!(&line.entry, Entry::SessionStarted(manifest) if manifest.mode == Mode::Inspection)
    })
}

/// Whether a hook that runs after a call has ended since the last call started.
fn hook_ended_after_last_call(lines: &[Line]) -> bool {
    lines
        .iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::ToolCallStarted { .. }))
        .any(|line| {
            matches!(
                line.entry,
                Entry::HookFinished {
                    when: HookTime::AfterCall,
                    ..
                }
            )
        })
}

/// The highest number a prompt of the record has, on any branch, or 0 before the first prompt.
/// A number is never used twice, so a prompt's number names it in the whole record.
pub(crate) fn last_prompt_number(lines: &[Line]) -> u32 {
    lines
        .iter()
        .filter_map(|line| {
            let Entry::PromptStarted { prompt, .. } = line.entry else {
                return None;
            };
            Some(prompt)
        })
        .max()
        .unwrap_or(0)
}

/// Whether a user's or a guard's message was written after the last model call started, so the
/// model has not seen it. It counts only inside a prompt that has not ended, whose lines are
/// the record's last ones.
fn message_unseen(lines: &[Line]) -> bool {
    lines
        .iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::TurnStarted { .. }))
        .any(|line| {
            matches!(
                line.entry,
                Entry::UserMessage { .. } | Entry::GuardMessage { .. }
            )
        })
}

/// The next step inside an unfinished prompt, from its lines, `prompt_started` first.
/// `record` holds every line, those that say nothing of the step included.
fn step_in_prompt(
    prompt: u32,
    lines: &[Line],
    record: &[Line],
    message_unseen: bool,
) -> Result<Step, SessionError> {
    let last_turn = lines.iter().enumerate().rev().find_map(|(at, line)| {
        let Entry::TurnStarted { turn, .. } = line.entry else {
            return None;
        };
        Some((at, turn))
    });
    let Some((turn_at, turn)) = last_turn else {
        return Ok(Step::CallModel { prompt, turn: 1 });
    };
    let turn_lines = &lines[turn_at + 1..];
    let reply = turn_lines.iter().enumerate().find_map(|(at, line)| {
        let Entry::AssistantMessage { blocks, .. } = &line.entry else {
            return None;
        };
        Some((at, blocks))
    });
    let Some((reply_at, blocks)) = reply else {
        return Ok(after_failures(prompt, turn, turn_lines, record));
    };
    if Unusable::last_reply(record).is_some() && is_told(record) {
        return Ok(Step::CallModel {
            prompt,
            turn: turn + 1,
        });
    }
    let reply_calls = calls(blocks);
    let end = end_at_last_reply(record)
        .or_else(|| reply_calls.is_empty().then_some(EndReason::Completed));
    // As in the loop, no prompt ends with a message the model has not seen. A reminder that is still
    // due comes before that message.
    let is_last_word = end == Some(EndReason::Completed)
        || end == Some(EndReason::NoUsableReply) && had_its_reminders(record, prompt);
    if is_last_word && message_unseen {
        return Ok(Step::CallModel {
            prompt,
            turn: turn + 1,
        });
    }
    if let Some(end) = end {
        return Ok(Step::EndPrompt { prompt, end });
    }
    pair_calls(prompt, turn, reply_calls, &turn_lines[reply_at + 1..])
}

/// The step after a turn whose model call has no reply: call again, unless the last attempt
/// failed in a way no new try can fix.
///
/// An attempt stopped by a cancel or the prompt's time, or a failure that ran into a cap, is
/// carried on: a resume is the request to carry on, the prompt's time starts again in each
/// process, and the caps are checked again before the call. A request refused as too long
/// counts as worth another try when something can go from the `record` that it is built from.
fn after_failures(prompt: u32, turn: u32, turn_lines: &[Line], record: &[Line]) -> Step {
    let last_attempt = turn_lines.iter().rev().find_map(|line| match &line.entry {
        // A failure the loop said it would try again, such as a request too long for the
        // window that a clear makes shorter, is tried again whatever its kind.
        Entry::ModelCallFailed {
            retry_in_ms: Some(_),
            ..
        }
        | Entry::ModelCallStopped { .. } => Some(None),
        Entry::ModelCallFailed {
            failure, attempt, ..
        } => Some(Some((failure, *attempt))),
        Entry::SessionStarted(_)
        | Entry::PromptStarted { .. }
        | Entry::UserMessage { .. }
        | Entry::GuardMessage { .. }
        | Entry::TurnStarted { .. }
        | Entry::AssistantMessage { .. }
        | Entry::ToolCallStarted { .. }
        | Entry::ToolCallFinished { .. }
        | Entry::CheckpointFailed { .. }
        | Entry::SessionChanged(_)
        | Entry::HookFinished { .. }
        | Entry::GitChecked { .. }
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
        | Entry::JobStarted { .. }
        | Entry::JobEnded { .. }
        | Entry::HelperStarted { .. }
        | Entry::HelperEnded { .. }
        | Entry::Inspected { .. }
        | Entry::SessionResumed { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::PromptEnded { .. } => None,
    });
    match last_attempt {
        // Whether a wait is due at all does not depend on the spread.
        Some(Some((failure, attempt)))
            if retry_wait(failure, attempt, 0, Duration::ZERO).is_none()
                && !(*failure == ModelFailure::ContextTooLong && can_shorten(record)) =>
        {
            Step::EndPrompt {
                prompt,
                end: end_after(failure, record),
            }
        }
        Some(_) | None => Step::CallModel { prompt, turn },
    }
}

/// Pairs the lines after a reply with its calls, in the reply's order, and finds the calls
/// still open.
///
/// The loop writes each call's lines before the next call's, so the lines are matched by their
/// position as well as their call id: a reply that used one id twice still pairs correctly. A
/// call's question about its command and the answer come before its other lines, and a question
/// about hosts comes between its intent line and its result. A call with no start line is left
/// to the session with what it was asked: it runs only when it asked nothing or was allowed, a
/// refused one gets its result, and an open question waits for a decision.
fn pair_calls(
    prompt: u32,
    turn: u32,
    reply_calls: Vec<Call>,
    after: &[Line],
) -> Result<Step, SessionError> {
    let does_not_fit = |problem: &str| SessionError::RecordDoesNotFit {
        problem: format!("turn {turn} of prompt {prompt}: {problem}"),
    };
    let mut rest = after.iter().peekable();
    let mut in_doubt = None;
    let mut not_started = Vec::new();
    for call in reply_calls {
        let asked = take_questions_before(&mut rest, &call.id).map_err(&does_not_fit)?;
        match rest.next().map(|line| (&line.entry, line.ts)) {
            None => not_started.push(StartingCall { call, asked }),
            Some((Entry::ToolCallFinished { call_id, .. }, _)) if *call_id == call.id => {}
            Some((
                Entry::ToolCallStarted {
                    call_id,
                    before_sha256,
                    after_sha256,
                    workspace_before,
                    cannot_write_workspace,
                    ..
                },
                started,
            )) if *call_id == call.id && matches!(asked, Asked::Nothing | Asked::Allowed(_)) => {
                let asked_after =
                    take_questions_after(&mut rest, &call.id).map_err(&does_not_fit)?;
                match rest.next().map(|line| &line.entry) {
                    Some(Entry::ToolCallFinished { call_id, .. }) if *call_id == call.id => {}
                    None => {
                        in_doubt = Some(Box::new(InDoubt {
                            call,
                            before_sha256: before_sha256.clone(),
                            after_sha256: after_sha256.clone(),
                            asked_after_at: match asked_after {
                                Asked::Open { asked_at, .. } => Some(asked_at),
                                Asked::Nothing
                                | Asked::Allowed(_)
                                | Asked::Refused { .. }
                                | Asked::AnsweredOnResume { .. } => None,
                            },
                            started,
                            workspace_before: workspace_before.clone(),
                            cannot_write_workspace: *cannot_write_workspace,
                            hook_after_ended: false,
                        }));
                    }
                    Some(_) => {
                        return Err(does_not_fit("an intent line is followed by another line"));
                    }
                }
            }
            Some(_) => return Err(does_not_fit("a line does not belong to the next call")),
        }
    }
    if rest.next().is_some() {
        return Err(does_not_fit("lines follow the reply's last call"));
    }
    Ok(Step::CloseCalls {
        prompt,
        turn,
        in_doubt,
        not_started,
    })
}

/// Takes the lines of every question that was asked after the command of `call_id` ran, about the hosts
/// and the folders it wanted, and returns the last one. They change nothing about whether it ran.
fn take_questions_after<'a>(
    rest: &mut std::iter::Peekable<impl Iterator<Item = &'a Line>>,
    call_id: &str,
) -> Result<Asked, &'static str> {
    let mut last = Asked::Nothing;
    loop {
        match take_approval(rest, call_id)? {
            (Asked::Nothing, _) => return Ok(last),
            (asked, _) => last = asked,
        }
    }
}

/// Takes the lines of the questions that were asked before the call of `call_id` started, and returns
/// the last one. A yes to its credentials says nothing about the command, so after one it counts as not
/// asked about.
fn take_questions_before<'a>(
    rest: &mut std::iter::Peekable<impl Iterator<Item = &'a Line>>,
    call_id: &str,
) -> Result<Asked, &'static str> {
    let mut last = Asked::Nothing;
    loop {
        match take_approval(rest, call_id)? {
            (Asked::Nothing, _) => return Ok(last),
            (Asked::Allowed(_), true) => last = Asked::Nothing,
            (asked, _) => last = asked,
        }
    }
}

/// Takes the question lines for `call_id` at the front of `rest`: a question, the reviewer's
/// answer and the decision, each at most once and in that order. Returns too whether the question is
/// about the call's credentials.
fn take_approval<'a>(
    rest: &mut std::iter::Peekable<impl Iterator<Item = &'a Line>>,
    call_id: &str,
) -> Result<(Asked, bool), &'static str> {
    let ours = |id: &String| id == call_id;
    let (findings, script_files, about_keys, asked_at) = match rest.peek() {
        Some(Line {
            entry: Entry::ApprovalRequested {
                call_id, question, ..
            },
            ts,
            ..
        }) if ours(call_id) => {
            let (findings, script_files) = match question {
                Question::Command {
                    findings,
                    script_files,
                    ..
                } => (findings.clone(), script_files.clone()),
                Question::Keys { names, servers } => {
                    let uses = uses_of(names, servers);
                    (uses.iter().map(KeyUse::finding).collect(), Vec::new())
                }
                Question::ToolCall { findings, .. } => (findings.clone(), Vec::new()),
                Question::Hosts { .. } | Question::Folder { .. } => (Vec::new(), Vec::new()),
            };
            let about_keys = matches!(question, Question::Keys { .. });
            (findings, script_files, about_keys, *ts)
        }
        _ => return Ok((Asked::Nothing, false)),
    };
    rest.next();
    let reviewed = if let Some(Entry::ApprovalReviewed {
        call_id, answer, ..
    }) = rest.peek().map(|line| &line.entry)
        && ours(call_id)
    {
        Some(*answer)
    } else {
        None
    };
    if reviewed.is_some() {
        rest.next();
    }
    // A resume can look at a call anew and ask about it once more. Only the last question counts.
    if let Some(Entry::ApprovalRequested { call_id, .. }) = rest.peek().map(|line| &line.entry)
        && ours(call_id)
    {
        return take_approval(rest, call_id);
    }
    // A resume can also look at the call anew and find nothing to ask. The question stays unanswered.
    if let Some(Entry::ToolCallStarted { call_id, .. } | Entry::ToolCallFinished { call_id, .. }) =
        rest.peek().map(|line| &line.entry)
        && ours(call_id)
    {
        return Ok((Asked::Nothing, about_keys));
    }
    let asked = match rest.peek().map(|line| &line.entry) {
        Some(Entry::ApprovalDecided {
            call_id,
            decision,
            decided_by,
            ..
        }) if ours(call_id) => match decision {
            Decision::Allowed => Asked::Allowed(Shown {
                findings,
                script_files,
            }),
            Decision::Refused => Asked::Refused {
                findings,
                decided_by: *decided_by,
            },
        },
        None => {
            let open = Asked::Open {
                findings,
                script_files,
                asked_at,
                about_keys,
                reviewed,
            };
            return Ok((open, about_keys));
        }
        Some(_) => return Err("a question is followed by a line that does not answer it"),
    };
    rest.next();
    Ok((asked, about_keys))
}

/// Where an interrupted edit got to.
#[derive(Debug)]
pub(crate) enum EditLanding {
    /// The file is as it was before the edit, so the edit can be made now.
    NotLanded,
    /// The file holds what the edit wrote.
    Landed,
    /// The file is neither, so nobody can tell what happened.
    Unknown(String),
}

/// Finds out whether an interrupted edit reached the file, from the hashes on its intent line.
///
/// A temporary file the interrupted call left behind is removed first. When that fails, the
/// landing is unknown.
pub(crate) fn edit_landing(
    edit: &EditInput,
    workspace: &Path,
    session_id: &str,
    call_id: &str,
    before_sha256: Option<&str>,
    after_sha256: Option<&str>,
) -> EditLanding {
    let given = workspace.join(&edit.path);
    if let Some(target) = real_target(&given) {
        // An edit that is made after all writes its own.
        match fs::remove_file(temporary_path(&target, session_id, call_id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return EditLanding::Unknown(format!(
                    "its temporary file could not be removed: {error}"
                ));
            }
            Ok(()) | Err(_) => {}
        }
    }
    if let Ok(plan) = plan_edit(edit, workspace, session_id, call_id)
        && plan.before_sha256.as_deref() == before_sha256
        && Some(plan.after_sha256.as_str()) == after_sha256
    {
        return EditLanding::NotLanded;
    }
    match fs::read(&given) {
        Ok(bytes) if Some(sha256_hex(&bytes).as_str()) == after_sha256 => EditLanding::Landed,
        Ok(_) => EditLanding::Unknown("the file has changed since the edit was planned".to_owned()),
        Err(error) => EditLanding::Unknown(format!("the file cannot be read: {error}")),
    }
}

/// The file a path names, with links followed, or for a file that does not exist, its name in
/// its folder with links followed. None when its folder does not exist either.
fn real_target(given: &Path) -> Option<PathBuf> {
    if let Ok(target) = fs::canonicalize(given) {
        return Some(target);
    }
    let folder = fs::canonicalize(given.parent()?).ok()?;
    Some(folder.join(given.file_name()?))
}

/// Whether a call to the tool `asked` that the session's record `lines` holds still waits to be made
/// after the user's yes: with `decision`, given as the stopped session goes on, or with one from before
/// it stopped. The session needs the tool then, even when nobody can be asked any more.
pub fn allows_an_open_call(asked: &str, lines: &[Line], decision: Option<&ResumeDecision>) -> bool {
    let waits_allowed = |id: &str, after: &[Line]| {
        let mut said = decision
            .filter(|given| given.call_id == id)
            .map(|given| given.decision);
        for line in after {
            match &line.entry {
                Entry::ApprovalDecided {
                    call_id, decision, ..
                } if call_id == id => said = Some(*decision),
                Entry::ToolCallStarted { call_id, .. }
                | Entry::ToolCallFinished { call_id, .. }
                    if call_id == id =>
                {
                    return false;
                }
                _ => {}
            }
        }
        said == Some(Decision::Allowed)
    };
    (1..).zip(lines).any(|(next, line)| match &line.entry {
        Entry::ApprovalRequested {
            call_id,
            question: Question::ToolCall { name, .. },
            ..
        } => name == asked && waits_allowed(call_id, &lines[next..]),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use jiff::Timestamp;
    use serde_json::json;

    use super::*;
    use crate::approval::Finding;
    use crate::event::{CompactionCause, SessionChange, ToolStatus, Totals};
    use crate::extensions::{HookEnding, HookTime};
    use crate::job_ending::JobEnding;
    use crate::model::{Block, Provider, ProviderContent, StopReason, Usage};
    use crate::profile::ContextSettings;

    /// The lines of `entries` numbered from 0, each the child of the one before it. A record that
    /// does not start with a `session_started` line clears nothing, and `next_step` reads line 0
    /// for nothing else.
    fn lines(entries: Vec<Entry>) -> Vec<Line> {
        entries
            .into_iter()
            .zip(0..)
            .map(|(entry, seq): (Entry, u64)| Line {
                seq,
                parent: seq.checked_sub(1),
                ts: Timestamp::UNIX_EPOCH,
                entry,
            })
            .collect()
    }

    fn prompt(number: u32) -> Entry {
        Entry::PromptStarted {
            prompt: number,
            text: "make the made-up test pass".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        }
    }

    fn ended(number: u32, end: EndReason) -> Entry {
        let totals = Totals {
            turns: 1,
            usage: Usage::default(),
            cost_usd: None,
        };
        Entry::PromptEnded {
            prompt: number,
            end,
            prompt_totals: totals,
            session_totals: totals,
            helper_totals: None,
            open_findings: Vec::new(),
        }
    }

    fn turn(turn: u32) -> Entry {
        Entry::TurnStarted {
            turn,
            request_sha256: "0".repeat(64),
        }
    }

    fn reply(stop: StopReason, call_ids: &[&str]) -> Entry {
        let calls = call_ids
            .iter()
            .map(|id| Block::ToolCall {
                id: (*id).to_owned(),
                name: "shell".to_owned(),
                input: json!({"command": "ls"}),
            })
            .collect();
        reply_of(stop, calls)
    }

    fn answer() -> Entry {
        let text = "days_between returns whole days.".to_owned();
        reply_of(StopReason::EndTurn, vec![Block::Text { text }])
    }

    fn reply_of(stop: StopReason, blocks: Vec<Block>) -> Entry {
        Entry::AssistantMessage {
            turn: 1,
            stop,
            blocks,
            usage: Some(Usage::default()),
            cost_usd: None,
            model: "example-model-1".to_owned(),
            backend: None,
            provider_content: Box::new(ProviderContent {
                provider: Provider::OpenaiCompatible,
                message: json!({}),
            }),
        }
    }

    fn intent(call_id: &str) -> Entry {
        Entry::ToolCallStarted {
            call_id: call_id.to_owned(),
            name: "shell".to_owned(),
            input: Box::new(json!({"command": "ls"})),
            before_sha256: None,
            after_sha256: None,
            workspace_before: None,
            server: None,
            cannot_write_workspace: false,
            settled_by: None,
        }
    }

    fn result(call_id: &str) -> Entry {
        Entry::ToolCallFinished {
            page: None,
            call_id: call_id.to_owned(),
            status: ToolStatus::Completed,
            output: "src".to_owned(),
            exit_code: Some(0),
            duration_ms: Some(5),
            bytes_left_out: 0,
            output_file: None,
            network: None,
            workspace_after: None,
            closed_late: false,
            outside_text: false,
            addresses: Vec::new(),
            pictures: Vec::new(),
        }
    }

    fn failed(failure: ModelFailure, retry_in_ms: Option<u64>) -> Entry {
        Entry::ModelCallFailed {
            turn: 1,
            attempt: 1,
            failure,
            retry_in_ms,
            usage: None,
            cost_usd: None,
        }
    }

    fn resumed() -> Entry {
        Entry::SessionResumed {
            halter: Box::new(BuildInfo {
                version: "0.0.1".to_owned(),
                commit: "unknown".to_owned(),
                dirty: false,
            }),
            bytes_cut: 0,
            calls_in_doubt: Vec::new(),
            limits: Limits {
                max_turns: 10,
                max_seconds: 60,
                max_cost_usd: None,
                wait_for_model_minutes: 0,
            },
            boundary: None,
            checkpoints: None,
            servers: None,
            skills: None,
        }
    }

    fn step(entries: Vec<Entry>) -> Step {
        next_step(&lines(entries), None).unwrap()
    }

    /// The ids of the call in doubt and of the calls not started.
    fn open_calls(step: Step) -> (Option<String>, Vec<String>) {
        let Step::CloseCalls {
            in_doubt,
            not_started,
            ..
        } = step
        else {
            panic!("expected calls to close, got {step:?}");
        };
        (
            in_doubt.map(|in_doubt| in_doubt.call.id),
            not_started
                .into_iter()
                .map(|starting| starting.call.id)
                .collect(),
        )
    }

    /// The checked-in record with two conversation rewinds, cut after `kept` lines: rewound to
    /// before prompt 2 on line 19, and back to after it on line 25.
    fn rewound_record_through(kept: usize) -> Vec<Line> {
        include_str!("../tests/fixtures/rewound_record.jsonl")
            .lines()
            .take(kept)
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    }

    #[test]
    fn a_new_prompt_after_a_rewind_gets_a_number_no_branch_has_used() {
        // Rewound to before prompt 2, so the path ends with prompt 1, and prompts 1 and 2 are
        // used. Then the end of prompt 3, and the rewind back to after prompt 2.
        for (kept, expected) in [(20, 3), (24, 4), (26, 4), (35, 5)] {
            let record = rewound_record_through(kept);
            let step = next_step(&record, Some("go on".to_owned())).unwrap();
            assert!(
                matches!(step, Step::NewPrompt { number, .. } if number == expected),
                "after {kept} lines: {step:?}"
            );
            assert!(
                matches!(
                    next_step(&record, None),
                    Err(SessionError::NothingToResume {
                        end: EndReason::Completed
                    })
                ),
                "after {kept} lines"
            );
        }
    }

    #[test]
    fn a_session_rewound_to_before_its_first_prompt_waits_for_one() {
        let mut record = rewound_record_through(20);
        record[19].parent = Some(0);
        assert!(matches!(
            next_step(&record, None),
            Err(SessionError::NoPrompt)
        ));
        assert!(matches!(
            next_step(&record, Some("start again".to_owned())),
            Ok(Step::NewPrompt { number: 3, .. })
        ));
    }

    #[test]
    fn a_failed_snapshot_leaves_the_step_of_its_call_as_it_is() {
        // The reply on line 28 asks for `call_1`, whose snapshot failed on line 29, and which
        // started on line 30 and finished on line 31.
        let step = next_step(&rewound_record_through(30), None).unwrap();
        assert_eq!(open_calls(step), (None, vec!["call_1".to_owned()]));
        let step = next_step(&rewound_record_through(31), None).unwrap();
        assert_eq!(open_calls(step), (Some("call_1".to_owned()), Vec::new()));

        // The snapshot after the call failed too.
        let failed = rewound_record_through(30).pop().unwrap().entry;
        let after = |mut entries: Vec<Entry>| {
            entries.push(failed.clone());
            next_step(&lines(entries), None).unwrap()
        };
        let started = vec![
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["call_1"]),
            intent("call_1"),
        ];
        assert_eq!(
            open_calls(after(started.clone())),
            (Some("call_1".to_owned()), Vec::new())
        );
        let mut finished = started;
        finished.push(result("call_1"));
        assert_eq!(open_calls(after(finished)), (None, Vec::new()));
    }

    #[test]
    fn a_hooks_line_leaves_the_step_of_its_call_as_it_is() {
        let hook = |when| Entry::HookFinished {
            call_id: "call_1".to_owned(),
            when,
            command: vec!["/home/dev/hooks/check.sh".to_owned()],
            ending: HookEnding::Exited { code: 0 },
            duration_ms: 12,
        };
        let mut entries = vec![
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["call_1"]),
            hook(HookTime::BeforeCall),
        ];
        let not_started = (None, vec!["call_1".to_owned()]);
        assert_eq!(open_calls(step(entries.clone())), not_started);

        entries.push(intent("call_1"));
        entries.push(hook(HookTime::AfterCall));
        let in_doubt = (Some("call_1".to_owned()), Vec::new());
        assert_eq!(open_calls(step(entries.clone())), in_doubt);

        entries.push(result("call_1"));
        assert_eq!(open_calls(step(entries)), (None, Vec::new()));
    }

    #[test]
    fn a_setting_changed_anywhere_leaves_the_step_as_it_is() {
        let changed = Entry::SessionChanged(Box::new(SessionChange {
            public_hosts: Some(vec!["pypi.org".to_owned()]),
            ..SessionChange::default()
        }));
        let entries = [
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["call_1"]),
            intent("call_1"),
            result("call_1"),
            ended(1, EndReason::Completed),
        ];
        for count in 1..=entries.len() {
            let plain = lines(entries[..count].to_vec());
            for place in 1..=count {
                let mut with_it = entries[..count].to_vec();
                with_it.insert(place, changed.clone());
                assert_eq!(
                    format!("{:?}", next_step(&lines(with_it), None)),
                    format!("{:?}", next_step(&plain, None)),
                    "after {count} lines, at {place}"
                );
            }
        }
    }

    #[test]
    fn a_record_with_no_prompt_takes_a_prompt_as_the_first() {
        assert!(matches!(
            next_step(&[], Some("go".to_owned())),
            Ok(Step::NewPrompt { number: 1, .. })
        ));
        assert!(matches!(next_step(&[], None), Err(SessionError::NoPrompt)));
    }

    #[test]
    fn an_ended_prompt_takes_the_next_prompt_or_says_how_it_ended() {
        let record = lines(vec![prompt(1), ended(1, EndReason::TurnCap)]);
        assert!(matches!(
            next_step(&record, Some("go on".to_owned())),
            Ok(Step::NewPrompt { number: 2, .. })
        ));
        assert!(matches!(
            next_step(&record, None),
            Err(SessionError::NothingToResume {
                end: EndReason::TurnCap
            })
        ));
    }

    #[test]
    fn an_unfinished_prompt_refuses_a_new_one() {
        let record = lines(vec![prompt(1), turn(1)]);
        assert!(matches!(
            next_step(&record, Some("go on".to_owned())),
            Err(SessionError::PromptUnfinished { prompt: 1 })
        ));
    }

    #[test]
    fn a_turn_with_no_reply_calls_the_model_again_in_the_same_turn() {
        assert!(matches!(
            step(vec![prompt(1)]),
            Step::CallModel { prompt: 1, turn: 1 }
        ));
        let retrying = failed(ModelFailure::Overloaded, Some(1000));
        assert!(matches!(
            step(vec![prompt(2), turn(1), result("x"), turn(2), retrying]),
            Step::CallModel { prompt: 2, turn: 2 }
        ));
    }

    // The loop clears a batch before it tries again, and a resume carries on from either side
    // of that clear.
    #[test]
    fn a_refusal_as_too_long_that_the_loop_would_try_again_is_tried_again() {
        let refused = || failed(ModelFailure::ContextTooLong, Some(0));
        let cleared = Entry::ContextCleared {
            through_seq: 3,
            results: 1,
            bytes: 10,
        };
        for record in [
            vec![prompt(1), turn(1), refused()],
            vec![prompt(1), turn(1), refused(), cleared],
        ] {
            assert!(matches!(
                step(record),
                Step::CallModel { prompt: 1, turn: 1 }
            ));
        }
        assert!(matches!(
            step(vec![
                prompt(1),
                turn(1),
                failed(ModelFailure::ContextTooLong, None)
            ]),
            Step::EndPrompt {
                end: EndReason::ContextFull { largest: None },
                ..
            }
        ));
    }

    #[test]
    fn a_clear_after_the_last_result_is_passed_over() {
        let cleared = Entry::ContextCleared {
            through_seq: 4,
            results: 1,
            bytes: 10,
        };
        let answered = || {
            vec![
                prompt(1),
                turn(1),
                reply(StopReason::ToolUse, &["a"]),
                result("a"),
            ]
        };
        let mut with_clear = answered();
        with_clear.push(cleared);
        assert_eq!(
            format!("{:?}", step(with_clear)),
            format!("{:?}", step(answered()))
        );
    }

    // Notes written before a kill are there for the compaction that the next turn starts with.
    #[test]
    fn notes_and_a_compaction_after_the_last_result_are_passed_over() {
        let notes = Entry::NotesWritten {
            model: "example-model-1".to_owned(),
            text: "Next: the docs.".to_owned(),
            usage: None,
            cost_usd: None,
            failure: None,
            asked_to_keep: None,
        };
        let compacted = Entry::Compacted {
            because: CompactionCause::Limit,
            through_seq: 4,
            digest: "Digest 1.".to_owned(),
            user_words: String::new(),
            shortened: Vec::new(),
            calls: 1,
            user_messages: 1,
            tokens_before: 100,
            bytes_removed: 10,
        };
        let answered = || {
            vec![
                prompt(1),
                turn(1),
                reply(StopReason::ToolUse, &["a"]),
                result("a"),
            ]
        };
        for later in [vec![notes.clone()], vec![notes, compacted]] {
            let mut lines = answered();
            lines.extend(later);
            assert_eq!(
                format!("{:?}", step(lines)),
                format!("{:?}", step(answered()))
            );
        }
    }

    #[test]
    fn a_run_of_the_check_before_the_next_turn_is_passed_over() {
        let started = Entry::CheckStarted {
            command: "make test".to_owned(),
            pipefail: false,
            workspace_before: None,
        };
        let finished = Entry::CheckFinished {
            status: ToolStatus::Completed,
            output: String::new(),
            exit_code: Some(1),
            duration_ms: Some(5),
            bytes_left_out: 0,
            output_file: None,
            network: None,
            workspace_after: None,
        };
        assert_eq!(
            format!("{:?}", step(vec![prompt(1), started, finished])),
            format!("{:?}", step(vec![prompt(1)]))
        );
    }

    #[test]
    fn a_job_that_starts_inside_a_call_and_ends_after_it_is_passed_over() {
        let answered = |inside: Vec<Entry>, after: Vec<Entry>| {
            let mut lines = vec![prompt(1), turn(1), reply(StopReason::ToolUse, &["a"])];
            lines.extend(inside);
            lines.push(result("a"));
            lines.extend(after);
            format!("{:?}", step(lines))
        };
        let started = Entry::JobStarted {
            job: 1,
            call_id: "a".to_owned(),
            command: "npm run dev".to_owned(),
            ports: Vec::new(),
            output_file: "outputs/job-1.txt".to_owned(),
            workspace_before: None,
        };
        let ended = Entry::JobEnded {
            job: 1,
            ending: JobEnding::StoppedByUser,
            ran_ms: Some(5),
            output_bytes: Some(0),
            network: None,
            workspace_after: None,
        };
        assert_eq!(
            answered(vec![started], vec![ended]),
            answered(Vec::new(), Vec::new())
        );
    }

    /// Line 0 of the made-up record, with a profile that clears old output and keeps 1 result,
    /// before `entries`.
    fn clearing_session(entries: Vec<Entry>) -> Vec<Line> {
        let first = include_str!("../tests/fixtures/record.jsonl")
            .lines()
            .next()
            .unwrap();
        let mut line_0: Line = serde_json::from_str(first).unwrap();
        let Entry::SessionStarted(manifest) = &mut line_0.entry else {
            panic!("line 0 starts the session");
        };
        manifest.profile.model.window_tokens = Some(100_000);
        manifest.profile.context = Some(ContextSettings {
            clear_at_tokens: 80_000,
            keep_results: 1,
            clear_at_least_tokens: 10_000,
        });
        lines(std::iter::once(line_0.entry).chain(entries).collect())
    }

    // The loop gives up on such a refusal only when a cap stops it, and a resume checks the
    // caps again, so it carries on as after any failure that ran into a cap.
    #[test]
    fn a_refusal_as_too_long_that_a_clear_could_shorten_is_carried_on() {
        let refused = || {
            vec![
                prompt(1),
                turn(1),
                reply(StopReason::ToolUse, &["a"]),
                result("a"),
                turn(2),
                reply(StopReason::ToolUse, &["b"]),
                result("b"),
                turn(3),
                failed(ModelFailure::ContextTooLong, None),
            ]
        };
        assert!(matches!(
            next_step(&clearing_session(refused()), None).unwrap(),
            Step::CallModel { prompt: 1, turn: 3 }
        ));
        // Without clearing, or with only the newest result left, nothing can shorten it.
        assert!(matches!(
            step(refused()),
            Step::EndPrompt {
                end: EndReason::ContextFull { largest: None },
                ..
            }
        ));
        let mut one_result = refused();
        one_result.drain(1..4);
        assert!(matches!(
            next_step(&clearing_session(one_result), None).unwrap(),
            Step::EndPrompt {
                end: EndReason::ContextFull { largest: None },
                ..
            }
        ));
    }

    #[test]
    fn a_last_failure_with_no_retry_ends_the_prompt() {
        let refused = step(vec![
            prompt(1),
            turn(1),
            failed(ModelFailure::AuthFailed, None),
        ]);
        assert!(matches!(
            refused,
            Step::EndPrompt {
                end: EndReason::ModelError {
                    failure: ModelFailure::AuthFailed
                },
                ..
            }
        ));
    }

    #[test]
    fn an_attempt_cut_off_by_time_a_cap_or_a_cancel_is_made_again() {
        // A failure worth another try that got no wait ran into the prompt's time or a cap.
        let out_of_time = failed(ModelFailure::Overloaded, None);
        let stopped = Entry::ModelCallStopped {
            turn: 1,
            attempt: 2,
            usage: None,
            cost_usd: None,
        };
        let last_try = Entry::ModelCallFailed {
            turn: 1,
            attempt: 5,
            failure: ModelFailure::Overloaded,
            retry_in_ms: None,
            usage: None,
            cost_usd: None,
        };
        for last in [out_of_time, stopped] {
            assert!(matches!(
                step(vec![prompt(1), turn(1), last]),
                Step::CallModel { prompt: 1, turn: 1 }
            ));
        }
        // Out of tries is a failure no new try fixes.
        assert!(matches!(
            step(vec![prompt(1), turn(1), last_try]),
            Step::EndPrompt {
                end: EndReason::ModelError {
                    failure: ModelFailure::Overloaded
                },
                ..
            }
        ));
    }

    #[test]
    fn a_resume_that_stopped_again_leaves_the_step_unchanged() {
        let ended_then_resumed = lines(vec![prompt(1), ended(1, EndReason::TurnCap), resumed()]);
        assert!(matches!(
            next_step(&ended_then_resumed, Some("go on".to_owned())),
            Ok(Step::NewPrompt { number: 2, .. })
        ));
        assert!(matches!(
            next_step(&ended_then_resumed, None),
            Err(SessionError::NothingToResume { .. })
        ));
        let calls_then_resumed = vec![
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["a", "b"]),
            intent("a"),
            resumed(),
            result("a"),
            resumed(),
            intent("b"),
        ];
        assert_eq!(
            open_calls(step(calls_then_resumed)),
            (Some("b".to_owned()), vec![])
        );
    }

    #[test]
    fn a_reply_cut_short_or_with_no_calls_ends_the_prompt_for_its_reason() {
        for (stop, end) in [
            (StopReason::OutputLimit, EndReason::OutputLimit),
            (
                StopReason::ContextFull,
                EndReason::ContextFull { largest: None },
            ),
            (StopReason::Refused, EndReason::Refused),
            (StopReason::EndTurn, EndReason::Completed),
        ] {
            let last = if stop == StopReason::EndTurn {
                answer()
            } else {
                reply(stop, &["a"])
            };
            let got = step(vec![prompt(1), turn(1), last]);
            assert!(
                matches!(&got, Step::EndPrompt { end: got_end, .. } if *got_end == end),
                "{stop:?} gave {got:?}"
            );
        }
    }

    fn message() -> Entry {
        Entry::UserMessage {
            prompt: 1,
            text: "also check leap years".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        }
    }

    #[test]
    fn an_answer_with_a_message_it_has_not_seen_takes_another_turn() {
        assert!(matches!(
            step(vec![prompt(1), turn(1), message(), answer()]),
            Step::CallModel { turn: 2, .. }
        ));
        assert!(matches!(
            step(vec![prompt(1), turn(1), answer(), message()]),
            Step::CallModel { turn: 2, .. }
        ));
        // A message from before the last model call was seen by it.
        assert!(matches!(
            step(vec![prompt(1), message(), turn(1), answer()]),
            Step::EndPrompt {
                end: EndReason::Completed,
                ..
            }
        ));
    }

    #[test]
    fn a_message_beside_an_empty_reply_takes_another_turn_once_no_reminder_is_due() {
        let empty = || reply(StopReason::EndTurn, &[]);
        let reminder = || Entry::GuardMessage {
            prompt: 1,
            guard: crate::event::Guard::EmptyReply,
            text: "go on".to_owned(),
        };
        assert!(matches!(
            step(vec![prompt(1), turn(1), message(), empty()]),
            Step::EndPrompt {
                end: EndReason::NoUsableReply,
                ..
            }
        ));
        let mut entries = vec![prompt(1), turn(1), empty(), reminder()];
        entries.extend([turn(2), empty(), reminder(), turn(3), message(), empty()]);
        assert!(matches!(step(entries), Step::CallModel { turn: 4, .. }));
    }

    fn guard_message() -> Entry {
        Entry::GuardMessage {
            prompt: 1,
            guard: crate::event::Guard::FinishCheck,
            text: "check the work against the task".to_owned(),
        }
    }

    #[test]
    fn a_record_that_ends_right_after_a_guard_message_resumes_with_the_call_it_was_due() {
        assert!(matches!(
            step(vec![prompt(1), turn(1), answer(), guard_message()]),
            Step::CallModel { prompt: 1, turn: 2 }
        ));
        // Once the call after it started, the model has seen it, and an answer ends the prompt.
        assert!(matches!(
            step(vec![
                prompt(1),
                turn(1),
                answer(),
                guard_message(),
                turn(2),
                answer()
            ]),
            Step::EndPrompt {
                end: EndReason::Completed,
                ..
            }
        ));
    }

    #[test]
    fn a_cut_off_reply_with_its_reminder_written_takes_another_turn() {
        let cut_off = || reply(StopReason::OutputLimit, &["a"]);
        let reminder = || Entry::GuardMessage {
            prompt: 1,
            guard: crate::event::Guard::CutOffReply,
            text: "go on".to_owned(),
        };
        assert!(matches!(
            step(vec![prompt(1), turn(1), cut_off(), reminder()]),
            Step::CallModel { prompt: 1, turn: 2 }
        ));
        // The reminder of the reply before it says nothing of this one, and neither does a
        // message from the user.
        for last in [cut_off(), message()] {
            assert!(matches!(
                step(vec![
                    prompt(1),
                    turn(1),
                    cut_off(),
                    reminder(),
                    turn(2),
                    cut_off(),
                    last
                ]),
                Step::EndPrompt {
                    end: EndReason::OutputLimit,
                    ..
                }
            ));
        }
    }

    #[test]
    fn a_guard_message_between_a_call_and_its_result_does_not_upset_the_pairing() {
        let entries = vec![
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["a", "b"]),
            intent("a"),
            guard_message(),
            result("a"),
            intent("b"),
        ];
        assert_eq!(open_calls(step(entries)), (Some("b".to_owned()), vec![]));
    }

    #[test]
    fn a_message_between_a_call_and_its_result_does_not_upset_the_pairing() {
        let entries = vec![
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["a", "b"]),
            intent("a"),
            message(),
            result("a"),
            message(),
            intent("b"),
        ];
        assert_eq!(open_calls(step(entries)), (Some("b".to_owned()), vec![]));
    }

    #[test]
    fn calls_are_paired_with_their_lines_by_position() {
        let calls = |after: Vec<Entry>| {
            let mut entries = vec![prompt(1), turn(1), reply(StopReason::ToolUse, &["a", "b"])];
            entries.extend(after);
            open_calls(step(entries))
        };
        assert_eq!(calls(vec![]), (None, vec!["a".to_owned(), "b".to_owned()]));
        assert_eq!(
            calls(vec![intent("a")]),
            (Some("a".to_owned()), vec!["b".to_owned()])
        );
        assert_eq!(calls(vec![result("a")]), (None, vec!["b".to_owned()]));
        for out_of_order in [result("b"), intent("b")] {
            let mut entries = vec![prompt(1), turn(1), reply(StopReason::ToolUse, &["a", "b"])];
            entries.push(out_of_order);
            assert!(matches!(
                next_step(&lines(entries), None),
                Err(SessionError::RecordDoesNotFit { .. })
            ));
        }
        assert_eq!(
            calls(vec![intent("a"), result("a"), intent("b")]),
            (Some("b".to_owned()), vec![])
        );
        assert_eq!(calls(vec![result("a"), result("b")]), (None, vec![]));
    }

    #[test]
    fn a_reply_that_used_one_id_twice_still_pairs_its_second_call() {
        let entries = vec![
            prompt(1),
            turn(1),
            reply(StopReason::ToolUse, &["same", "same"]),
            intent("same"),
            result("same"),
            intent("same"),
        ];
        let Step::CloseCalls {
            in_doubt,
            not_started,
            ..
        } = step(entries)
        else {
            panic!("expected calls to close");
        };
        assert!(in_doubt.is_some());
        assert!(not_started.is_empty());
    }

    #[test]
    fn lines_that_do_not_fit_the_reply_are_refused() {
        for after in [
            vec![result("b")],
            vec![intent("a"), result("b")],
            vec![result("a"), result("b"), result("c")],
        ] {
            let mut entries = vec![prompt(1), turn(1), reply(StopReason::ToolUse, &["a", "b"])];
            entries.extend(after);
            assert!(matches!(
                next_step(&lines(entries), None),
                Err(SessionError::RecordDoesNotFit { .. })
            ));
        }
    }

    /// A folder for one edit test, removed when the test ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path =
                std::env::temp_dir().join(format!("halter-resume-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Folder(path.canonicalize().unwrap())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            // A drop cannot report an error, and a folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fix() -> EditInput {
        EditInput {
            path: "dates.py".to_owned(),
            old_text: "end - start".to_owned(),
            new_text: "(end - start).days".to_owned(),
        }
    }

    const BEFORE: &str = "return end - start\n";
    const AFTER: &str = "return (end - start).days\n";

    fn landing(folder: &Folder, edit: &EditInput, before: Option<&str>) -> EditLanding {
        let before = before.map(|text| sha256_hex(text.as_bytes()));
        let after = sha256_hex(edit.new_text.as_bytes());
        let after = if edit.old_text.is_empty() {
            after
        } else {
            sha256_hex(AFTER.as_bytes())
        };
        edit_landing(
            edit,
            &folder.0,
            "example-session",
            "call_2",
            before.as_deref(),
            Some(&after),
        )
    }

    #[test]
    fn an_edit_whose_file_is_as_before_is_made_again() {
        let folder = Folder::new("not-landed");
        fs::write(folder.0.join("dates.py"), BEFORE).unwrap();
        assert!(matches!(
            landing(&folder, &fix(), Some(BEFORE)),
            EditLanding::NotLanded
        ));
    }

    #[test]
    fn a_create_whose_file_is_missing_is_made_again() {
        let folder = Folder::new("create");
        let create = EditInput {
            path: "new.py".to_owned(),
            old_text: String::new(),
            new_text: "x = 1\n".to_owned(),
        };
        assert!(matches!(
            landing(&folder, &create, None),
            EditLanding::NotLanded
        ));
    }

    #[test]
    fn an_edit_that_did_not_land_leaves_no_temporary_file() {
        let folder = Folder::new("not-landed-temporary");
        let target = folder.0.join("dates.py");
        fs::write(&target, BEFORE).unwrap();
        let temporary = temporary_path(&target, "example-session", "call_2");
        fs::write(&temporary, AFTER).unwrap();
        assert!(matches!(
            landing(&folder, &fix(), Some(BEFORE)),
            EditLanding::NotLanded
        ));
        assert!(!temporary.exists());
    }

    #[test]
    fn an_edit_whose_file_holds_the_new_content_landed() {
        let folder = Folder::new("landed");
        fs::write(folder.0.join("dates.py"), AFTER).unwrap();
        assert!(matches!(
            landing(&folder, &fix(), Some(BEFORE)),
            EditLanding::Landed
        ));
    }

    #[test]
    fn an_edit_whose_file_changed_otherwise_is_unknown_and_its_temporary_file_goes() {
        let folder = Folder::new("unknown");
        let target = folder.0.join("dates.py");
        fs::write(&target, "return 0\n").unwrap();
        let temporary = temporary_path(&target, "example-session", "call_2");
        fs::write(&temporary, AFTER).unwrap();
        assert!(matches!(
            landing(&folder, &fix(), Some(BEFORE)),
            EditLanding::Unknown(_)
        ));
        assert!(!temporary.exists());
    }

    #[test]
    fn a_landed_edit_whose_temporary_file_cannot_be_removed_is_unknown() {
        let folder = Folder::new("stuck-temporary");
        let target = folder.0.join("dates.py");
        fs::write(&target, AFTER).unwrap();
        // A folder in the temporary file's place cannot be removed as a file.
        let temporary = temporary_path(&target, "example-session", "call_2");
        fs::create_dir(&temporary).unwrap();
        let EditLanding::Unknown(why) = landing(&folder, &fix(), Some(BEFORE)) else {
            panic!("expected unknown");
        };
        assert!(
            why.starts_with("its temporary file could not be removed"),
            "{why}"
        );
    }

    /// The boundary fixture's lines up to and including `last_seq`.
    fn boundary_record_through(last_seq: usize) -> Vec<Line> {
        include_str!("../tests/fixtures/boundary_record.jsonl")
            .lines()
            .take(last_seq + 1)
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    }

    #[test]
    fn a_call_cut_off_during_its_host_question_is_closed_as_in_doubt() {
        for last_seq in [6, 7] {
            let step = next_step(&boundary_record_through(last_seq), None).unwrap();
            let Step::CloseCalls {
                in_doubt: Some(in_doubt),
                not_started,
                ..
            } = step
            else {
                panic!("after line {last_seq}: {step:?}");
            };
            assert_eq!(in_doubt.call.id, "call_2");
            assert_eq!(not_started.len(), 0);
        }
    }

    /// The findings of the fixture's question about `call_3`.
    fn call_3_script_files() -> Vec<crate::approval::ScriptFile> {
        vec![crate::approval::ScriptFile {
            path: "Makefile".to_owned(),
            size: 412,
            sha256: "9".repeat(64),
            changed_in_session: false,
        }]
    }

    fn call_3_findings() -> Vec<Finding> {
        vec![
            Finding::AskRule {
                words: vec!["make".to_owned(), "deploy".to_owned()],
                from: "/home/dev/shop/.halter/policy.toml".to_owned(),
            },
            Finding::Grant {
                name: "DEPLOY_TOKEN".to_owned(),
                servers: Vec::new(),
            },
        ]
    }

    /// What the step for the fixture cut after `last_seq` says `call_3` was asked.
    fn asked_after(record: &[Line]) -> Asked {
        let step = next_step(record, None).unwrap();
        let Step::CloseCalls {
            in_doubt: None,
            mut not_started,
            ..
        } = step
        else {
            panic!("{step:?}");
        };
        assert_eq!(not_started.len(), 1);
        let starting = not_started.remove(0);
        assert_eq!(starting.call.id, "call_3");
        starting.asked
    }

    #[test]
    fn a_yes_to_a_credential_leaves_the_command_to_the_question_after_it() {
        let whole = boundary_record_through(12);
        let about_the_command = whole[12].entry.clone();
        let about_the_key = |decision| {
            let mut record = whole.clone();
            let Entry::ApprovalRequested {
                call_id, question, ..
            } = &mut record[12].entry
            else {
                panic!("line 12 asks about call_3");
            };
            *question = Question::Keys {
                names: vec!["EX_KEY".to_owned()],
                servers: BTreeMap::new(),
            };
            let decided = Entry::ApprovalDecided {
                call_id: call_id.clone(),
                decision,
                decided_by: DecidedBy::Person,
                waited_ms: 0,
                editor: None,
            };
            add(&mut record, decided);
            record
        };
        let mut record = about_the_key(Decision::Allowed);
        assert_eq!(asked_after(&record), Asked::Nothing);
        add(&mut record, about_the_command);
        assert_eq!(
            asked_after(&record),
            Asked::Open {
                findings: call_3_findings(),
                script_files: call_3_script_files(),
                asked_at: whole[12].ts,
                about_keys: false,
                reviewed: None,
            }
        );
        let findings = vec![Finding::Grant {
            name: "EX_KEY".to_owned(),
            servers: Vec::new(),
        }];
        assert_eq!(
            asked_after(&about_the_key(Decision::Refused)),
            Asked::Refused {
                findings: findings.clone(),
                decided_by: DecidedBy::Person,
            }
        );
        let mut open = about_the_key(Decision::Allowed);
        open.pop();
        assert_eq!(
            asked_after(&open),
            Asked::Open {
                findings,
                script_files: Vec::new(),
                asked_at: whole[12].ts,
                about_keys: true,
                reviewed: None,
            }
        );
    }

    #[test]
    fn a_yes_to_a_credential_answers_no_question_about_the_command_that_was_open_before_it() {
        let mut record = boundary_record_through(12);
        let about_the_command = record[12].entry.clone();
        let mut about_the_key = about_the_command.clone();
        let Entry::ApprovalRequested {
            call_id, question, ..
        } = &mut about_the_key
        else {
            panic!("line 12 asks about call_3");
        };
        *question = Question::Keys {
            names: vec!["EX_KEY".to_owned()],
            servers: BTreeMap::new(),
        };
        let yes = Entry::ApprovalDecided {
            call_id: call_id.clone(),
            decision: Decision::Allowed,
            decided_by: DecidedBy::Person,
            waited_ms: 0,
            editor: None,
        };
        add(&mut record, about_the_key);
        add(&mut record, yes.clone());
        assert_eq!(asked_after(&record), Asked::Nothing);
        add(&mut record, about_the_command);
        assert!(matches!(
            asked_after(&record),
            Asked::Open {
                about_keys: false,
                ..
            }
        ));
        add(&mut record, yes);
        assert_eq!(
            asked_after(&record),
            Asked::Allowed(Shown {
                findings: call_3_findings(),
                script_files: call_3_script_files(),
            })
        );
    }

    /// Adds `entry` to `record`, at the time of its last line.
    fn add(record: &mut Vec<Line>, entry: Entry) {
        let last = record.last().unwrap().clone();
        record.push(Line {
            seq: last.seq + 1,
            parent: Some(last.seq),
            ts: last.ts,
            entry,
        });
    }

    #[test]
    fn a_question_with_no_decision_is_left_open_with_its_findings() {
        // Asked, and asked then reviewed, each with nothing after it.
        for last_seq in [12, 13] {
            let record = boundary_record_through(last_seq);
            assert_eq!(
                asked_after(&record),
                Asked::Open {
                    findings: call_3_findings(),
                    script_files: call_3_script_files(),
                    asked_at: record[12].ts,
                    about_keys: false,
                    reviewed: (last_seq == 13).then_some(crate::approval::ReviewAnswer::Deny),
                },
                "after line {last_seq}"
            );
        }
    }

    #[test]
    fn of_two_questions_about_a_call_the_last_one_counts() {
        // The first one asked, and asked and reviewed.
        for last_seq in [12, 13] {
            let entries = |last_seq| {
                let record = boundary_record_through(last_seq);
                record.into_iter().map(|line| line.entry)
            };
            let again: Vec<Entry> = entries(last_seq).chain(entries(12).skip(12)).collect();
            let answered: Vec<Entry> = entries(last_seq).chain(entries(14).skip(12)).collect();
            let asked = asked_after(&lines(again));
            assert!(
                matches!(&asked, Asked::Open { reviewed: None, findings, .. }
                    if *findings == call_3_findings()),
                "{asked:?}"
            );
            let refused = asked_after(&lines(answered));
            assert!(matches!(refused, Asked::Refused { .. }), "{refused:?}");
        }
    }

    #[test]
    fn a_call_refused_without_a_result_is_left_to_get_its_result() {
        assert_eq!(
            asked_after(&boundary_record_through(14)),
            Asked::Refused {
                findings: call_3_findings(),
                decided_by: DecidedBy::Reviewer,
            }
        );
    }

    fn decision_for(call_id: &str, decision: Decision) -> ResumeDecision {
        ResumeDecision {
            call_id: call_id.to_owned(),
            decision,
        }
    }

    #[test]
    fn a_resume_decision_answers_only_the_open_question() {
        let open = || next_step(&boundary_record_through(12), None).unwrap();

        let mut step = open();
        answer_open_question(
            &mut step,
            Some(decision_for("call_3", Decision::Refused)),
            WhenAsked::Wait,
        )
        .unwrap();
        let Step::CloseCalls { not_started, .. } = step else {
            panic!("{step:?}");
        };
        assert_eq!(
            not_started[0].asked,
            Asked::AnsweredOnResume {
                findings: call_3_findings(),
                script_files: call_3_script_files(),
                asked_at: boundary_record_through(12)[12].ts,
                about_keys: false,
                decided: (Decision::Refused, DecidedBy::ResumeFlag),
            }
        );

        let waiting = answer_open_question(&mut open(), None, WhenAsked::Wait);
        assert!(
            matches!(&waiting, Err(SessionError::WaitingForDecision { call_id, finding })
                if call_id == "call_3"
                    && finding == "matches the user's rule to ask first (`make deploy`), and it uses the credential DEPLOY_TOKEN itself"),
            "{waiting:?}"
        );

        let wrong_call = answer_open_question(
            &mut open(),
            Some(decision_for("call_2", Decision::Allowed)),
            WhenAsked::Wait,
        );
        assert!(
            matches!(&wrong_call, Err(SessionError::DecisionDoesNotFit { problem })
                if problem == "the question waits on call call_3, not call_2"),
            "{wrong_call:?}"
        );
    }

    #[test]
    fn the_refuse_and_allow_settings_answer_an_open_question_with_no_decision() {
        for (when_asked, decided) in [
            (
                WhenAsked::Refuse,
                (Decision::Refused, DecidedBy::RefuseSetting),
            ),
            (
                WhenAsked::Allow,
                (Decision::Allowed, DecidedBy::AllowSetting),
            ),
        ] {
            let record = boundary_record_through(12);
            let mut step = next_step(&record, None).unwrap();
            answer_open_question(&mut step, None, when_asked).unwrap();
            let Step::CloseCalls { not_started, .. } = step else {
                panic!("{step:?}");
            };
            assert_eq!(
                not_started[0].asked,
                Asked::AnsweredOnResume {
                    findings: call_3_findings(),
                    script_files: call_3_script_files(),
                    asked_at: record[12].ts,
                    about_keys: false,
                    decided,
                }
            );
        }
    }

    #[test]
    fn a_resume_decision_with_no_open_question_is_refused() {
        let mut answered = next_step(&boundary_record_through(15), None).unwrap();
        let refused = answer_open_question(
            &mut answered,
            Some(decision_for("call_3", Decision::Allowed)),
            WhenAsked::Wait,
        );
        assert!(
            matches!(&refused, Err(SessionError::DecisionDoesNotFit { problem })
                if problem == "no question waits for a decision, so call call_3 can't be answered"),
            "{refused:?}"
        );
        let mut closed = next_step(&boundary_record_through(15), None).unwrap();
        answer_open_question(&mut closed, None, WhenAsked::Wait).unwrap();
    }

    #[test]
    fn a_call_allowed_before_it_started_is_run_and_a_refused_one_with_a_result_is_done() {
        let mut record = boundary_record_through(14);
        let Entry::ApprovalDecided { decision, .. } = &mut record[14].entry else {
            panic!("line 14 is {:?}", record[14].entry);
        };
        *decision = Decision::Allowed;
        let step = next_step(&record, None).unwrap();
        let Step::CloseCalls {
            in_doubt: None,
            not_started,
            ..
        } = step
        else {
            panic!("{step:?}");
        };
        assert_eq!(not_started.len(), 1);
        assert_eq!(not_started[0].call.id, "call_3");
        assert_eq!(
            not_started[0].asked,
            Asked::Allowed(Shown {
                findings: call_3_findings(),
                script_files: call_3_script_files()
            })
        );

        let step = next_step(&boundary_record_through(15), None).unwrap();
        assert!(
            matches!(&step, Step::CloseCalls { in_doubt: None, not_started, .. } if not_started.is_empty()),
            "{step:?}"
        );
    }

    #[test]
    fn a_tool_is_needed_from_the_yes_to_a_call_until_it_begins_or_ends() {
        let asked = |name: &str| Entry::ApprovalRequested {
            call_id: "call_1".to_owned(),
            input_sha256: "a".repeat(64),
            question: Question::ToolCall {
                name: name.to_owned(),
                server: None,
                findings: Vec::new(),
            },
        };
        let said = |call_id: &str, decision| Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by: DecidedBy::Person,
            waited_ms: 5,
            editor: None,
        };
        let begun = || {
            let entry = json!({
                "type": "tool_call_started",
                "call_id": "call_1",
                "name": "push",
                "input": {},
                "before_sha256": null,
                "after_sha256": null
            });
            serde_json::from_value::<Entry>(entry).unwrap()
        };
        let waits = |entries: Vec<Entry>, given: Option<(&str, Decision)>| {
            let lines: Vec<Line> = (0..)
                .zip(entries)
                .map(|(seq, entry): (u64, _)| Line {
                    seq,
                    parent: seq.checked_sub(1),
                    ts: "2027-01-10T09:00:00Z".parse().unwrap(),
                    entry,
                })
                .collect();
            let given = given.map(|(call_id, decision)| ResumeDecision {
                call_id: call_id.to_owned(),
                decision,
            });
            allows_an_open_call("push", &lines, given.as_ref())
        };
        let (yes, no) = (Decision::Allowed, Decision::Refused);
        let push = || asked("push");

        assert!(waits(vec![push()], Some(("call_1", yes))));
        assert!(waits(vec![push(), said("call_1", yes)], None));
        // An earlier call of another reply can have had the same id.
        let again = vec![push(), said("call_1", yes), begun(), push()];
        assert!(waits(again, Some(("call_1", yes))));

        assert!(!waits(vec![push()], None));
        assert!(!waits(vec![push()], Some(("call_1", no))));
        assert!(!waits(vec![push()], Some(("call_2", yes))));
        assert!(!waits(vec![push(), said("call_1", no)], None));
        assert!(!waits(vec![push(), said("call_2", yes)], None));
        assert!(!waits(vec![push(), said("call_1", yes), begun()], None));
        let ended =
            crate::session::finished("call_1".to_owned(), ToolStatus::Failed, String::new());
        assert!(!waits(vec![push(), said("call_1", yes), ended], None));
        assert!(!waits(vec![asked("other"), said("call_1", yes)], None));
    }

    #[test]
    fn a_question_a_resume_found_no_need_for_leaves_the_call_to_go_on() {
        let started = || {
            serde_json::from_value(serde_json::json!({
                "type": "tool_call_started", "call_id": "call_3", "name": "shell",
                "input": {"command": "ls"},
            }))
            .expect("the line is one of a record")
        };
        // Asked, and asked then reviewed. Then the command ran.
        for last_seq in [12, 13] {
            let record = boundary_record_through(last_seq);
            let entries = record.into_iter().map(|line| line.entry);
            let record = lines(entries.chain([started()]).collect());
            let step = next_step(&record, None);
            assert!(
                matches!(
                    &step,
                    Ok(Step::CloseCalls {
                        in_doubt: Some(_),
                        ..
                    })
                ),
                "{step:?}"
            );
        }
        // Or it got its result at once.
        let mut record = boundary_record_through(15);
        record.remove(14);
        let record = lines(record.into_iter().map(|line| line.entry).collect());
        let step = next_step(&record, None);
        assert!(step.is_ok(), "{step:?}");
    }

    #[test]
    fn a_question_followed_by_another_calls_line_does_not_fit() {
        let mut record = boundary_record_through(15);
        record.remove(14);
        let Entry::ToolCallFinished { call_id, .. } = &mut record[14].entry else {
            panic!("line 15 is {:?}", record[14].entry);
        };
        *call_id = "call_9".to_owned();
        let record = lines(record.into_iter().map(|line| line.entry).collect());
        let refused = next_step(&record, None);
        assert!(
            matches!(refused, Err(SessionError::RecordDoesNotFit { .. })),
            "{refused:?}"
        );
        // A decision for another call does not answer this one.
        let mut record = boundary_record_through(15);
        let Entry::ApprovalDecided { call_id, .. } = &mut record[14].entry else {
            panic!("line 14 is {:?}", record[14].entry);
        };
        *call_id = "call_9".to_owned();
        let refused = next_step(&record, None);
        assert!(
            matches!(refused, Err(SessionError::RecordDoesNotFit { .. })),
            "{refused:?}"
        );
        // Nor is another call's open question this call's.
        let mut record = boundary_record_through(12);
        let Entry::ApprovalRequested { call_id, .. } = &mut record[12].entry else {
            panic!("line 12 is {:?}", record[12].entry);
        };
        *call_id = "call_9".to_owned();
        let refused = next_step(&record, None);
        assert!(
            matches!(refused, Err(SessionError::RecordDoesNotFit { .. })),
            "{refused:?}"
        );
    }
}
