//! A session: the loop that sends the conversation to the model, runs the tools it asks for and
//! writes every step to the record, until something ends the prompt.

mod added_call;
mod advice;
mod checking;
mod compacting;
mod file_keeper;
mod folder_question;
mod helper_call;
mod hook_run;
mod hooks_after;
mod hooks_before;
mod inspecting;
mod job_call;
mod kept_work;
pub(crate) mod key_question;
mod masked_line;
mod outside_call;
mod push_call;
mod rewinding;
mod session_jobs;
mod side_by_side;
mod title_calls;
mod viewed_call;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::{Future, pending};
use std::ops::ControlFlow;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::mpsc::{self, Receiver, Sender, UnboundedSender};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

pub use self::file_keeper::{FileKeeper, KeptMessage, MessagePart};
pub use self::inspecting::inspect;
use self::session_jobs::{
    OthersPorts, SessionJobs, Starts, call_of_job, calls_of_jobs_not_looked_after,
    jobs_without_an_end,
};
use crate::active_path::active_path;
use crate::added_tool::{
    AddedTool, CUT_OFF_BY_A_STOP, MAY_HAVE_BEEN_DONE, OwnTool, SAFE_TO_REPEAT, ToolRunner,
};
use crate::approval::{
    DecidedBy, Decision, Finding, NoAnswerReason, Question, ReviewAnswer, ScriptFile, SettledBy,
    still_opens,
};
use crate::boundary::{Boundary, BoundaryReviewer};
use crate::call_gate::{
    CallGate, Earlier, GateStep, REFUSED_LOSS_NOT_SHOWN, REFUSED_SCRIPTS_UNREAD, findings_text,
    refused_command, refused_tool_call, scripts_changed,
};
use crate::changed_profile::{ChangedProfile, profile_now};
use crate::checkpoint_store::difference::SnapshotPair;
use crate::checkpoint_store::snapshot::SnapshotProgress;
use crate::checkpoint_store::store_summary::StoreSummary;
use crate::checkpoints::CheckpointFailure;
use crate::clearing::batch_before_turn;
use crate::clock::Clock;
use crate::compaction::{can_shorten, largest_after_compaction, most_conversation_tokens};
use crate::context::{ContextError, build_request, request_sha256};
use crate::credential_files::CredentialFiles;
use crate::cut_off_text;
use crate::earlier_no::{REFUSED_BEFORE, RefusedHosts, was_just_refused, without_refused_hosts};
use crate::event::{EndReason, Entry, Guard, Line, SessionChange, SwitchedHook, ToolStatus};
use crate::explorer::EXPLORE;
use crate::extensions::{Extensions, SetHook};
use crate::finish_check::{self, FINISH_CHECK_TEXT};
use crate::first_key_use::shown_keys_cover;
use crate::gate_environment::GateEnvironment;
use crate::grant::{Grants, Mask, Terms};
use crate::helper::{Helper, SharedModel};
use crate::history_loss::history_losses;
use crate::hook::Hook;
use crate::job_ending::JobEnding;
use crate::job_input::ports_of_a_start;
use crate::job_texts::{NO_LIMIT_LINE, on_a_new_line, unknown_ports_line};
use crate::limits::{Limits, Used};
use crate::listed_keys::ListedKeys;
use crate::live_copy::{CopyState, SnapshotNeeds};
use crate::manifest::{BuildInfo, Manifest, ManifestError, Mode, ProfileDefaults, PromptFacts};
use crate::model::{
    DeltaSink, ModelClient, ModelFailure, ModelProgress, ModelReply, ModelRequest, Usage,
};
use crate::nested_git::GitFindings;
use crate::open_folders::CLOSED_AS_TOO_SLOW_LINE;
use crate::person_at::PersonAt;
use crate::picture::load_pictures;
use crate::picture_clearing::pictures_to_clear;
use crate::policy::Policy;
use crate::profile::{ContextSettings, Profile};
use crate::project_instructions;
use crate::proxy::keys_in_use::Pushes;
use crate::proxy::public_hosts::PublicHosts;
use crate::receipt::{FilesUntouched, Receipt};
use crate::record::{Record, RecordError};
use crate::refused_hosts::{allowed_hosts_line, hosts_refused_before_line, hosts_to_ask_about};
use crate::reply_reminder::{Unusable, end_at_last_reply, had_its_reminders};
use crate::resume::{InDoubt, Step, answer_open_question, last_prompt_number};
use crate::retry::{MAX_ATTEMPTS, retry_wait, spread_permille};
use crate::reviewer::{
    Fallback, REVIEW_TIME, ReviewFacts, Reviewer, no_answer, quoted_answer, review_request,
    reviewer_retired, scripts_for_review,
};
use crate::rewind::differences::FileDifferences;
use crate::rewind::session_changes::SessionChanges;
use crate::rewind::{PlannedFiles, RewindRefused, RewindTo};
use crate::sandbox::session_sandbox::SessionSandbox;
use crate::sandbox_setting::SandboxSetting;
use crate::script_file::named_script_files;
use crate::session::hooks_before::HookVerdict;
use crate::session::masked_line::{mask_question, masked_line};
use crate::session::title_calls::TitleCalls;
use crate::session_boundary::session_boundary;
use crate::session_checkpoints::{CheckpointSetup, SessionCheckpoints};
use crate::sha256::sha256_hex;
use crate::tool::edit::EditInput;
use crate::tool::edit_step::{EditReply, EditRequest, EditStep};
use crate::tool::live_output::{Dropped, LiveOutput, Piece};
use crate::tool::output_file::{OutputFolder, OutputLimits};
use crate::tool::script_read::ReadScript;
use crate::tool::shell::{Ending, Shell, ShellRun, TimeLimit, is_a_slow_look, was_a_slow_undo};
use crate::tool_call::{Call, Checked, calls};
use crate::tool_word::ToolWord;
use crate::totals::{cost_usd, helper_totals, prompt_and_session_totals};
use crate::used_words::WordsCount;
use crate::user_check::check_now;
use crate::view_input::VIEW;
use crate::when_asked::WhenAsked;
use crate::workspace_loss::{WorkspaceLoss, findings_of, links_followed, workspace_losses};
use crate::workspace_path::WorkspacePath;

/// How long the snapshot after a call may take when the prompt's time is over or nearly so. A
/// command that ran out of time is one a user may well want undone.
const SNAPSHOT_GRACE: Duration = Duration::from_secs(10);

/// What the snapshot after the last jobs of a process needs, and how long it can take.
fn last_snapshot() -> (SnapshotNeeds<'static>, Duration) {
    (
        SnapshotNeeds::of_a_call(&[], SNAPSHOT_GRACE),
        SNAPSHOT_GRACE,
    )
}

/// How many events wait for a slow client before the loop waits for it.
const EVENT_BUFFER: usize = 64;

/// How many commands wait for the loop before a sender waits.
const COMMAND_BUFFER: usize = 8;

/// How many pieces of a running command's output wait for the session to pass them on before
/// more are dropped. The session takes them between its other steps, so a few are enough.
const LIVE_OUTPUT_ROOM: usize = 16;

/// How long after a process takes a session on every command that an earlier one left running has
/// ended: the watchdog gives a command 2 seconds before it kills it.
const LEFT_COMMAND_ENDS_WITHIN: Duration = Duration::from_secs(3);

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
    /// What Halter filled in the profile from a catalog of models, for the record.
    pub profile_defaults: Option<ProfileDefaults>,
    /// Which sandbox holds the commands.
    pub sandbox: SandboxSetting,
    /// Who answers a call that needs a decision, until a resume sets another.
    pub when_asked: WhenAsked,
    /// Whether a command that Halter can't read is refused, like any other question, when `when_asked` refuses.
    /// It runs otherwise.
    pub refuses_unreadable: bool,
    /// The policy read for the workspace, which line 0 records with the sandbox.
    pub policy: Policy,
    /// The names of the variables in Halter's environment, which line 0 records as passed to
    /// commands or held back.
    pub environment_names: Vec<String>,
    /// The values in Halter's environment of the variables the gate reads. In the `os`
    /// setting the gate reads only those the sandbox passes on to commands.
    pub gate_environment: GateEnvironment,
    /// The sandbox that runs the commands in the `os` setting, already checked. The `outside`
    /// setting leaves it unused.
    pub os_sandbox: Option<SessionSandbox>,
    /// The credential files found in the workspace, which line 0 lists.
    pub credential_files: CredentialFiles,
    /// Whether this process takes checkpoints of the workspace, which line 0 records.
    pub checkpoints: CheckpointSetup,
    /// What the session has beyond the two built-in tools, as line 0 records it. The `outside`
    /// setting leaves it and `added_tools` out, since a command there could write to what the
    /// user approved them by.
    pub extensions: Option<Extensions>,
    /// The tools the model is offered after the shell and the edit tool.
    pub added_tools: Vec<AddedTool>,
    /// The hooks, in the order they run. The `outside` setting leaves them out too.
    pub hooks: Vec<Hook>,
    /// Where a person answers while the session stays open. A session of one prompt has nobody.
    pub person: PersonAt,
    /// Whether the model is offered the tool that runs commands in the background. The `outside`
    /// setting leaves it out, since nothing there holds a job.
    pub job_tool: bool,
    /// The command that tells good work from bad, if the user named one. Only `start` uses it: a
    /// session that stays open is given one with a `Change`.
    pub check: Option<String>,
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
    /// How far a model on this machine is with the call that runs, before its reply begins. It is
    /// for watching only and never recorded.
    ModelProgress(ModelProgress),
    /// Output from a running command as it arrives, for watching only.
    ///
    /// It is never recorded: the call's `tool_call_finished` line holds what the model reads. A
    /// piece never ends part way through a character. When the client falls behind, pieces are
    /// dropped rather than holding the command up, and the next piece that arrives says how
    /// many bytes were skipped.
    ToolOutput {
        /// The `seq` of the call's `tool_call_started` line, or of the `check_started` line.
        call_seq: u64,
        /// The output that arrived.
        text: String,
        /// How many bytes of output were dropped just before this piece.
        bytes_skipped: u64,
    },
    /// How far a snapshot with many files to store is, such as a project's first one. A call
    /// waits for it. When the client falls behind, some of these are dropped.
    CheckpointProgress(SnapshotProgress),
    /// How far the copy of the workspace is that is made in the background. Snapshots cover what
    /// it holds.
    ///
    /// Only a session that stays open sends it, and only where the system tells what changes in
    /// the workspace: at its start, and a few times a second while the copy goes on. None once the
    /// system tells that no more, since each snapshot is of the whole workspace then.
    WorkspaceCopy(Option<CopyState>),
    /// What the project's checkpoint store holds as the last snapshot left it, or why that one
    /// could not be taken. None when the snapshot was taken and the store can't be looked at.
    ///
    /// Only a session that stays open sends it: after its first snapshot, once the store is tidied,
    /// after a prompt or a rewind that took snapshots, and at once when snapshots stop working or
    /// work again. A snapshot the user stopped is not told of, and the one before it counts as the
    /// last.
    CheckpointStore(Result<Option<Box<StoreSummary>>, CheckpointFailure>),
    /// What a rewind would do, as `Command::PreviewRewind` asked.
    RewindPreview {
        /// The rewind.
        to: RewindTo,
        /// The receipt it leaves when every path goes as planned.
        receipt: Box<Receipt>,
    },
    /// What a rewind would change in each file, as `Command::ReadDifferences` asked, or why the
    /// checkpoint store could not be read.
    RewindDifferences {
        /// The rewind.
        to: RewindTo,
        /// The files it would put back.
        differences: Result<Box<FileDifferences>, CheckpointFailure>,
    },
    /// What the session has changed in its workspace, as `Command::ReadChanges` asked, or why
    /// that can't be told.
    Changes(Result<Box<SessionChanges>, FilesUntouched>),
    /// The notes that `Command::WriteNotesFor` asked for are written, or there are none to come.
    NotesDone,
    /// How many model calls a helper that runs has started so far. When the client falls behind, some of these
    /// are dropped. It is for watching only and never recorded.
    HelperProgress {
        /// The helper's number.
        helper: u32,
        /// How many model calls it has started.
        calls: u32,
    },
    /// The inspection that `Command::Inspect` asked for is over. An `inspected` line comes before it
    /// when the inspector started.
    InspectionDone(InspectionEnd),
    /// Why a rewind that a command asked for was not done, or can't be.
    RewindRefused {
        /// The rewind.
        to: RewindTo,
        /// Why not.
        why: RewindRefused,
    },
}

/// What came of an inspection that a client asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum InspectionEnd {
    /// The inspector started, and ended as this says. Only as completed was all of the work tried.
    Ended {
        /// Why the inspector's conversation ended.
        end: EndReason,
        /// Why the inspector was given no diff of what the session changed, when it was not.
        no_diff: Option<FilesUntouched>,
    },
    /// It was stopped before the inspector started, and has no line.
    Stopped {
        /// What stopped it.
        end: EndReason,
    },
    /// It never began.
    NotStarted {
        /// Why, as a sentence for the user.
        why: String,
    },
}

/// What a client may ask of a session.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Add a message from the user.
    ///
    /// While a prompt runs, it is written to the record at once as a `user_message` line, and
    /// the model sees it at the prompt's next model call, after the results of the calls running
    /// when it came. A prompt that would end as completed with such a message unseen takes one
    /// more turn instead. A session that stays open starts its next prompt with a message that
    /// comes while no prompt runs. With a prompt that was cut off waiting, the message joins
    /// that prompt and carries it on, or starts the next one when only the prompt's last line
    /// was missing.
    Message(String),
    /// Add a message from the user with pictures and PDFs. It does what `Message` does. The session's
    /// `FileKeeper` makes it.
    MessageWithFiles(KeptMessage),
    /// End the prompt now. A model call is dropped, a running command is stopped and its call
    /// ends as cancelled, the calls after it end as not run, and the prompt ends as cancelled.
    /// A prompt that was cut off and waits for the person ends the same way, and nothing more of
    /// it runs. A cancel that comes while no prompt runs or waits is dropped.
    Cancel,
    /// Carry on the prompt that was cut off, which a session opened from its record waits with.
    /// It is dropped when no such prompt waits.
    CarryOn,
    /// End the session: a running prompt is cancelled first. For a one-prompt session this is
    /// the same as a cancel. A prompt that was cut off and still waits is left as it is, for the
    /// next resume.
    Close,
    /// Answer the open question about the call with this id, which an `approval_requested`
    /// line asked. An answer for any other call, or while no question is open, is dropped, so
    /// a late answer can't approve a later call.
    Decide {
        /// The call the question is about.
        call_id: String,
        /// Run it once, or don't run it.
        decision: Decision,
    },
    /// Refuse the call of the open question about the call with this id this one time, since the person
    /// closed it or their editor could not ask it. They may be asked the same again. It is dropped where
    /// an answer would be.
    LeaveUnanswered {
        /// The call the question is about.
        call_id: String,
    },
    /// Take the older turns out of the model's view before its next turn, however far under its limit
    /// the session is. A `compacted` line answers it. With no older turn to take out by then, nothing
    /// happens. One that comes while a prompt runs acts in that prompt, and else in the next one of
    /// this process. When a cancel or a cap stops it, it acts in the prompt after that.
    Compact {
        /// What the model is asked to keep in its notes, in the user's words.
        keep: Option<String>,
    },
    /// Have this inspector try what the session did so far against what the user asked for, and write
    /// what it showed. `InspectionDone` answers it.
    ///
    /// It counts as no prompt, and the session's model is never told of it. What the inspector changes
    /// in the workspace is put back. Its cost counts as the session's, and stops at the session's cap.
    /// A message that comes meanwhile starts the next prompt once it has ended, and a cancel stops it.
    /// It is dropped while a prompt runs or waits. No command may see the key of the inspector's model,
    /// so its variable has to be one of those the session was started to hide.
    Inspect(Box<Helper>),
    /// Have the model write its notes for the change to this profile that is about to come, when the
    /// change will take older turns out of the model's view. A compaction after it then uses them. A
    /// `NotesDone` answers it, once the `notes_written` line of a call is on disk. There is no call
    /// when the change takes no turn out, when notes wait to be used already, when the conversation is
    /// too long for the model of now or when a cap on the cost is reached.
    ///
    /// It is dropped while a prompt runs or was cut off. A cancel stops the call, and any other command
    /// that comes meanwhile waits for its end.
    WriteNotesFor(Box<ChangedProfile>),
    /// Have this model write titles for the parts of the work from now on, or none when it is to stop.
    ///
    /// The model is called beside the work, once about every six steps and once more when a prompt has
    /// ended as completed. A `part_titled` line says how each call ended. It costs what it costs in the
    /// session's totals, and no call starts once a cap is reached. The model that works is never told of
    /// it, and nothing waits for it. A close stops a call that runs, and so does the end of a session of
    /// one prompt. A failed call is not tried again, and after three in a row a prompt goes on without
    /// titles.
    TitleParts(Option<SharedModel>),
    /// Say what a rewind would do, and do none of it. A `RewindPreview` or a `RewindRefused`
    /// answers it. It is dropped while a prompt runs.
    PreviewRewind(RewindTo),
    /// Say what the rewind that was last previewed would change in each file, as the preview found
    /// the workspace. A `RewindDifferences` answers it. It is dropped while a prompt runs, and
    /// when this is not the rewind last previewed or that one touches no files.
    ReadDifferences(RewindTo),
    /// Say what the session has changed in its workspace, up to the workspace as it is now. A
    /// `Changes` answers it, and no file changes. It is dropped while a prompt runs.
    ReadChanges,
    /// Write to the record what the person changed. Hosts have been let through or stopped by
    /// `PublicHosts` already. A `session_changed` line answers it at once, also while a prompt runs
    /// or a question is open. It holds no `profile`, since
    /// another model needs the session opened again: `StoppedSession::change_profile` writes that
    /// change, and a `Change` with one is a bug that panics.
    Change(SessionChange),
    /// Take the session back to an earlier line. Its `rewind_started` and `rewound` lines answer
    /// it, or a `RewindRefused`. With a prompt that was cut off waiting, that prompt first ends
    /// as a `Cancel` ends it, unless the line is not one to go back to. It is dropped while a
    /// prompt runs.
    Rewind(RewindTo),
    /// Stop everything in the background job with this number. Its `job_ended` line, which says that
    /// the user stopped it, answers it once nothing of it is left. It works at any time, and also
    /// ends a wait for that job. One that is paused for a command the user approved is stopped as
    /// soon as that command has ended. It is dropped when no such job runs.
    StopJob(u32),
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
    /// The session runs its commands in the `os` setting and was given no sandbox to run them
    /// in.
    #[error("the os setting needs a sandbox, and none was set up")]
    NoSandbox,
    /// The session is set to `review` and was given no reviewer.
    #[error("the review setting needs a reviewer, and none was set up")]
    NoReviewer,
    /// The inspector of an inspection could not start. Nothing of it is in the record.
    #[error("{why}")]
    InspectorNotStarted {
        /// Why not, as a sentence.
        why: String,
    },
    /// The session was an inspection. The work it was about can be inspected again.
    #[error(
        "the session was an inspection, which can't be carried on; start it again. If it was cut \
         off, files that it changed may still be changed"
    )]
    WasInspection,
    /// A gated call waits for a person who answers later. The question is the record's last
    /// line and the prompt has not ended, so a resume that carries the decision goes on.
    #[error("call {call_id} waits for a decision: it {finding}")]
    WaitingForDecision {
        /// The call the question is about.
        call_id: String,
        /// What the gate found, in the words a refused call's result uses.
        finding: String,
    },
    /// A resume was given a decision that does not answer the question the record waits on.
    #[error("the decision does not fit the session: {problem}")]
    DecisionDoesNotFit {
        /// What does not fit.
        problem: String,
    },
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

/// A session that stays open and takes prompts one after another.
///
/// Dropping it stops the session at once, as dropping a `SessionHandle` does.
#[derive(Debug)]
pub struct OpenSessionHandle {
    /// Everything the session does, in order, over all its prompts. It closes once the session
    /// has ended.
    pub events: Receiver<Event>,
    /// Where a client sends prompts, messages, cancels and the close.
    pub commands: Sender<Command>,
    /// Saves the files that go with a message.
    pub files: FileKeeper,
    // Taken only by `finish`, which consumes the handle.
    task: Option<JoinHandle<Result<(), SessionError>>>,
}

impl OpenSessionHandle {
    /// Waits for the session to end, after a `Close` or once every sender of commands is gone.
    ///
    /// The handle's own sender goes first, so with no other sender left the session ends once
    /// its running prompt has. Events not yet read are dropped, so read them first. An `Err`
    /// means the session stopped part way, and the record ends where it stopped.
    ///
    /// # Panics
    ///
    /// When the session's task panicked, which is a bug in Halter, the panic carries on here.
    pub async fn finish(mut self) -> Result<(), SessionError> {
        // A sender to a channel nobody reads takes the place of the handle's own, which is
        // dropped here.
        drop(std::mem::replace(&mut self.commands, mpsc::channel(1).0));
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

impl Drop for OpenSessionHandle {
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
    mut setup: SessionSetup<C>,
    prompt: String,
    model: M,
    reviewer: Option<Reviewer<M>>,
) -> Result<SessionHandle, SessionError>
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
{
    let check = setup.check.take();
    let (parts, first_line) = create(setup, Mode::Headless, model, reviewer, &[])?;
    Ok(spawn(parts, move |mut session| async move {
        session.announce(first_line).await;
        let ended = session.run_first_prompt(prompt, check).await;
        session.close_jobs(ended).await
    }))
}

/// Starts a new session that stays open, in a task of its own. It waits for its first prompt.
///
/// A caller can rely on this:
/// - Line 0 says the session is interactive. When this returns `Ok`, the session's folder and
///   line 0 are on disk, and anything wrong with the setup is an `Err` before anything is
///   created.
/// - A `Message` while no prompt runs starts the next prompt with its text. Each prompt writes
///   the lines a one-prompt session writes, from `prompt_started` to `prompt_ended`, so the
///   record reads like a run and its resumes, without `session_resumed` lines.
/// - A `Cancel` while no prompt runs is dropped, so a late one cannot cancel the next prompt.
/// - `Close` ends the session once a running prompt has ended as cancelled, and so does the
///   last sender of commands going away while no prompt runs.
/// - Everything `start` promises about events, tool calls and messages holds for every prompt.
///
/// # Panics
///
/// When called outside a Tokio runtime, as `tokio::spawn` does.
pub fn open<C, M>(
    setup: SessionSetup<C>,
    model: M,
    reviewer: Option<Reviewer<M>>,
) -> Result<OpenSessionHandle, SessionError>
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
{
    let (parts, first_line) = create(setup, Mode::Interactive, model, reviewer, &[])?;
    Ok(spawn_open(parts, move |mut session| async move {
        session.announce(first_line).await;
        let ended = session.serve().await;
        session.close_jobs(ended).await
    }))
}

/// Checks a new session's setup and creates its folder and line 0, in the given mode. No command sees
/// the variables in `other_keys`, nor the keys the session itself knows of.
fn create<C: Clock, M>(
    setup: SessionSetup<C>,
    mode: Mode,
    model: M,
    reviewer: Option<Reviewer<M>>,
    other_keys: &[String],
) -> Result<(Parts<C, M>, Line), SessionError> {
    let workspace = workspace_folder(&setup.workspace)?;
    let public_hosts = setup.os_sandbox.as_ref().map(SessionSandbox::public_hosts);
    let review = review_setup(
        setup.when_asked,
        setup.sandbox,
        &setup.policy,
        public_hosts,
        reviewer,
    )?;
    let workspace_text = workspace.to_str().ok_or_else(|| SessionError::Workspace {
        path: setup.workspace,
        problem: "its path is not valid UTF-8".to_owned(),
    })?;
    let finish_check = mode == Mode::Headless && checks_finish(&setup.profile);
    let added_tools = added_tools_in(setup.sandbox, setup.added_tools);
    let own_key = setup.profile.model.api_key_env.iter();
    let keys = own_key.chain(other_keys).cloned().collect();
    let hidden_env = hidden_keys(keys, review.as_ref(), &added_tools);
    let sandbox_facts = setup.os_sandbox.as_ref().map(SessionSandbox::prompt_facts);
    let offers_jobs = setup.job_tool && setup.sandbox == SandboxSetting::Os;
    let facts = PromptFacts {
        credit: setup.policy.credit(),
        has_job_tool: offers_jobs,
        ..with_added_tools(sandbox_facts.unwrap_or_default(), &added_tools)
    };
    let mut manifest = Manifest::new(
        setup.session_id.clone(),
        setup.halter,
        setup.profile,
        setup.limits,
        workspace_text.to_owned(),
        setup.sandbox,
        &facts,
    )?;
    manifest.mode = mode;
    manifest.project_instructions = project_instructions::read(&workspace);
    manifest.profile_defaults = setup.profile_defaults;
    manifest.checkpoints = Some(setup.checkpoints.recorded());
    let sandbox = os_sandbox(setup.sandbox, setup.os_sandbox)?
        .map(|sandbox| sandbox.holding_back(&hidden_env));
    let settings = (setup.sandbox, setup.when_asked);
    let mut gate = session_gate(
        settings,
        &setup.policy,
        &workspace,
        setup.gate_environment,
        sandbox.as_ref(),
    );
    gate.refuses_unreadable = setup.refuses_unreadable;
    let mut boundary = boundary_with_sandbox(
        session_boundary(
            setup.sandbox,
            setup.when_asked,
            &setup.policy,
            &hidden_env,
            &setup.environment_names,
        ),
        sandbox.as_ref(),
    );
    boundary.credential_files = setup.credential_files;
    boundary.reviewer = answering_reviewer(setup.when_asked, review.as_ref(), &manifest.profile);
    manifest.boundary = Some(boundary);
    manifest
        .tools
        .extend(added_tools.iter().map(|tool| tool.spec.clone()));
    manifest.extensions = match setup.sandbox {
        SandboxSetting::Os => setup.extensions,
        SandboxSetting::Outside => None,
    };
    let reads_pictures = manifest.profile.model.reads_pictures;
    let (record, first_line) = Record::create(&setup.sessions_dir, setup.clock.now(), manifest)?;
    let parts = Parts {
        record,
        lines: Vec::new(),
        id: setup.session_id,
        workspace,
        hidden_env,
        sandbox,
        gate,
        limits: setup.limits,
        clock: setup.clock,
        model,
        review,
        finish_check,
        reads_pictures,
        offers_jobs,
        stays_open: mode == Mode::Interactive,
        person: match mode {
            Mode::Interactive => setup.person,
            Mode::Headless | Mode::Inspection => PersonAt::Nowhere,
        },
        started: first_line.ts,
        checkpoints: setup.checkpoints,
        added_tools,
        hooks: hooks_in(setup.sandbox, setup.hooks),
        allowed_hosts: Some(Vec::new()),
        started_by: None,
    };
    Ok((parts, first_line))
}

/// `facts` with what the prompt says of `added_tools`.
fn with_added_tools(facts: PromptFacts, added_tools: &[AddedTool]) -> PromptFacts {
    PromptFacts {
        has_added_tools: added_tools.iter().any(|tool| tool.spec.name != EXPLORE),
        has_explorer: added_tools.iter().any(|tool| tool.spec.name == EXPLORE),
        ..facts
    }
}

/// Whether the profile turns the finish check on.
pub(crate) fn checks_finish(profile: &Profile) -> bool {
    profile.guards.is_some_and(|guards| guards.finish_check)
}

/// The key variables no command may see: the session's own, the reviewer's and those of the helpers
/// that a tool in `added_tools` asks.
pub(crate) fn hidden_keys<M>(
    session_keys: Vec<String>,
    review: Option<&Review<M>>,
    added_tools: &[AddedTool],
) -> Vec<String> {
    let reviewer = review.map(|review| &review.reviewer.profile);
    let helpers = added_tools.iter().filter_map(|tool| match &tool.runner {
        ToolRunner::Helper(helper) => Some(&helper.profile),
        ToolRunner::Tool(_)
        | ToolRunner::Report(_)
        | ToolRunner::Push(_)
        | ToolRunner::Install(_) => None,
    });
    let others = reviewer.into_iter().chain(helpers);
    session_keys
        .into_iter()
        .chain(others.filter_map(|profile| profile.model.api_key_env.clone()))
        .collect()
}

/// The session's reviewer with what it is told a command can reach. A session set to `review`
/// needs a reviewer. Under any other setting it is asked nothing until the person switches to it.
pub(crate) fn review_setup<M>(
    when_asked: WhenAsked,
    sandbox: SandboxSetting,
    policy: &Policy,
    public_hosts: Option<PublicHosts>,
    reviewer: Option<Reviewer<M>>,
) -> Result<Option<Review<M>>, SessionError> {
    if when_asked == WhenAsked::Review && reviewer.is_none() {
        return Err(SessionError::NoReviewer);
    }
    Ok(reviewer.map(|reviewer| Review {
        reviewer,
        allowed_hosts: match sandbox {
            SandboxSetting::Os => Some(policy.allowed_hosts.clone()),
            SandboxSetting::Outside => None,
        },
        public_hosts,
    }))
}

/// The reviewer that answers in a session set to `when_asked`, as its boundary names it.
pub(crate) fn answering_reviewer<M>(
    when_asked: WhenAsked,
    review: Option<&Review<M>>,
    session: &Profile,
) -> Option<BoundaryReviewer> {
    let review = review.filter(|_| when_asked == WhenAsked::Review)?;
    Some(review.reviewer.described(&session.model.id))
}

/// The gate of a session that runs under this policy and these two settings.
pub(crate) fn session_gate(
    (setting, when_asked): (SandboxSetting, WhenAsked),
    policy: &Policy,
    workspace: &Path,
    environment: GateEnvironment,
    sandbox: Option<&SessionSandbox>,
) -> CallGate {
    CallGate {
        sandbox: setting,
        when_asked,
        refuses_unreadable: false,
        rules: policy.rules.clone(),
        workspace: workspace.to_owned(),
        environment: gate_environment(environment, sandbox),
        grants: granted_terms(sandbox),
        keeps_repository_of: None,
    }
}

/// The terms of each credential granted to the session, for the gate. None outside the sandbox.
pub(crate) fn granted_terms(sandbox: Option<&SessionSandbox>) -> BTreeMap<String, Terms> {
    sandbox.map_or_else(BTreeMap::new, |sandbox| sandbox.grants().terms())
}

/// The sandbox a session in `setting` runs its commands in: `given` in the `os` setting, where
/// a missing one is an error, and none in the `outside` setting.
pub(crate) fn os_sandbox(
    setting: SandboxSetting,
    given: Option<SessionSandbox>,
) -> Result<Option<SessionSandbox>, SessionError> {
    match setting {
        SandboxSetting::Os => given.map(Some).ok_or(SessionError::NoSandbox),
        SandboxSetting::Outside => Ok(None),
    }
}

/// The tools beyond the two that a session in `setting` has: `given` in the `os` setting, and
/// only the one that shows files and those that ask a helper in the `outside` setting.
pub(crate) fn added_tools_in(setting: SandboxSetting, given: Vec<AddedTool>) -> Vec<AddedTool> {
    match setting {
        SandboxSetting::Os => given,
        SandboxSetting::Outside => {
            let given = given.into_iter();
            given
                .filter(|tool| matches!(tool.own, Some(OwnTool::View | OwnTool::Helper)))
                .collect()
        }
    }
}

/// The hooks a session in `setting` has: `given` in the `os` setting, and none in the `outside`
/// setting.
pub(crate) fn hooks_in(setting: SandboxSetting, given: Vec<Hook>) -> Vec<Hook> {
    match setting {
        SandboxSetting::Os => given,
        SandboxSetting::Outside => Vec::new(),
    }
}

/// What the gate reads where commands run: `given`, or in a sandbox what it passes on.
pub(crate) fn gate_environment(
    given: GateEnvironment,
    sandbox: Option<&SessionSandbox>,
) -> GateEnvironment {
    sandbox.map_or(given, GateEnvironment::in_sandbox)
}

/// `boundary` with what `sandbox` does written into it, when there is one.
pub(crate) fn boundary_with_sandbox(
    mut boundary: Boundary,
    sandbox: Option<&SessionSandbox>,
) -> Boundary {
    if let Some(sandbox) = sandbox {
        sandbox.describe(&mut boundary);
    }
    boundary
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
    /// The sandbox every command runs in, or none in the `outside` setting.
    pub(crate) sandbox: Option<SessionSandbox>,
    /// What a shell call meets before it runs.
    pub(crate) gate: CallGate,
    pub(crate) limits: Limits,
    pub(crate) clock: C,
    pub(crate) model: M,
    /// The reviewer that answers under `review`, and what it is told a command can reach.
    pub(crate) review: Option<Review<M>>,
    /// Whether the model is asked to check its work before a prompt ends as completed: the
    /// profile turns the guard on and nobody is at the terminal.
    pub(crate) finish_check: bool,
    /// Whether the model reads pictures, or none when nobody has kept.
    pub(crate) reads_pictures: Option<bool>,
    /// Whether the model is offered the job tool.
    pub(crate) offers_jobs: bool,
    /// Whether the session waits for the next prompt once one has ended.
    pub(crate) stays_open: bool,
    /// Where a person answers as the session runs.
    pub(crate) person: PersonAt,
    /// When line 0 was written.
    pub(crate) started: Timestamp,
    /// Whether snapshots of the workspace are taken, or none when the record has no place for
    /// them.
    pub(crate) checkpoints: CheckpointSetup,
    /// The tools beyond the shell and the edit tool that this process has.
    pub(crate) added_tools: Vec<AddedTool>,
    /// The hooks, in the order they run.
    pub(crate) hooks: Vec<Hook>,
    /// The hosts that the user allowed by the record. None for a helper's session, which has those
    /// of the session that started it.
    pub(crate) allowed_hosts: Option<Vec<String>>,
    /// The session that started this one, for a helper's session.
    pub(crate) started_by: Option<StartedBy>,
}

/// The session that started a helper's.
#[derive(Debug, Clone)]
pub(crate) struct StartedBy {
    /// Its id.
    pub(crate) id: String,
    /// The folder that holds its record and those of the other sessions.
    pub(crate) sessions_dir: PathBuf,
}

/// A session's reviewer and what it is told a command can reach.
#[derive(Debug)]
pub(crate) struct Review<M> {
    pub(crate) reviewer: Reviewer<M>,
    /// The policy's hosts, or none in the `outside` setting, where nothing holds a command back.
    pub(crate) allowed_hosts: Option<Vec<String>>,
    /// The policy's public hosts and those the person allowed for the session, as they are now.
    pub(crate) public_hosts: Option<PublicHosts>,
}

impl<M> Review<M> {
    /// Every host a command can reach, or none in the `outside` setting.
    fn reachable_hosts(&self) -> Option<Vec<String>> {
        let mut hosts = self.allowed_hosts.clone()?;
        let public = self.public_hosts.iter();
        let since = public.clone().flat_map(PublicHosts::allowed_in_session);
        for host in public.flat_map(PublicHosts::as_written).chain(since) {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        Some(hosts)
    }
}

/// Starts a one-prompt session's task, which runs `body` on the session, and returns its handle.
pub(crate) fn spawn<C, M, F, Fut>(parts: Parts<C, M>, body: F) -> SessionHandle
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
    F: FnOnce(Session<C, M>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<EndReason, SessionError>> + Send + 'static,
{
    let Spawned {
        events,
        commands,
        task,
        ..
    } = spawn_task(parts, body);
    SessionHandle {
        events,
        commands,
        task: Some(task),
    }
}

/// Starts the task of a session that stays open, which runs `body` on it, and returns its handle.
pub(crate) fn spawn_open<C, M, F, Fut>(parts: Parts<C, M>, body: F) -> OpenSessionHandle
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
    F: FnOnce(Session<C, M>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), SessionError>> + Send + 'static,
{
    let Spawned {
        events,
        commands,
        files,
        task,
    } = spawn_task(parts, |mut session| {
        let mask = session.mask.clone();
        session.checkpoints.keep_telling(&session.clock, mask);
        body(session)
    });
    OpenSessionHandle {
        events,
        commands,
        files,
        task: Some(task),
    }
}

/// A session's task and what a client holds of the session.
struct Spawned<T> {
    events: Receiver<Event>,
    commands: Sender<Command>,
    files: FileKeeper,
    task: JoinHandle<T>,
}

/// Starts a session's task, which runs `body` on the session.
fn spawn_task<C, M, F, Fut, T>(parts: Parts<C, M>, body: F) -> Spawned<T>
where
    C: Clock + Clone + 'static,
    M: ModelClient + Send + Sync + 'static,
    F: FnOnce(Session<C, M>) -> Fut + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let (session, events, commands) = session_and_client(parts);
    let added_tools = session.added_tools.clone();
    let files = session.files.clone();
    let body = body(session);
    let task = tokio::spawn(async move {
        let ended = body.await;
        for tool in added_tools {
            tool.runner.end().await;
        }
        ended
    });
    Spawned {
        events,
        commands,
        files,
        task,
    }
}

/// A session made from its parts, and the two ends a client holds.
///
/// # Panics
///
/// When called outside a Tokio runtime, since the first snapshot starts in the background.
pub(crate) fn session_and_client<C: Clock + Clone + 'static, M: ModelClient>(
    parts: Parts<C, M>,
) -> (Session<C, M>, Receiver<Event>, Sender<Command>) {
    let (events, events_receiver) = mpsc::channel(EVENT_BUFFER);
    let (commands_sender, commands) = mpsc::channel(COMMAND_BUFFER);
    let outputs = OutputFolder::new(parts.record.folder(), OutputLimits::DEFAULT);
    let last_prompt = last_prompt_number(&parts.lines);
    let mask = parts
        .sandbox
        .as_ref()
        .map_or_else(Mask::default, |sandbox| sandbox.mask().clone());
    let files = FileKeeper {
        outputs: outputs.clone(),
        mask: mask.clone(),
        reads_pictures: parts.reads_pictures,
        can_view: parts.added_tools.iter().any(|tool| tool.spec.name == VIEW),
    };
    let given_sandbox = parts
        .sandbox
        .map(|sandbox| sandbox.beside_checkpoints(&parts.checkpoints))
        .map(|sandbox| sandbox.beside_programs(installers(&parts.added_tools)));
    let checkpoints = SessionCheckpoints::start(
        parts.checkpoints,
        parts.id.clone(),
        &parts.clock,
        events.clone(),
    );
    // A helper that only reads could change files through a server that a job runs.
    let sandbox_of_helpers = given_sandbox.clone();
    let sandbox = if parts.offers_jobs {
        given_sandbox.map(SessionSandbox::with_jobs)
    } else {
        given_sandbox
    };
    let snapshots = checkpoints.snapshots().cloned();
    let session = Session {
        checkpoints,
        too_slow_folders: BTreeMap::new(),
        previewed: None,
        log: Log {
            record: parts.record,
            lines: parts.lines,
            events,
            unsent: VecDeque::new(),
            hook_changes: Vec::new(),
        },
        id: parts.id,
        started_by: parts.started_by,
        grants: sandbox
            .as_ref()
            .map_or_else(Grants::default, |sandbox| sandbox.grants().clone()),
        mask,
        files,
        shell: match &sandbox {
            Some(sandbox) => sandbox.shell(parts.workspace.clone(), outputs.clone()),
            None => Shell::new(
                parts.workspace.clone(),
                parts.hidden_env.clone(),
                outputs.clone(),
            ),
        },
        hidden_env: parts.hidden_env,
        sandbox: sandbox_of_helpers,
        gate: parts.gate,
        limits: parts.limits,
        model: parts.model,
        review: parts.review,
        finish_check: parts.finish_check,
        stays_open: parts.stays_open,
        person: parts.person,
        inbox: Inbox {
            jobs: SessionJobs::new(
                sandbox.filter(|_| parts.offers_jobs),
                snapshots,
                parts.workspace.clone(),
                outputs,
                parts.clock.clone(),
            ),
            titles: TitleCalls::default(),
            commands: Commands {
                channel: commands,
                held: VecDeque::new(),
            },
            open: true,
            cancel_waiting: false,
            closing: false,
            open_question: None,
            asked_to_compact: None,
            for_next_prompt: None,
        },
        workspace: parts.workspace,
        prompt: last_prompt,
        prompt_started: Duration::ZERO,
        opened: parts.clock.now(),
        clock: parts.clock,
        started: parts.started,
        added_tools: parts.added_tools,
        hooks: parts.hooks,
    };
    if let Some(hosts) = parts.allowed_hosts {
        session.shell.allow_only_hosts(&hosts);
    }
    (session, events_receiver, commands_sender)
}

/// The MCP servers that the person switched off in the session of `lines` and has not switched on
/// again. A rewind changes nothing about them.
pub fn recorded_servers_off(lines: &[Line]) -> BTreeSet<String> {
    let mut servers_off = BTreeSet::new();
    for line in lines {
        if let Entry::SessionChanged(change) = &line.entry {
            for (server, is_on) in &change.servers {
                if *is_on {
                    servers_off.remove(server);
                } else {
                    servers_off.insert(server.clone());
                }
            }
        }
    }
    servers_off
}

/// The words that the person gave tools of MCP servers in the session of `lines` since it was
/// last opened, by the name the model calls each tool by. A rewind changes nothing about them.
pub fn recorded_tool_words(lines: &[Line]) -> BTreeMap<String, ToolWord> {
    let mut words = BTreeMap::new();
    for line in lines {
        match &line.entry {
            // The process that opened it goes by the words of the policy file as it was then.
            Entry::SessionResumed { .. } => words.clear(),
            Entry::SessionChanged(change) => words.extend(change.tools.clone()),
            _ => {}
        }
    }
    words
}

/// What the person switched in the session of `lines` since it was last opened, of all that a
/// resume goes by the policy file for again.
pub fn switched_since_opened(lines: &[Line]) -> SessionChange {
    let mut hooks: Vec<SwitchedHook> = Vec::new();
    for line in lines {
        match &line.entry {
            Entry::SessionResumed { .. } => hooks.clear(),
            Entry::SessionChanged(change) => hooks.extend_from_slice(&change.hooks),
            _ => {}
        }
    }
    SessionChange {
        tools: recorded_tool_words(lines),
        hooks,
        when_asked: recorded_when_asked(lines),
        ..SessionChange::default()
    }
}

/// Who the person last switched the answers to in the session of `lines` since it was last opened,
/// or none when they switched nothing. A rewind changes nothing about it.
fn recorded_when_asked(lines: &[Line]) -> Option<WhenAsked> {
    let since_opened = lines
        .iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::SessionResumed { .. }));
    let mut switched = since_opened.filter_map(|line| match &line.entry {
        Entry::SessionChanged(change) => change.when_asked,
        _ => None,
    });
    switched.next()
}

/// Whether the person switched `hook` on or off in the session of `lines` since it was last
/// opened, or none when they did neither. A rewind changes nothing about it.
pub fn recorded_hook_switch(lines: &[Line], hook: &SetHook) -> Option<bool> {
    let since_opened = lines
        .iter()
        .rev()
        .take_while(|line| !matches!(line.entry, Entry::SessionResumed { .. }));
    let mut switched = since_opened.filter_map(|line| match &line.entry {
        Entry::SessionChanged(change) => Some(change.hooks.iter().rev()),
        _ => None,
    });
    let last = switched.find_map(|mut hooks| hooks.find(|switched| switched.hook == *hook))?;
    Some(last.on)
}

/// The hosts the person allowed for the session in `lines`: those of each question about hosts
/// whose decision, the line after it for the same call, allowed them, in the order they were
/// asked about, without the ones taken back since. A host allowed on a branch the user rewound
/// away from is asked about again, and a rewind brings back none that was taken back. One that the
/// mode bypass opened counts only while the session, which `when_asked` answers now, is in it.
pub fn recorded_allowed_hosts(lines: &[Line], when_asked: WhenAsked) -> Vec<String> {
    // The question a decision answers: the last one asked, which is about hosts or not.
    let mut open: Option<(&str, Option<&[String]>)> = None;
    let mut allowed: Vec<String> = Vec::new();
    let on_path: BTreeSet<u64> = active_path(lines).iter().map(|line| line.seq).collect();
    for line in lines {
        if let Entry::SessionChanged(change) = &line.entry {
            allowed.retain(|host| !change.hosts_taken_back.contains(host));
        }
        if !on_path.contains(&line.seq) {
            continue;
        }
        if let Entry::ApprovalRequested {
            call_id, question, ..
        } = &line.entry
        {
            let hosts = match question {
                Question::Hosts { hosts } => Some(hosts.as_slice()),
                Question::Command { .. }
                | Question::Keys { .. }
                | Question::Folder { .. }
                | Question::ToolCall { .. } => None,
            };
            open = Some((call_id, hosts));
        }
        if let Entry::ApprovalDecided {
            call_id,
            decision,
            decided_by,
            ..
        } = &line.entry
            && let Some((asked_id, hosts)) = open.take()
            && asked_id == call_id
            && let Some(hosts) = hosts
        {
            match decision {
                Decision::Allowed if still_opens(*decided_by, when_asked) => {
                    allowed.extend(hosts.iter().cloned());
                }
                Decision::Allowed | Decision::Refused => {}
            }
        }
    }
    allowed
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
    /// The credentials granted to this process, which a call gets when it lists them.
    grants: Grants,
    /// Hides the credentials the session was granted at its start in what it tells of a command's
    /// work. A process that was not granted one again still finds it where an earlier command
    /// left it.
    mask: Mask,
    /// Saves the files that come with a message.
    files: FileKeeper,
    checkpoints: SessionCheckpoints,
    /// The folders that the user opened and that did not answer or could not be looked after in time.
    /// Each comes with the place in the record of the yes that it was open by, since a newer one has
    /// Halter try again.
    too_slow_folders: BTreeMap<PathBuf, u64>,
    /// The rewind that was last previewed and what it does to the files, if it touches any.
    previewed: Option<(RewindTo, Box<PlannedFiles>)>,
    log: Log,
    id: String,
    /// The session that started this one, for a helper's session.
    started_by: Option<StartedBy>,
    shell: Shell,
    /// The sandbox that a helper's is made from, or none in the `outside` setting. The shell's reaches
    /// the ports of background jobs besides, in a session that has them.
    sandbox: Option<SessionSandbox>,
    /// Variables taken out of every command's environment.
    hidden_env: Vec<String>,
    workspace: PathBuf,
    gate: CallGate,
    limits: Limits,
    clock: C,
    model: M,
    review: Option<Review<M>>,
    finish_check: bool,
    /// Whether the session waits for the next prompt once one has ended.
    stays_open: bool,
    /// Where a person answers as the session runs.
    person: PersonAt,
    inbox: Inbox<C>,
    prompt: u32,
    /// When the prompt started, by the time the machine was awake. It moves on by each time that
    /// does not count.
    prompt_started: Duration,
    /// When this process took the session on.
    opened: Timestamp,
    /// When line 0 was written. A script file changed since was changed in this session.
    started: Timestamp,
    /// The tools beyond the shell and the edit tool that this process has. One that line 0 does
    /// not offer is never called.
    added_tools: Vec<AddedTool>,
    /// The hooks, in the order they run.
    hooks: Vec<Hook>,
}

/// The record, the lines written to it, and the client the lines go to.
///
/// It is apart from the rest of the session so a line can be written while a model call or a
/// command, which hold other parts of the session, is still running.
struct Log {
    record: Record,
    // Every line written so far, so each request is built from the record alone.
    lines: Vec<Line>,
    events: Sender<Event>,
    /// Events not yet passed to the client, oldest first. A step that runs while the client
    /// is behind leaves its events here, so a slow client never holds up a command or a cancel.
    unsent: VecDeque<Event>,
    /// Where to tell each helper that runs of the hooks the user switches, since it has them too.
    hook_changes: Vec<UnboundedSender<Vec<SwitchedHook>>>,
}

impl Log {
    /// Writes a line to the record, then passes it to the client.
    async fn write(&mut self, clock: &impl Clock, entry: Entry) -> Result<(), SessionError> {
        let line = self.record.append(clock.now(), entry)?;
        self.announce(line).await;
        Ok(())
    }

    /// Writes a line to the record and queues its event, without waiting for the client.
    fn write_now(&mut self, clock: &impl Clock, entry: Entry) -> Result<(), SessionError> {
        let line = self.record.append(clock.now(), entry)?;
        if let Entry::SessionChanged(change) = &line.entry
            && !change.hooks.is_empty()
        {
            // It fails only once the helper has ended.
            self.hook_changes
                .retain(|helper| helper.send(change.hooks.clone()).is_ok());
        }
        self.lines.push(line.clone());
        self.unsent.push_back(Event::Recorded(line));
        Ok(())
    }

    /// Keeps a line that is already on disk and passes it to the client, after every event
    /// queued before it.
    async fn announce(&mut self, line: Line) {
        self.lines.push(line.clone());
        self.unsent.push_back(Event::Recorded(line));
        self.flush().await;
    }

    /// Passes every queued event to the client, waiting while its buffer is full.
    async fn flush(&mut self) {
        while let Some(event) = self.unsent.pop_front() {
            send(&self.events, event).await;
        }
    }

    /// Passes the oldest queued event once the client has room, and never resolves while
    /// none is queued. Dropping it part way loses no event.
    async fn send_one(&mut self) {
        if self.unsent.is_empty() {
            return pending().await;
        }
        match self.events.reserve().await {
            Ok(room) => {
                if let Some(event) = self.unsent.pop_front() {
                    room.send(event);
                }
            }
            // The client has stopped listening. The record on disk still has every line.
            Err(_) => self.unsent.clear(),
        }
    }
}

/// Passes a piece of a running command's output to the client if it has room now and no
/// event is queued ahead of it, so a line never reaches the client after output that came
/// later. Otherwise the piece is dropped, and `dropped` counts it into the next piece that gets
/// through.
fn pass_live(
    events: &Sender<Event>,
    unsent: &VecDeque<Event>,
    call_seq: u64,
    piece: Piece,
    dropped: &mut Dropped,
) {
    let piece = dropped.counted_into(piece);
    if !unsent.is_empty() {
        dropped.add(&piece);
        return;
    }
    let event = Event::ToolOutput {
        call_seq,
        text: piece.text.clone(),
        bytes_skipped: piece.bytes_skipped,
    };
    match events.try_send(event) {
        Ok(()) => dropped.clear(),
        Err(_) => dropped.add(&piece),
    }
}

/// How one model call ended, retries included.
enum CallOutcome {
    /// The reply, and when its attempt started.
    Reply(ModelReply, Timestamp),
    Ended(EndReason),
    /// The provider refused the request as too long, and clearing old output can shorten it.
    TooLong,
}

/// One attempt at a model call: how it ended, and the token counts it reported before then.
struct Attempt {
    started: Timestamp,
    ended: AttemptEnd,
    usage: Option<Usage>,
}

/// How one attempt at a model call ended.
enum AttemptEnd {
    Done(Result<ModelReply, ModelFailure>),
    Cancelled,
    OutOfTime,
}

impl<C: Clock + Clone + 'static, M: ModelClient> Session<C, M> {
    /// Takes prompts one after another until the session is closed.
    async fn serve(&mut self) -> Result<(), SessionError> {
        loop {
            self.checkpoints.tell_newest();
            self.rest_servers_off().await;
            self.title_the_rest();
            let Some(asked) = self.inbox.next_while_idle().await else {
                return Ok(());
            };
            match asked {
                WhileIdle::Prompt(kept) => {
                    self.run_prompt(self.prompt + 1, kept).await?;
                }
                WhileIdle::Preview(to) => self.preview_rewind(to).await?,
                WhileIdle::Differences(to) => self.tell_differences(to).await,
                WhileIdle::Changes => self.tell_changes().await?,
                WhileIdle::Line(entry) => {
                    if matches!(entry, Entry::JobEnded { .. }) {
                        self.undo_of_jobs_in_git().await?;
                    }
                    self.write(entry).await?;
                }
                WhileIdle::Rewind(to) => self.rewind_or_tell(to).await?,
                WhileIdle::NotesFor(change) => self.write_notes_for(&change).await?,
                WhileIdle::Inspection(inspector) => self.inspect_so_far(&inspector).await?,
            }
        }
    }

    /// Stops every job of a session that `ended` so, and writes how each one ended, with a snapshot
    /// after them unless the session failed. Stops a call for a title too. Its own failure counts before
    /// one to write these lines.
    pub(crate) async fn close_jobs<T>(
        &mut self,
        ended: Result<T, SessionError>,
    ) -> Result<T, SessionError> {
        let snapshot = ended.is_ok().then(last_snapshot);
        let stopped = self.stop_all_jobs(JobEnding::SessionClosed, snapshot).await;
        let value = ended?;
        stopped?;
        self.stop_titling().await?;
        Ok(value)
    }

    /// Stops every job, to count as ended as `ending`, and writes how each one ended. One snapshot
    /// is taken after all of them for what `snapshot` says it needs, unless that is none or it is not
    /// ready in the time given there. Returns it, or why it failed, which gets its line. It is none when nothing ran or none was taken.
    async fn stop_all_jobs(
        &mut self,
        ending: JobEnding,
        snapshot: Option<(SnapshotNeeds<'_>, Duration)>,
    ) -> Result<Option<Result<String, CheckpointFailure>>, SessionError> {
        let ended = self.inbox.jobs.stop_all(ending).await;
        self.undo_of_jobs_in_git().await?;
        let any_ran = ended.iter().any(|ended| ended.ran.is_some());
        let taken = match snapshot.filter(|_| any_ran) {
            None => None,
            Some((needs, limit)) => {
                let taking = self.checkpoints.take(needs, &self.clock);
                let taking = in_time(taking, limit, &self.clock);
                if let Some(taken) = taking.await {
                    taken
                } else {
                    let failure = CheckpointFailure::TimedOut;
                    self.checkpoints.tell_of_failure(failure.clone());
                    Some(Err(failure))
                }
            }
        };
        let after = taken.as_ref().and_then(|taken| taken.as_ref().ok());
        let after = after.map(String::as_str);
        for line in self.inbox.jobs.lines_of_all(ended, after) {
            self.write(line).await?;
        }
        if let Some(Err(failure)) = &taken {
            self.write(Entry::CheckpointFailed {
                call_id: None,
                failure: failure.clone(),
            })
            .await?;
        }
        Ok(taken)
    }

    /// Writes that each job was cut off that ran when an earlier process was killed. The jobs were
    /// killed with it, and none is started again. No snapshot is taken for them: a rewind takes what
    /// changed up to the next one for changes beside them. The user is told too when nobody looked at
    /// the Git repositories after these jobs and after others that ended in the prompt that was cut
    /// off.
    pub(crate) async fn write_cut_off_jobs(&mut self) -> Result<(), SessionError> {
        for call_id in calls_of_jobs_not_looked_after(&self.log.lines) {
            self.write_nobody_looked(Some(&call_id)).await?;
        }
        for job in jobs_without_an_end(&self.log.lines) {
            // First, since a job with an end is not told of again.
            let call_id = call_of_job(&self.log.lines, job);
            self.write_nobody_looked(call_id.as_deref()).await?;
            self.write(Entry::JobEnded {
                job,
                ending: JobEnding::CutOff,
                ran_ms: None,
                output_bytes: None,
                network: None,
                workspace_after: None,
            })
            .await?;
        }
        Ok(())
    }

    /// Sets the user's check, if they named one, and runs the session's first prompt.
    async fn run_first_prompt(
        &mut self,
        prompt: String,
        check: Option<String>,
    ) -> Result<EndReason, SessionError> {
        self.set_check(check).await?;
        self.run_prompt(1, prompt.into()).await
    }

    /// Runs the prompt with this number until something ends it, and returns why it ended.
    async fn run_prompt(
        &mut self,
        number: u32,
        kept: KeptMessage,
    ) -> Result<EndReason, SessionError> {
        self.start_prompt(number, kept).await?;
        self.run_turns(1).await
    }

    /// Starts the prompt with this number and writes its first line.
    async fn start_prompt(&mut self, number: u32, kept: KeptMessage) -> Result<(), SessionError> {
        self.prompt = number;
        self.prompt_started = self.clock.awake();
        // A cancel taken in while the last prompt ran, after its last step, was meant for it.
        self.inbox.cancel_waiting = false;
        self.inbox.titles.prompt_left_behind();
        self.write(Entry::PromptStarted {
            prompt: self.prompt,
            text: kept.text,
            attached: kept.attached,
            pasted: kept.pasted,
        })
        .await
    }

    /// Writes the `session_resumed` line and those of the jobs that were cut off, sets the user's check
    /// if they named another, finishes a rewind that was cut off, then takes the step a resume worked
    /// out and carries the prompt on from there.
    pub(crate) async fn resume(
        &mut self,
        resumed: Entry,
        step: Step,
        check: Option<String>,
    ) -> Result<EndReason, SessionError> {
        self.write(resumed).await?;
        self.write_cut_off_jobs().await?;
        self.write_cut_off_helpers().await?;
        self.tell_of_cut_off_check().await?;
        self.set_check(check).await?;
        // A rewind begins between two prompts, so the step stands whatever the rewind takes back.
        self.finish_cut_off_rewind().await?;
        self.carry_on(step).await
    }

    /// Writes the `session_resumed` line and those of the jobs that were cut off, finishes a rewind
    /// that was cut off, waits for the person to say what happens to a prompt that was cut off, if
    /// there is one, and then takes prompts until the session is closed.
    pub(crate) async fn reopen(
        &mut self,
        resumed: Entry,
        cut_off: Option<Step>,
    ) -> Result<(), SessionError> {
        self.write(resumed).await?;
        self.write_cut_off_jobs().await?;
        self.write_cut_off_helpers().await?;
        self.tell_of_cut_off_check().await?;
        self.finish_cut_off_rewind().await?;
        if let Some(step) = cut_off {
            let choice = self.next_choice().await?;
            // The prompt's time starts again in each process, and the wait for the choice is not in it.
            self.prompt_started = self.clock.awake();
            let mut step = self.left_to_the_check(step);
            // Under `ask` the question stays open, and the person answers it in the open session.
            if self.when_asked() != WhenAsked::Ask {
                answer_open_question(&mut step, None, self.when_asked())?;
            }
            self.inbox.open_question = open_question(&step).map(OpenQuestion::unanswered);
            match choice {
                None => return Ok(()),
                Some(Choice::CarryOn) => match step {
                    Step::EndPrompt { prompt, end }
                        if !self.owes_a_check(&end) && self.owed_reminder(&end).is_none() =>
                    {
                        self.end_at_last_line(prompt, end).await?
                    }
                    Step::EndPrompt { .. }
                    | Step::NewPrompt { .. }
                    | Step::CallModel { .. }
                    | Step::CloseCalls { .. } => self.carry_on(step).await?,
                },
                Some(Choice::CarryOnWith(kept)) => self.carry_on_with(step, kept).await?,
                Some(Choice::Stop) => self.stop_at(step).await?,
                Some(Choice::Rewind(to)) => {
                    let ended = self.stop_at(step).await?;
                    self.rewind_or_tell(to).await?;
                    ended
                }
            };
        }
        self.serve().await
    }

    /// Waits for the person to say what happens to a prompt that was cut off, and answers what
    /// they ask about a rewind meanwhile. Returns none once the session is to end with nothing
    /// chosen.
    async fn next_choice(&mut self) -> Result<Option<Choice>, SessionError> {
        loop {
            match self.inbox.next_choice().await {
                Some(WithCutOff::Preview(to)) => self.preview_rewind(to).await?,
                Some(WithCutOff::Differences(to)) => self.tell_differences(to).await,
                Some(WithCutOff::Changes) => self.tell_changes().await?,
                Some(WithCutOff::Line(entry)) => self.write(entry).await?,
                // The prompt stays as it is for a rewind that can't be done.
                Some(WithCutOff::Choice(Choice::Rewind(to))) if !self.is_target(to).await => {}
                Some(WithCutOff::Choice(choice)) => return Ok(Some(choice)),
                None => return Ok(None),
            }
        }
    }

    /// Carries on from `step` with one more message from the person. A prompt with work left
    /// takes the message in, and so does one whose check has not run on the work yet or whose
    /// last reply is owed a reminder. One that had ended in all but its last line ends first,
    /// however it ended, and the message starts the next prompt, so no message goes unanswered.
    async fn carry_on_with(
        &mut self,
        step: Step,
        kept: KeptMessage,
    ) -> Result<EndReason, SessionError> {
        match step {
            Step::EndPrompt { end, .. }
                if self.owes_a_check(&end) || self.owed_reminder(&end).is_some() =>
            {
                self.remind_of_reply(&end).await?;
                let prompt = self.prompt;
                self.write(kept.during(prompt)).await?;
                self.run_turns(last_turn(&self.log.lines) + 1).await
            }
            Step::EndPrompt { prompt, end } => {
                self.end_at_last_line(prompt, end).await?;
                self.run_prompt(self.prompt + 1, kept).await
            }
            Step::NewPrompt { .. } | Step::CallModel { .. } | Step::CloseCalls { .. } => {
                let prompt = self.prompt;
                self.write(kept.during(prompt)).await?;
                self.carry_on(step).await
            }
        }
    }

    /// Writes the last line of a prompt that lacks nothing else. What the client sent meanwhile
    /// is for the next prompt, so it stays in the inbox.
    async fn end_at_last_line(
        &mut self,
        prompt: u32,
        end: EndReason,
    ) -> Result<EndReason, SessionError> {
        self.prompt = prompt;
        self.write_prompt_ended(self.end_or_checked(end)).await
    }

    /// Takes the step a resume worked out and carries the prompt on from there.
    async fn carry_on(&mut self, step: Step) -> Result<EndReason, SessionError> {
        // The prompt's time starts again in each process.
        self.prompt_started = self.clock.awake();
        match step {
            Step::NewPrompt { number, text } => self.run_prompt(number, text.into()).await,
            Step::EndPrompt { prompt, end } => {
                self.prompt = prompt;
                // A process stopped after the final reply can leave the user's check, the finish
                // check or a reminder due, and this process sees to it.
                let end = if end == EndReason::Completed {
                    self.end_of_work().await?
                } else {
                    self.end_or_go_on(end).await?
                };
                match end {
                    Some(end) => self.end_unless_checked(end).await,
                    None => self.run_turns(last_turn(&self.log.lines) + 1).await,
                }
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
                if let Some(in_doubt) = in_doubt
                    && let Some(edit) = self.close_in_doubt(*in_doubt).await?
                {
                    self.make_late(edit).await?;
                }
                match self.run_calls(not_started).await? {
                    Some(end) => self.end_prompt(end).await,
                    None => self.run_turns(turn + 1).await,
                }
            }
        }
    }

    /// Makes an edit that an earlier process planned and never made, and runs its hooks.
    async fn make_late(&mut self, planned: NotLanded) -> Result<(), SessionError> {
        let NotLanded {
            call_id,
            name,
            input,
            edit,
            before_sha256,
            after_sha256,
            workspace_before,
        } = planned;
        let mut made = self
            .apply_planned(&call_id, &edit, before_sha256, after_sha256)
            .await?;
        let ends = self
            .run_hooks_after_edit(&call_id, &name, &input, &mut made)
            .await?;
        if ends == Some(EndReason::Cancelled) {
            // The calls after this one are closed first, and that step ends the prompt.
            self.inbox.cancel_waiting = true;
        }
        let after = self
            .checkpoint_late(&call_id, workspace_before.is_some())
            .await?;
        let line = edit_finished(call_id, made, None);
        self.write(closed_late(line, after)).await
    }

    /// Ends the prompt a resume would carry on from `step`, and runs nothing more of it. Each
    /// call left open gets its result: one that was running is closed as a resume closes it, but
    /// an edit that was never made is not made, and the calls after it are not run. A prompt
    /// whose last step was already written ends the way it would have been carried on to, but a
    /// check that was due does not run.
    async fn stop_at(&mut self, step: Step) -> Result<EndReason, SessionError> {
        self.wait_for_left_check().await;
        let end = match step {
            Step::EndPrompt { end, .. } => self.end_without_a_run(end),
            Step::NewPrompt { .. } | Step::CallModel { .. } => EndReason::Cancelled,
            Step::CloseCalls {
                in_doubt,
                not_started,
                ..
            } => {
                if let Some(in_doubt) = in_doubt
                    && let Some(NotLanded { call_id, .. }) = self.close_in_doubt(*in_doubt).await?
                {
                    let text = "the harness stopped before this edit was made, and the user then \
                                stopped the prompt, so it was not made"
                        .to_owned();
                    // It changed nothing, so whatever changed since its first snapshot is
                    // someone else's, as it is when there is no second one.
                    self.write(finished(call_id, ToolStatus::Cancelled, text))
                        .await?;
                }
                self.inbox.cancel_waiting = true;
                self.run_calls(not_started).await?;
                EndReason::Cancelled
            }
        };
        self.end_unless_checked(end).await
    }

    /// Writes the result line of a call that was running when the harness stopped. An edit that
    /// never reached its file gets no line here and is returned, for the caller to make it or to
    /// say that it was not made. A question about hosts that was open is closed first: the
    /// command that reached them is over, and the next one that does asks again.
    async fn close_in_doubt(
        &mut self,
        in_doubt: InDoubt,
    ) -> Result<Option<NotLanded>, SessionError> {
        let call_id = in_doubt.call.id;
        let name = in_doubt.call.name;
        if let Some(asked_at) = in_doubt.asked_after_at {
            self.write(closed_question(call_id.clone(), self.since(asked_at)))
                .await?;
        }
        let line = match in_doubt.call.checked {
            Checked::Shell { .. } => {
                let before = in_doubt.workspace_before;
                let after = self.checkpoint_late(&call_id, before.is_some()).await?;
                let mut output = self
                    .cut_off_result(before, after.clone(), in_doubt.started)
                    .await?;
                self.tell_of_cut_off_hooks(&call_id, &name, &mut output);
                self.tell_of_unwatched_git(&call_id, &mut output).await?;
                closed_late(finished(call_id, ToolStatus::Unknown, output), after)
            }
            Checked::Edit { edit, input } => {
                let has_before = in_doubt.workspace_before.is_some();
                let step = EditStep::Landing {
                    before_sha256: in_doubt.before_sha256.clone(),
                    after_sha256: in_doubt.after_sha256.clone(),
                };
                let (status, mut output) = match self
                    .shell
                    .edit(&self.edit_request(&edit, &call_id, step))
                    .await
                {
                    EditReply::NotLanded if in_doubt.hook_after_ended => (
                        ToolStatus::Unknown,
                        "the harness stopped after this edit, and the file is as it was before \
                         it. A hook of the user's that ran after the edit may have undone it"
                            .to_owned(),
                    ),
                    EditReply::NotLanded => {
                        // Not landed means the file still plans to the intent line's hashes,
                        // and an intent line without the after hash never plans that way.
                        if let Some(after_sha256) = in_doubt.after_sha256 {
                            return Ok(Some(NotLanded {
                                call_id,
                                name,
                                input,
                                edit,
                                before_sha256: in_doubt.before_sha256,
                                after_sha256,
                                workspace_before: in_doubt.workspace_before,
                            }));
                        }
                        (
                            ToolStatus::Unknown,
                            "the harness stopped during this edit, and its intent line has no \
                             hash to check, so it may or may not have been made"
                                .to_owned(),
                        )
                    }
                    EditReply::Landed => (
                        ToolStatus::Completed,
                        format!(
                            "edited {}; the harness stopped before it could say so",
                            edit.path
                        ),
                    ),
                    EditReply::Unknown { why } => (
                        ToolStatus::Unknown,
                        format!(
                            "the harness stopped during this edit, and {why}, so it may or may not \
                             have been made"
                        ),
                    ),
                    other => (ToolStatus::Unknown, unexpected_reply(&other)),
                };
                self.tell_of_cut_off_hooks(&call_id, &name, &mut output);
                // The hooks after an edit run once the repositories were looked at.
                if !in_doubt.hook_after_ended {
                    self.tell_of_unwatched_git(&call_id, &mut output).await?;
                }
                let after = self.checkpoint_late(&call_id, has_before).await?;
                closed_late(finished(call_id, status, output), after)
            }
            Checked::Other { .. } => {
                let has_before = in_doubt.workspace_before.is_some();
                let after = self.checkpoint_late(&call_id, has_before).await?;
                let advice = advice_on_a_repeat(&name, in_doubt.cannot_write_workspace);
                let mut text = format!("{CUT_OFF_BY_A_STOP} {advice}");
                self.tell_of_cut_off_hooks(&call_id, &name, &mut text);
                let mut tools = self.added_tools.iter();
                let tool = tools.find(|tool| tool.spec.name == name);
                // What a tool that is gone could write, only its line says.
                if tool.map_or(!in_doubt.cannot_write_workspace, writes_by_a_server) {
                    self.tell_of_unwatched_git(&call_id, &mut text).await?;
                }
                closed_late(finished(call_id, ToolStatus::Unknown, text), after)
            }
            // Every job stopped with the process that ran it.
            Checked::Job { .. } => closed_late(
                finished(call_id, ToolStatus::Unknown, CUT_OFF_BY_A_STOP.to_owned()),
                None,
            ),
            // A rejected call writes no intent line, so it is never in doubt.
            Checked::Rejected(reason) => finished(call_id, ToolStatus::Rejected, reason),
        };
        self.write(line).await?;
        Ok(None)
    }

    /// Runs turns from `turn` on until something ends the prompt. A check that the model has not
    /// been told of runs once before the next turn.
    async fn run_turns(&mut self, mut turn: u32) -> Result<EndReason, SessionError> {
        self.wait_for_left_check().await;
        loop {
            self.rest_servers_off().await;
            // Checked before each turn rather than after, so a cap of 0 allows no turn at all.
            if let Some(cap) = self.limits.reached(&self.used()) {
                return self.end_unless_checked(cap).await;
            }
            if let Some(end) = self.introduce_check().await? {
                return self.end_unless_checked(end).await;
            }
            self.title_if_due();
            let end = match self.run_turn(turn).await? {
                Some(end) => self.end_or_go_on(end).await?,
                None => None,
            };
            if let Some(end) = end {
                return self.end_unless_checked(end).await;
            }
            turn += 1;
        }
    }

    /// The reason a prompt ends whose last reply would end it for `end`, or none when it goes on.
    async fn end_or_go_on(&mut self, end: EndReason) -> Result<Option<EndReason>, SessionError> {
        if self.remind_of_reply(&end).await? {
            return Ok(None);
        }
        let end = self.end_left_to_the_check(end);
        if end != EndReason::Completed && end != EndReason::NoUsableReply {
            return Ok(Some(end));
        }
        self.write_arrived().await?;
        // No prompt ends here with a message the model has not seen.
        if self.message_unseen() || self.goes_on_for_a_job().await? {
            return Ok(None);
        }
        if end == EndReason::Completed {
            return self.end_of_work().await;
        }
        Ok(Some(end))
    }

    /// Writes the finish check's message when it is due, and says whether it did, so the prompt
    /// goes on instead of ending as completed. A cap already reached skips it, since the model
    /// could not answer.
    async fn ask_to_check_finish(&mut self) -> Result<bool, SessionError> {
        if !self.finish_check
            || !finish_check::due(&self.log.lines, self.prompt)
            || self.limits.reached(&self.used()).is_some()
        {
            return Ok(false);
        }
        self.write(Entry::GuardMessage {
            prompt: self.prompt,
            guard: Guard::FinishCheck,
            text: FINISH_CHECK_TEXT.to_owned(),
        })
        .await?;
        Ok(true)
    }

    /// What a prompt that would end for `reason` reminds the model of instead, so that it goes on:
    /// what is wrong with its last reply. None when that reply is not why the prompt ends, when it
    /// has had its reminders, when a cap is reached, since the model could not answer, and when the
    /// work stands finished anyway.
    fn owed_reminder(&self, reason: &EndReason) -> Option<Unusable> {
        let unusable =
            Unusable::last_reply(&self.log.lines).filter(|unusable| unusable.end() == *reason)?;
        let owed = self.end_or_checked(reason.clone()) == *reason
            && !had_its_reminders(&self.log.lines, self.prompt)
            && self.limits.reached(&self.used()).is_none();
        owed.then_some(unusable)
    }

    /// Tells the model what is wrong with its last reply when `owed_reminder` says so, and returns
    /// whether it did.
    async fn remind_of_reply(&mut self, reason: &EndReason) -> Result<bool, SessionError> {
        let Some(unusable) = self.owed_reminder(reason) else {
            return Ok(false);
        };
        let (guard, text) = unusable.reminder();
        self.write(Entry::GuardMessage {
            prompt: self.prompt,
            guard,
            text: text.to_owned(),
        })
        .await?;
        Ok(true)
    }

    /// Ends the prompt for `reason`, or as completed where `end_or_checked` says so.
    async fn end_unless_checked(&mut self, reason: EndReason) -> Result<EndReason, SessionError> {
        self.end_prompt(self.end_or_checked(reason)).await
    }

    /// The end of a prompt that `reason` ends: `reason`, or completed while the prompt waits on
    /// the answer to the finish check. The work stood finished before the check, so a failed
    /// call, a cap or a reply cut short must not turn it into a lost try. A cancel still ends it
    /// as cancelled, and with a check of the user's nothing but its pass ends work as completed.
    fn end_or_checked(&self, reason: EndReason) -> EndReason {
        let stands = match &reason {
            EndReason::Cancelled | EndReason::CheckFailed | EndReason::CheckNotRun => true,
            EndReason::Completed
            | EndReason::TurnCap
            | EndReason::TimeCap
            | EndReason::CostCap
            | EndReason::CostUnknown
            | EndReason::Refused
            | EndReason::OutputLimit
            | EndReason::NoUsableReply
            | EndReason::ContextFull { .. }
            | EndReason::ModelError { .. } => {
                !finish_check::awaiting_answer(&self.log.lines, self.prompt)
            }
        };
        if stands || check_now(&self.log.lines).is_some() {
            reason
        } else {
            EndReason::Completed
        }
    }

    /// Runs one turn: the request, the model's reply and the tools it asks for. Returns the
    /// reason the prompt ends, or none when the model is waiting for the tools' results.
    async fn run_turn(&mut self, turn: u32) -> Result<Option<EndReason>, SessionError> {
        let (reply, started) = loop {
            // Messages that came between steps go into this request rather than the next one.
            self.write_arrived().await?;
            self.clear_pictures_if_due().await?;
            self.clear_if_due().await?;
            if let Some(reason) = self.compact_if_due().await? {
                return Ok(Some(reason));
            }
            let request = self.next_request().await?;
            self.write(Entry::TurnStarted {
                turn,
                request_sha256: request_sha256(&request),
            })
            .await?;
            match self.call_with_retries(&request, turn).await? {
                CallOutcome::Reply(reply, started) => break (reply.in_name_order(), started),
                CallOutcome::Ended(reason) => return Ok(Some(reason)),
                // The next pass clears a batch or compacts, and sends the shorter request.
                CallOutcome::TooLong => {}
            }
        };
        let calls = calls(&reply.blocks);
        self.write(Entry::AssistantMessage {
            turn,
            stop: reply.stop,
            cost_usd: self.cost_of(reply.usage.as_ref(), started),
            blocks: reply.blocks,
            usage: reply.usage,
            model: reply.model,
            backend: reply.backend,
            provider_content: Box::new(reply.provider_content),
        })
        .await?;
        // A reply cut short is never sent back, so none of its calls run: an input cut off at
        // the output limit may be half written. One with nothing in it, or with a call written as
        // text, gives nothing to go on with.
        if let Some(end) = end_at_last_reply(&self.log.lines) {
            return Ok(Some(end));
        }
        if calls.is_empty() {
            return Ok(Some(EndReason::Completed));
        }
        let calls = calls
            .into_iter()
            .map(|call| StartingCall {
                call,
                asked: Asked::Nothing,
            })
            .collect();
        self.run_calls(calls).await
    }

    /// The next request, with the bytes of its pictures. When saved copies are gone or changed it
    /// writes a `pictures_missing` line first, so that the request has a line in their place.
    async fn next_request(&mut self) -> Result<ModelRequest, SessionError> {
        loop {
            let mut request = build_request(&self.log.lines)?;
            let files = load_pictures(self.log.record.folder(), &mut request);
            if files.is_empty() {
                return Ok(request);
            }
            self.write(Entry::PicturesMissing { files }).await?;
        }
    }

    /// Writes a `pictures_cleared` line when the next request would hold too many pictures.
    async fn clear_pictures_if_due(&mut self) -> Result<(), SessionError> {
        let Some(batch) = pictures_to_clear(&self.log.lines) else {
            return Ok(());
        };
        self.write(Entry::PicturesCleared {
            through_seq: batch.through_seq,
            pictures: batch.pictures,
        })
        .await
    }

    /// Writes a `context_cleared` line when the profile clears old output and a batch is due.
    async fn clear_if_due(&mut self) -> Result<(), SessionError> {
        let Some((settings, window)) = self.clearing() else {
            return Ok(());
        };
        let Some(batch) = batch_before_turn(&self.log.lines, &settings, window) else {
            return Ok(());
        };
        self.write(batch.line()).await
    }

    /// The clearing settings and window of the profile in force, when it clears old output.
    fn clearing(&self) -> Option<(ContextSettings, u64)> {
        let profile = profile_now(&self.log.lines)?;
        Some((profile.context?, profile.model.window_tokens?))
    }

    /// Runs a reply's calls one at a time, in order, but for explorers that are asked one after the
    /// other, which run side by side. Once one ends the prompt, the rest are closed as not run, so
    /// every call has a result.
    async fn run_calls(
        &mut self,
        calls: Vec<StartingCall>,
    ) -> Result<Option<EndReason>, SessionError> {
        let mut ends = None;
        let mut calls = VecDeque::from(calls);
        while let Some(StartingCall { call, asked }) = calls.pop_front() {
            self.write_arrived().await?;
            let asked = self.answered_early(&call.id, asked);
            // A decision the resume carries is written before anything else, so a prompt that
            // ends here still records it.
            let asked = self.write_resume_decision(&call.id, asked).await?;
            if ends.is_none() && self.inbox.take_cancel() {
                ends = Some(EndReason::Cancelled);
            }
            if ends.is_none() && self.limits.time_left(self.prompt_time()).is_zero() {
                ends = Some(EndReason::TimeCap);
            }
            if ends.is_some() {
                // A question left open for the reviewer is closed first, so the record never
                // holds a question its call's result does not answer.
                if let Asked::Open { asked_at, .. } = asked {
                    self.write(closed_question(call.id.clone(), self.since(asked_at)))
                        .await?;
                }
                self.write(not_run(call.id)).await?;
                continue;
            }
            let starting = StartingCall { call, asked };
            let side_by_side = self.side_by_side(&starting, &mut calls);
            ends = if side_by_side.is_empty() {
                self.run_call(starting.call, starting.asked).await?
            } else {
                self.run_side_by_side(side_by_side).await?
            };
        }
        Ok(ends)
    }

    /// Takes in the person's answer to a question left open before the session was opened again,
    /// when it came before the call's turn.
    fn answered_early(&mut self, call_id: &str, asked: Asked) -> Asked {
        let answer = self
            .inbox
            .open_question
            .take()
            .filter(|question| question.call_id == call_id)
            .and_then(|question| question.answer);
        match (asked, answer) {
            (
                Asked::Open {
                    findings,
                    script_files,
                    asked_at,
                    about_keys,
                    reviewed: _,
                },
                Some(PersonsAnswer(decision)),
            ) => Asked::AnsweredOnResume {
                findings,
                script_files,
                asked_at,
                about_keys,
                decided: self.decided(decision),
            },
            (asked, _) => asked,
        }
    }

    /// Runs one call and writes its lines. Returns the reason the prompt ends, if the call was
    /// cut off by a cancel or by the prompt's time running out. What the call was `asked`
    /// before a resume comes first: a refused call gets its result, and a question a resume left
    /// open for the reviewer goes to it, or to its fallback. One left open for the person waits
    /// for the client's answer, as when it was first asked. A shell call then meets the gate; one
    /// allowed before is not asked about again, but a refuse rule still stops it.
    async fn run_call(
        &mut self,
        call: Call,
        asked: Asked,
    ) -> Result<Option<EndReason>, SessionError> {
        let allowed = match self.answer_from_before(&call, asked).await? {
            None => None,
            Some(Answer::Allowed(shown)) => Some(shown),
            Some(Answer::Refused(ends)) => return Ok(ends),
        };
        if let Some(reason) = call.checked.has_no_names(&call.name) {
            self.write(finished(call.id, ToolStatus::Rejected, reason))
                .await?;
            return Ok(None);
        }
        if let HookVerdict::Over(ends) = self.run_hooks_for(&call).await? {
            return Ok(ends);
        }
        match call.checked {
            Checked::Shell { .. } | Checked::Edit { .. } if !self.offers(&call.name) => {
                let text = self.no_such_tool(&call.name);
                self.write(finished(call.id, ToolStatus::Rejected, text))
                    .await?;
                Ok(None)
            }
            Checked::Rejected(reason) => {
                self.write(finished(call.id, ToolStatus::Rejected, reason))
                    .await?;
                Ok(None)
            }
            Checked::Shell {
                input,
                command,
                limit,
                grants,
            } => {
                let gated = GatedCommand {
                    input: &input,
                    for_hooks: &input,
                    command: &command,
                    grants: &grants,
                    starts: Starts::Command,
                };
                let passed = self.pass_gate(&call.id, gated, allowed).await?;
                let MayStart {
                    before,
                    reaches,
                    settled_by,
                } = match passed {
                    ControlFlow::Continue(may_start) => may_start,
                    ControlFlow::Break(ends) => return Ok(ends),
                };
                let before = self.checkpoints.newest_before(before);
                let name = call.name.clone();
                let settled = Some(settled_by);
                let line = started(&call.id, name, input.clone(), None, before, settled);
                self.write(line).await?;
                let refused = RefusedHosts::of(&self.log.lines);
                let pushes = self.pushes_of_commands();
                let given = self.grants.given_to(&grants, pushes, &refused);
                self.shell.grant_next(given);
                self.run_shell(call.id, &call.name, &input, (&command, limit), reaches)
                    .await
            }
            Checked::Edit { input, edit } => self.run_edit(call.id, call.name, input, &edit).await,
            Checked::Job { input, asked } => {
                self.run_job_call(call.id, input, asked, allowed).await
            }
            Checked::Other { input } => {
                self.run_added(call.id, call.name, input, allowed.is_some())
                    .await
            }
        }
    }

    /// Takes a command to where it can start: past the gate, the question about it if there is one,
    /// the hooks once more after a yes, the snapshot and the look at the ports of jobs. The running
    /// jobs stand still from the question on, or from here when only a credential goes with it, and
    /// the caller ends that pause. Breaks with how the prompt goes on when the command must not run,
    /// once its call has its result, and then the jobs go on.
    async fn pass_gate(
        &mut self,
        call_id: &str,
        gated: GatedCommand<'_>,
        allowed: Option<Shown>,
    ) -> Result<ControlFlow<Option<EndReason>, MayStart>, SessionError> {
        let passed = self.ready_to_start(call_id, gated, allowed).await?;
        if passed.is_break() {
            self.inbox.jobs.go_on();
        }
        Ok(passed)
    }

    /// Asks about a command stopped for `findings`: about the first use of a credential in it, and then
    /// about the command. Returns what the question showed after a yes, or what the prompt ends with.
    async fn ask_whether_to_start(
        &mut self,
        call_id: &str,
        gated: GatedCommand<'_>,
        findings: Vec<Finding>,
    ) -> Result<ControlFlow<Option<EndReason>, Shown>, SessionError> {
        let for_hooks = gated.for_hooks;
        let still = self
            .hold_jobs_for_a_question(call_id, &gated, &findings)
            .await?;
        if let ControlFlow::Break(over) = still {
            return Ok(ControlFlow::Break(over));
        }
        if let Some(Answer::Refused(ends)) = self
            .ask_about_first_use(call_id, gated.input, &findings)
            .await?
        {
            return Ok(ControlFlow::Break(ends));
        }
        let shown = match self.ask(call_id, gated, findings).await? {
            Answer::Allowed(shown) => shown,
            Answer::Refused(ends) => return Ok(ControlFlow::Break(ends)),
        };
        // What a hook looks at may have changed too.
        let hooks = self.run_hooks_before(call_id, "shell", for_hooks).await?;
        if let HookVerdict::Over(ends) = hooks {
            return Ok(ControlFlow::Break(ends));
        }
        Ok(ControlFlow::Continue(shown))
    }

    /// What [`Session::pass_gate`] does, except that jobs can still be paused when it breaks.
    async fn ready_to_start(
        &mut self,
        call_id: &str,
        gated: GatedCommand<'_>,
        allowed: Option<Shown>,
    ) -> Result<ControlFlow<Option<EndReason>, MayStart>, SessionError> {
        let GatedCommand {
            command,
            grants,
            starts,
            ..
        } = gated;
        let earlier = Earlier::of(&self.log.lines);
        let mut findings = match self.gate_now().check(command, grants, &earlier) {
            GateStep::Run => Vec::new(),
            GateStep::Ask(findings) => findings,
            GateStep::Refuse(text) => {
                self.refuse(call_id, text).await?;
                return Ok(ControlFlow::Break(None));
            }
        };
        findings.extend(history_losses(command, &self.workspace));
        // Whether a command that loses files can be undone is known once the snapshot
        // before it was tried, which can lack a part of the workspace.
        let mut before = None;
        let mut unsaved = Vec::new();
        let losses = self.losses_to_ask_about(command);
        if !losses.is_empty() {
            before = match self.checkpoint_before(Some(call_id), &losses, &[]).await? {
                Before::Ready { snapshot, lost } => {
                    unsaved = lost;
                    snapshot
                }
                Before::Ended(end) => {
                    let over = self.end_before(call_id.to_owned(), end).await?;
                    return Ok(ControlFlow::Break(over));
                }
            };
            findings.extend_from_slice(&unsaved);
        }
        // The servers that may receive a key can be others than those that the yes named. The yes can
        // be why nothing stops the command now, and it still holds only for the files it showed.
        let still_allowed = allowed.filter(|shown| shown_keys_cover(&shown.findings, &findings));
        let shown = if still_allowed.is_some() {
            still_allowed
        } else if findings.is_empty() {
            None
        } else {
            // The files may change while the question is open.
            before = None;
            match self.ask_whether_to_start(call_id, gated, findings).await? {
                ControlFlow::Continue(shown) => Some(shown),
                ControlFlow::Break(over) => return Ok(ControlFlow::Break(over)),
            }
        };
        if before.is_none() {
            before = match self.checkpoint_before(Some(call_id), &losses, &[]).await? {
                Before::Ready { snapshot, lost } => {
                    unsaved = lost;
                    snapshot
                }
                Before::Ended(end) => {
                    let over = self.end_before(call_id.to_owned(), end).await?;
                    return Ok(ControlFlow::Break(over));
                }
            };
        }
        // An answer covers only what its question named.
        if !names_each(shown.as_ref(), &unsaved) {
            let text = REFUSED_LOSS_NOT_SHOWN.to_owned();
            self.refuse(call_id, text).await?;
            return Ok(ControlFlow::Break(None));
        }
        let settled_by = settled_by(shown.as_ref(), &grants.names);
        // Until the command has ended, no job may change a file that somebody looked at or that a
        // command with a credential reads. Under `allow` and in bypass nobody looked. A process that outlived its
        // sandbox on macOS is in no job, and nothing pauses it.
        let was_judged =
            shown.is_some() && !matches!(self.when_asked(), WhenAsked::Allow | WhenAsked::Bypass);
        if was_judged || !grants.names.is_empty() {
            let still = self.hold_jobs_for_a_start(call_id).await?;
            if let ControlFlow::Break(over) = still {
                return Ok(ControlFlow::Break(over));
            }
        }
        let reaches = match self.look_at_ports(call_id, starts).await? {
            ControlFlow::Continue(reaches) => reaches,
            ControlFlow::Break(over) => return Ok(ControlFlow::Break(over)),
        };
        // An answer covers the script files as the question showed them, so each is
        // read again just before the call starts.
        if let Some(shown) = shown
            && let Some(text) = self
                .scripts_not_as_shown(command, &shown.script_files)
                .await?
        {
            self.refuse(call_id, text).await?;
            return Ok(ControlFlow::Break(None));
        }
        let may_start = MayStart {
            before,
            reaches,
            settled_by,
        };
        Ok(ControlFlow::Continue(may_start))
    }

    /// Ends a call that the boundary refuses with `text` as its result.
    async fn refuse(&mut self, call_id: &str, text: String) -> Result<(), SessionError> {
        let status = ToolStatus::RefusedByBoundary;
        self.write(finished(call_id.to_owned(), status, text)).await
    }

    /// What a question says about files of the workspace that `command` would lose. Empty when it
    /// loses none or the user chose to go without checkpoints. A checkpoint may still bring the
    /// files back.
    fn losses_to_ask_about(&self, command: &str) -> Vec<WorkspaceLoss> {
        if !self.checkpoints.asks_before_loss {
            return Vec::new();
        }
        workspace_losses(command, &self.workspace)
    }

    /// Writes that a call did not run because the prompt ended just before it started.
    async fn end_before(
        &mut self,
        call_id: String,
        end: EndReason,
    ) -> Result<Option<EndReason>, SessionError> {
        self.write(not_run(call_id)).await?;
        Ok(Some(end))
    }

    /// What became of the question a call was `asked` before a resume, or none when it was asked
    /// nothing. A refused call gets its result here.
    async fn answer_from_before(
        &mut self,
        call: &Call,
        mut asked: Asked,
    ) -> Result<Option<Answer>, SessionError> {
        loop {
            match asked {
                Asked::Nothing => return Ok(None),
                Asked::Allowed(shown) => return Ok(Some(Answer::Allowed(shown))),
                Asked::Refused {
                    findings,
                    decided_by,
                } => {
                    let about = AskedAbout::before(&call.checked);
                    let ends = self
                        .write_refusal(call.id.clone(), about, &findings, decided_by)
                        .await?;
                    return Ok(Some(Answer::Refused(ends)));
                }
                Asked::Open {
                    findings,
                    script_files,
                    asked_at,
                    about_keys,
                    reviewed,
                } => {
                    let spent = self.prompt_time();
                    let decided = match &call.checked {
                        _ if about_keys => self.answer_about_keys(&call.id, &findings).await?,
                        Checked::Shell { .. } | Checked::Job { .. } | Checked::Other { .. }
                            if self.when_asked() == WhenAsked::Ask =>
                        {
                            self.wait_for_person(&call.id).await?
                        }
                        // The reviewer came after this question, and then a credential can have one of
                        // its own. So the call is looked at anew, which asks it.
                        Checked::Shell { .. } | Checked::Job { .. }
                            if !self.keys_to_ask_about(&findings).is_empty() =>
                        {
                            return Ok(None);
                        }
                        Checked::Shell { input, .. } | Checked::Job { input, .. } => {
                            let ports = ports_of_a_start(&call.name, input);
                            self.reviewed_or_fallback(
                                &call.id,
                                input,
                                ports
                                    .as_deref()
                                    .map_or(Starts::Command, |serves| Starts::Job { serves }),
                                &findings,
                                &script_files,
                                reviewed,
                            )
                            .await?
                        }
                        Checked::Other { .. } => self.fallback_answer(&call.id, &findings).await?,
                        Checked::Edit { .. } | Checked::Rejected(_) => {
                            return Err(SessionError::WaitingForDecision {
                                call_id: call.id.clone(),
                                finding: findings_text(&findings),
                            });
                        }
                    };
                    self.go_on_from_prompt_time(spent);
                    asked = Asked::AnsweredOnResume {
                        findings,
                        script_files,
                        asked_at,
                        about_keys,
                        decided,
                    };
                }
                Asked::AnsweredOnResume { .. } => {
                    asked = self.write_resume_decision(&call.id, asked).await?;
                }
            }
        }
    }

    /// Writes the question about a call that runs a `gated` command, with the script files it runs,
    /// gets the answer the session's setting gives, and writes the decision. A refused call
    /// gets its result here, and so does one whose script files can't be read, which is asked
    /// nothing. The prompt's time does not run while the question is open. Under `wait` the
    /// question stays open and the session stops with `WaitingForDecision`, its prompt not
    /// ended.
    async fn ask(
        &mut self,
        call_id: &str,
        gated: GatedCommand<'_>,
        findings: Vec<Finding>,
    ) -> Result<Answer, SessionError> {
        let GatedCommand {
            input,
            command,
            starts,
            ..
        } = gated;
        let seen = match self.script_files(command).await? {
            Ok(seen) => seen,
            Err(problem) => {
                let text = REFUSED_SCRIPTS_UNREAD.replace("{problem}", &problem);
                let line = finished(call_id.to_owned(), ToolStatus::RefusedByBoundary, text);
                self.write(line).await?;
                return Ok(Answer::Refused(None));
            }
        };
        let script_files = seen.files.clone();
        let question = command_question(&findings, seen);
        if !self.write_question(call_id, input, question).await? {
            return Ok(Answer::Refused(None));
        }
        let asked_at = self.clock.now();
        let spent = self.prompt_time();
        let decided = match self.when_asked() {
            WhenAsked::Allow => (Decision::Allowed, DecidedBy::AllowSetting),
            WhenAsked::Bypass => (Decision::Allowed, DecidedBy::BypassSetting),
            WhenAsked::Refuse => (Decision::Refused, DecidedBy::RefuseSetting),
            WhenAsked::Wait => {
                return Err(SessionError::WaitingForDecision {
                    call_id: call_id.to_owned(),
                    finding: findings_text(&findings),
                });
            }
            WhenAsked::Ask => self.wait_for_person(call_id).await?,
            WhenAsked::Review => {
                self.reviewed_or_fallback(call_id, input, starts, &findings, &script_files, None)
                    .await?
            }
        };
        let waited = self.since(asked_at);
        self.go_on_from_prompt_time(spent);
        let shown = Shown {
            findings,
            script_files,
        };
        self.decide(call_id, AskedAbout::Command, shown, decided, waited)
            .await
    }

    /// The script files `command` runs, as they are now, read where its commands run, with
    /// what else the question shows about the code it runs. Fails with the reason when they
    /// could not be read, or when the path of one holds a credential: the question could not
    /// name the file.
    async fn script_files(
        &mut self,
        command: &str,
    ) -> Result<Result<ScriptsSeen, String>, SessionError> {
        let named = named_script_files(command);
        if named.paths.is_empty() {
            return Ok(Ok(ScriptsSeen {
                runs_unshown_code: named.runs_unshown_code,
                ..ScriptsSeen::default()
            }));
        }
        self.open_recorded_folders().await?;
        let since = (
            self.started.as_second(),
            i64::from(self.started.subsec_nanosecond()),
        );
        let read = self
            .shell
            .read_scripts(&self.workspace, named.paths, since)
            .await;
        let read = match read {
            Ok(read) => read,
            Err(problem) => return Ok(Err(problem)),
        };
        let holds_credential = |script: &&ReadScript| self.mask.text(&script.path) != script.path;
        if let Some(script) = read.files.iter().find(holds_credential) {
            return Ok(Err(format!(
                "{} has a credential's value in its path",
                script.path
            )));
        }
        let files = read
            .files
            .into_iter()
            .map(|script| {
                let (seconds, nanoseconds) = script.changed_at;
                // A time the clock type can't hold counts as changed, which shows the file
                // to whoever answers.
                let changed_in_session = i32::try_from(nanoseconds)
                    .ok()
                    .and_then(|nanoseconds| Timestamp::new(seconds, nanoseconds).ok())
                    .is_none_or(|changed| changed >= self.started);
                ScriptFile {
                    path: script.path,
                    size: script.size,
                    sha256: script.sha256,
                    changed_in_session,
                }
            })
            .collect();
        Ok(Ok(ScriptsSeen {
            files,
            changed_beside: read.changed_beside,
            more_changed_beside: read.more_changed_beside,
            runs_unshown_code: named.runs_unshown_code,
        }))
    }

    /// The result of a call whose script files are no longer as the question showed them,
    /// `shown`, or none when each is as it was.
    async fn scripts_not_as_shown(
        &mut self,
        command: &str,
        shown: &[ScriptFile],
    ) -> Result<Option<String>, SessionError> {
        Ok(match self.script_files(command).await? {
            Ok(now) => scripts_changed(shown, &now.files),
            Err(problem) => Some(REFUSED_SCRIPTS_UNREAD.replace("{problem}", &problem)),
        })
    }

    /// Puts the question about `call_id` to the reviewer and returns its allow or deny. An
    /// answer the reviewer already gave, `reviewed`, is used as it is, and a reviewer no longer
    /// asked is skipped. A question with no answer goes to the fallback: the person, a stop with
    /// `WaitingForDecision`, or a refusal. No answer never counts as yes. The person may answer
    /// while the review runs, and a cancel refuses the call.
    async fn reviewed_or_fallback(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        starts: Starts<'_>,
        findings: &[Finding],
        script_files: &[ScriptFile],
        reviewed: Option<ReviewAnswer>,
    ) -> Result<(Decision, DecidedBy), SessionError> {
        let answer = match reviewed {
            Some(answer) => answer,
            None if reviewer_retired(&self.log.lines) => no_answer(NoAnswerReason::NotAnAnswer),
            None => match self
                .review_once(call_id, input, starts, findings, script_files)
                .await?
            {
                Reviewed::Answer(answer) => answer,
                Reviewed::ByPerson(decision) => return Ok(self.decided(decision)),
                Reviewed::Cancelled => return Ok((Decision::Refused, DecidedBy::Cancel)),
            },
        };
        match answer {
            ReviewAnswer::Allow => Ok((Decision::Allowed, DecidedBy::Reviewer)),
            ReviewAnswer::Deny => Ok((Decision::Refused, DecidedBy::Reviewer)),
            ReviewAnswer::None { .. } => self.fallback_answer(call_id, findings).await,
        }
    }

    /// Who answers a call that needs a decision now: whom the person last switched to, or else whom
    /// the session was opened with.
    fn when_asked(&self) -> WhenAsked {
        recorded_when_asked(&self.log.lines).unwrap_or(self.gate.when_asked)
    }

    /// Whether a command may push with a credential. Halter's own push looks at the commits first and
    /// asks, which a command would go around. In the mode bypass nobody is asked anyway.
    fn pushes_of_commands(&self) -> Pushes {
        match self.when_asked() {
            WhenAsked::Bypass => Pushes::PassedOn,
            WhenAsked::Ask
            | WhenAsked::Wait
            | WhenAsked::Refuse
            | WhenAsked::Review
            | WhenAsked::Allow => Pushes::Refused,
        }
    }

    /// The gate, with who answers now.
    fn gate_now(&self) -> CallGate {
        CallGate {
            when_asked: self.when_asked(),
            ..self.gate.clone()
        }
    }

    /// Whether the mode `allow` is on now. The older setting that names the reviewer is not it.
    fn is_in_allow_mode(&self) -> bool {
        self.when_asked() == WhenAsked::Review
            && self.review.as_ref().is_some_and(|review| {
                self.words_count(review.reviewer.words_count) == WordsCount::Once
            })
    }

    /// How often the user's words count now, when the session was opened with `opened_with`. A person
    /// who switched is in the mode `allow`.
    fn words_count(&self, opened_with: WordsCount) -> WordsCount {
        recorded_when_asked(&self.log.lines).map_or(opened_with, |_| WordsCount::Once)
    }

    /// Who answers what the reviewer doesn't, or none when the session has no reviewer. A person who
    /// switched is at the terminal.
    fn fallback(&self) -> Option<Fallback> {
        let review = self.review.as_ref()?;
        let switched = recorded_when_asked(&self.log.lines);
        Some(switched.map_or(review.reviewer.fallback, |_| Fallback::Person))
    }

    /// The answer to the question about `call_id` when the reviewer gives none or can't be asked:
    /// the person's, a stop with `WaitingForDecision`, or a refusal.
    async fn fallback_answer(
        &mut self,
        call_id: &str,
        findings: &[Finding],
    ) -> Result<(Decision, DecidedBy), SessionError> {
        let Some(fallback) = self.fallback() else {
            return Err(SessionError::NoReviewer);
        };
        match fallback {
            Fallback::Person => self.wait_for_person(call_id).await,
            Fallback::Wait => Err(SessionError::WaitingForDecision {
                call_id: call_id.to_owned(),
                finding: findings_text(findings),
            }),
            Fallback::Refuse => Ok((Decision::Refused, DecidedBy::RefuseSetting)),
        }
    }

    /// Asks the reviewer about `call_id` in a fresh context and writes its review. A failed
    /// call, a reply that is not allow or deny, or `REVIEW_TIME` passing is no answer. A message
    /// that comes meanwhile is written at once. A cancel, or the person answering the question
    /// first, drops the call, and the review is written as dropped with the tokens it used.
    async fn review_once(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        starts: Starts<'_>,
        findings: &[Finding],
        script_files: &[ScriptFile],
    ) -> Result<Reviewed, SessionError> {
        let Some(review) = self.review.as_ref() else {
            return Err(SessionError::NoReviewer);
        };
        let words_count = self.words_count(review.reviewer.words_count);
        let folder = self.workspace.display().to_string();
        let scripts = scripts_for_review(
            &self.workspace,
            script_files,
            review.reviewer.send_files,
            &self.mask,
        );
        let reachable_hosts = review.reachable_hosts();
        let facts = ReviewFacts {
            command: input["command"].as_str().unwrap_or_default(),
            folder: &folder,
            findings,
            own_step: None,
            allowed_hosts: reachable_hosts.as_deref(),
            job_ports: match starts {
                Starts::Job { serves } => Some(serves),
                Starts::Command => None,
            },
            script_files: &scripts,
        };
        let request = review_request(&review.reviewer.profile, &self.log.lines, &facts);
        let started = self.clock.now();
        // The reviewer's text is not shown as it arrives, so its receiver is dropped.
        let (sink, _deltas) = DeltaSink::channel();
        let call = review.reviewer.model.call(&request, &sink);
        let out_of_time = self.clock.sleep(REVIEW_TIME);
        tokio::pin!(call, out_of_time);
        let dropped = || (no_answer(NoAnswerReason::Dropped), Vec::new());
        let (reviewed, (answer, quotes), usage) = loop {
            tokio::select! {
                biased;
                arrival = self.inbox.next() => match arrival {
                    Arrival::Cancel => break (Reviewed::Cancelled, dropped(), sink.usage_seen()),
                    Arrival::Message(kept) => {
                        let entry = kept.during(self.prompt);
                        self.log.write_now(&self.clock, entry)?;
                    }
                    Arrival::Line(entry) => {
                        self.log.write_now(&self.clock, entry)?;
                        // The person wants to answer from now on, this question included.
                        if recorded_when_asked(&self.log.lines) == Some(WhenAsked::Ask) {
                            let answer = no_answer(NoAnswerReason::Dropped);
                            break (Reviewed::Answer(answer), dropped(), sink.usage_seen());
                        }
                    }
                    Arrival::Decide { call_id: answered, decision } => {
                        if answered == call_id {
                            break (Reviewed::ByPerson(decision), dropped(), sink.usage_seen());
                        }
                    }
                },
                () = &mut out_of_time => {
                    let answer = no_answer(NoAnswerReason::TimedOut);
                    break (Reviewed::Answer(answer), (answer, Vec::new()), sink.usage_seen());
                }
                result = &mut call => {
                    let (answered, usage) = match result {
                        Ok(reply) => (
                            quoted_answer(
                                &reply,
                                &self.log.lines,
                                findings,
                                words_count,
                            ),
                            reply.usage.or_else(|| sink.usage_seen()),
                        ),
                        Err(_) => (
                            (no_answer(NoAnswerReason::ModelFailed), Vec::new()),
                            sink.usage_seen(),
                        ),
                    };
                    break (Reviewed::Answer(answered.0), answered, usage);
                }
                () = self.log.send_one() => {}
            }
        };
        // Tokens a provider never reported add nothing, as for the session's own failed calls.
        let usage = usage.unwrap_or_default();
        let profile = &review.reviewer.profile;
        let entry = Entry::ApprovalReviewed {
            call_id: call_id.to_owned(),
            profile: review.reviewer.profile_path.clone(),
            model: profile.model.id.clone(),
            answer,
            quotes,
            usage,
            cost_usd: cost_usd(
                &usage,
                profile.price_usd_per_million_tokens.as_ref(),
                &(started..=self.clock.now()),
            ),
            took_ms: millis(self.since(started)),
        };
        self.log.write(&self.clock, entry).await?;
        Ok(reviewed)
    }

    /// Writes the decision a resume carries for `call_id`, and returns what the call was asked
    /// once it is written. Any other `asked` comes back as it was.
    async fn write_resume_decision(
        &mut self,
        call_id: &str,
        asked: Asked,
    ) -> Result<Asked, SessionError> {
        let Asked::AnsweredOnResume {
            findings,
            script_files,
            asked_at,
            about_keys,
            decided: (decision, decided_by),
        } = asked
        else {
            return Ok(asked);
        };
        self.write(Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by,
            waited_ms: millis(self.since(asked_at)),
            editor: self.editor_behind(decided_by),
        })
        .await?;
        Ok(match decision {
            // The gate then reads the command as one that nobody was asked about.
            Decision::Allowed if about_keys => Asked::Nothing,
            Decision::Allowed => Asked::Allowed(Shown {
                findings,
                script_files,
            }),
            Decision::Refused => Asked::Refused {
                findings,
                decided_by,
            },
        })
    }

    /// Writes the `question` about a call with `input`, or false when the user has just refused the
    /// same one. The call then has its result here and nobody is asked. An answer that a setting
    /// gives is no question to the user, so it is given each time.
    async fn write_question(
        &mut self,
        call_id: &str,
        input: &serde_json::Value,
        mut question: Question,
    ) -> Result<bool, SessionError> {
        mask_question(&mut question, &self.mask);
        let input_sha256 = sha256_of_input(input);
        let asks_the_user = match self.when_asked() {
            WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Review => true,
            WhenAsked::Refuse | WhenAsked::Allow | WhenAsked::Bypass => false,
        };
        if asks_the_user && was_just_refused(&self.log.lines, &input_sha256, &question) {
            self.refuse(call_id, REFUSED_BEFORE.to_owned()).await?;
            return Ok(false);
        }
        self.write(Entry::ApprovalRequested {
            call_id: call_id.to_owned(),
            input_sha256,
            question,
        })
        .await?;
        Ok(true)
    }

    /// Writes the decision about a call that waited `waited` for it. A refused call gets its
    /// result here.
    async fn decide(
        &mut self,
        call_id: &str,
        about: AskedAbout,
        shown: Shown,
        (decision, decided_by): (Decision, DecidedBy),
        waited: Duration,
    ) -> Result<Answer, SessionError> {
        self.write(Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by,
            waited_ms: millis(waited),
            editor: self.editor_behind(decided_by),
        })
        .await?;
        match decision {
            Decision::Allowed => Ok(Answer::Allowed(shown)),
            Decision::Refused => {
                let ends = self
                    .write_refusal(call_id.to_owned(), about, &shown.findings, decided_by)
                    .await?;
                Ok(Answer::Refused(ends))
            }
        }
    }

    /// Writes the result of a call `decided_by` refused, and returns the reason the prompt
    /// ends: a cancel while the question was open ends it.
    async fn write_refusal(
        &mut self,
        call_id: String,
        about: AskedAbout,
        findings: &[Finding],
        decided_by: DecidedBy,
    ) -> Result<Option<EndReason>, SessionError> {
        let text = match about {
            AskedAbout::Command => refused_command(findings, decided_by),
            AskedAbout::ToolCall => refused_tool_call(findings, decided_by),
        };
        let ends = (decided_by == DecidedBy::Cancel).then_some(EndReason::Cancelled);
        let line = finished(call_id, ToolStatus::RefusedByBoundary, text);
        self.write(line).await?;
        Ok(ends)
    }

    /// Whether a person is asked about a host the proxy refused or a folder that is closed to
    /// commands. An editor is asked only while questions are the person's to answer. The terminal is
    /// asked unless the user chose to have what nobody answers refused, since they may have left it. The
    /// mode bypass opens it for whoever is there.
    fn asks_about_what_is_closed(&self) -> bool {
        if self.when_asked() == WhenAsked::Bypass {
            return true;
        }
        match self.person {
            PersonAt::Terminal => match self.when_asked() {
                WhenAsked::Ask | WhenAsked::Wait | WhenAsked::Allow | WhenAsked::Bypass => true,
                WhenAsked::Refuse => false,
                WhenAsked::Review => self.fallback() != Some(Fallback::Refuse),
            },
            PersonAt::Editor(_) => self.when_asked() == WhenAsked::Ask,
            PersonAt::Nowhere | PersonAt::PerhapsEditor(_) => false,
        }
    }

    /// The decision that the client sent, or a no when the person gave none, with whom the record names
    /// for it.
    fn decided(&self, decision: Option<Decision>) -> (Decision, DecidedBy) {
        let by = match self.person.editor() {
            Some(_) => DecidedBy::Editor,
            None => DecidedBy::Person,
        };
        decision.map_or((Decision::Refused, DecidedBy::Unanswered), |decision| {
            (decision, by)
        })
    }

    /// The editor to name beside an answer from `decided_by`.
    fn editor_behind(&self, decided_by: DecidedBy) -> Option<String> {
        let editor = self.person.editor().map(str::to_owned);
        editor.filter(|_| [DecidedBy::Editor, DecidedBy::Unanswered].contains(&decided_by))
    }

    /// Waits for the client's answer to the question about `call_id`. A message that comes
    /// meanwhile is written at once. A cancel, a close, or every sender going away refuses the
    /// call, since nobody is left to answer.
    async fn wait_for_person(
        &mut self,
        call_id: &str,
    ) -> Result<(Decision, DecidedBy), SessionError> {
        loop {
            tokio::select! {
                biased;
                arrival = self.inbox.next_while_open() => match arrival {
                    None | Some(Arrival::Cancel) => return Ok((Decision::Refused, DecidedBy::Cancel)),
                    Some(Arrival::Message(kept)) => {
                        let entry = kept.during(self.prompt);
                        self.log.write_now(&self.clock, entry)?;
                    }
                    Some(Arrival::Line(entry)) => self.log.write_now(&self.clock, entry)?,
                    Some(Arrival::Decide { call_id: answered, decision }) => {
                        if answered == call_id {
                            return Ok(self.decided(decision));
                        }
                    }
                },
                () = self.log.send_one() => {}
            }
        }
    }

    async fn run_shell(
        &mut self,
        call_id: String,
        name: &str,
        input: &serde_json::Value,
        (command, limit): (&str, Duration),
        reaches: OthersPorts,
    ) -> Result<Option<EndReason>, SessionError> {
        let limit = self.limit_within(limit);
        let mut run = self
            .run_command(command, Some(&call_id), limit, reaches)
            .await?;
        let paused = self.end_pause().await;
        let mut ends = match run.ending {
            Ending::Cancelled => Some(EndReason::Cancelled),
            Ending::TimedOut(TimeLimit::PromptTime(_)) => Some(EndReason::TimeCap),
            Ending::TimedOut(TimeLimit::Command(_)) if self.inbox.jobs.are_offered() => {
                on_a_new_line(&mut run.output);
                run.output.push_str(NO_LIMIT_LINE);
                None
            }
            Ending::TimedOut(TimeLimit::Command(_))
            | Ending::Exited(_)
            | Ending::Signalled(_)
            | Ending::CouldNotStart(_)
            | Ending::Abandoned(_)
            | Ending::ClosedFileOpened(_)
            | Ending::DiskFilled(_) => None,
        };
        if let Some(paused) = paused {
            on_a_new_line(&mut run.output);
            run.output.push_str(&paused);
        }
        let has_run = !matches!(run.ending, Ending::CouldNotStart(_));
        if ends.is_none() && has_run {
            ends = self
                .run_hooks_after(&call_id, name, input, run.status(), &mut run.output)
                .await?;
        }
        let after = self.checkpoint_after(Some(&call_id)).await?;
        if after.stopped {
            ends = Some(EndReason::Cancelled);
        }
        let refused = run.network.as_ref().map(|network| &network.refused);
        let hosts = hosts_to_ask_about(refused.map_or(&[], Vec::as_slice));
        if self.asks_about_what_is_closed() && ends.is_none() && !hosts.is_empty() {
            let input = serde_json::to_vec(input).expect("a JSON value converts to JSON");
            let (lines, cancelled) = self
                .ask_about_hosts(&call_id, sha256_hex(&input), hosts)
                .await?;
            for line in lines {
                run.output.push('\n');
                run.output.push_str(&line);
            }
            if cancelled {
                ends = Some(EndReason::Cancelled);
            }
        }
        if ends.is_none() {
            ends = self
                .ask_about_folders(&call_id, input, &run.closed_outside, &mut run.output)
                .await?;
        }
        self.write(Entry::ToolCallFinished {
            page: None,
            call_id,
            status: run.status(),
            exit_code: run.exit_code(),
            duration_ms: Some(millis(run.duration)),
            bytes_left_out: run.bytes_left_out,
            output: run.output,
            output_file: run.output_file,
            network: run.network.map(Box::new),
            workspace_after: after.snapshot,
            closed_late: false,
            outside_text: false,
            addresses: Vec::new(),
            pictures: Vec::new(),
        })
        .await?;
        Ok(ends)
    }

    /// Asks the person whether the proxy may let later commands through to `hosts`, which it
    /// refused while the command of `call_id` ran, and writes the question and the answer. One
    /// that they refused earlier in the session is left out of the question.
    /// The prompt's time does not run while the question is open. Returns the lines for the call's
    /// result, and whether the person stopped the prompt instead of answering.
    async fn ask_about_hosts(
        &mut self,
        call_id: &str,
        input_sha256: String,
        hosts: Vec<String>,
    ) -> Result<(Vec<String>, bool), SessionError> {
        let (hosts, refused_before) = without_refused_hosts(&self.log.lines, hosts);
        let mut lines = Vec::new();
        if !refused_before.is_empty() {
            lines.push(hosts_refused_before_line(&refused_before));
        }
        if hosts.is_empty() {
            return Ok((lines, false));
        }
        let question = Question::Hosts {
            hosts: hosts.clone(),
        };
        let (decision, cancelled) = self
            .ask_after_the_call(call_id, input_sha256, question)
            .await?;
        let allowed = match decision {
            Decision::Allowed => self.allow_hosts(hosts),
            Decision::Refused => Vec::new(),
        };
        if !allowed.is_empty() {
            lines.push(allowed_hosts_line(&allowed));
        }
        Ok((lines, cancelled))
    }

    /// Asks the person `question` about what the command of `call_id` came up against, and writes the
    /// question and the answer. The prompt's time does not run while it is open. Returns the answer,
    /// and whether the person stopped the prompt instead of giving one.
    async fn ask_after_the_call(
        &mut self,
        call_id: &str,
        input_sha256: String,
        question: Question,
    ) -> Result<(Decision, bool), SessionError> {
        self.write(Entry::ApprovalRequested {
            call_id: call_id.to_owned(),
            input_sha256,
            question,
        })
        .await?;
        let asked_at = self.clock.now();
        let spent = self.prompt_time();
        let (decision, decided_by) = if self.when_asked() == WhenAsked::Bypass {
            (Decision::Allowed, DecidedBy::BypassSetting)
        } else {
            self.wait_for_person(call_id).await?
        };
        let waited = self.since(asked_at);
        self.go_on_from_prompt_time(spent);
        self.write(Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by,
            waited_ms: millis(waited),
            editor: self.editor_behind(decided_by),
        })
        .await?;
        let cancelled = match decided_by {
            DecidedBy::Cancel => true,
            DecidedBy::Person
            | DecidedBy::Editor
            | DecidedBy::Unanswered
            | DecidedBy::Reviewer
            | DecidedBy::RefuseSetting
            | DecidedBy::AllowSetting
            | DecidedBy::BypassSetting
            | DecidedBy::ResumeFlag => false,
        };
        Ok((decision, cancelled))
    }

    /// Lets later commands reach each of `hosts` for the rest of the session. Returns the hosts
    /// the proxy took.
    fn allow_hosts(&self, hosts: Vec<String>) -> Vec<String> {
        hosts
            .into_iter()
            .filter(|host| self.shell.allow_host(host).is_ok())
            .collect()
    }

    /// Lets commands reach the hosts the person allowed for the session, as the record shows, and
    /// none they allowed in a part of the conversation the session has left: the next command
    /// that wants such a host asks again. A refuse rule of the policy read now still wins.
    fn allow_recorded_hosts(&self) {
        self.shell
            .allow_only_hosts(&recorded_allowed_hosts(&self.log.lines, self.when_asked()));
    }

    /// The `limit` of a command, or the time the prompt has left when that is no longer. When both
    /// run out together, the prompt's time is out too, so nothing more of it may run.
    fn limit_within(&self, limit: Duration) -> TimeLimit {
        let left = self.limits.time_left(self.prompt_time());
        if left <= limit {
            TimeLimit::PromptTime(left)
        } else {
            TimeLimit::Command(limit)
        }
    }

    /// Waits for `work` as [`unless_cancelled`] does.
    async fn unless_stopped<T>(
        &mut self,
        work: impl Future<Output = T>,
    ) -> Result<Option<T>, SessionError> {
        let Session {
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        unless_cancelled(work, inbox, log, &*clock, *prompt).await
    }

    /// Runs a command that `reaches` ports of jobs until it ends. A cancel stops it, and a message
    /// that comes meanwhile is written at once. What it added to Git repositories gets a line that
    /// names `call_id`, the call that runs it, if one does. A cancel the command ended too soon to
    /// see is left for the next step.
    async fn run_command(
        &mut self,
        command: &str,
        call_id: Option<&str>,
        limit: TimeLimit,
        reaches: OthersPorts,
    ) -> Result<ShellRun, SessionError> {
        self.open_recorded_folders().await?;
        self.shell.open_job_ports_next(reaches.answering);
        self.shell
            .show_for_room(most_conversation_tokens(&self.log.lines));
        let (stop, stopped) = oneshot::channel::<()>();
        let moved = self.paused_job_moves();
        let stop_for = async {
            tokio::select! {
                biased;
                () = only_when_sent(stopped) => Ending::Cancelled,
                reason = moved => Ending::Abandoned(reason),
            }
        };
        let seq = self.last_seq();
        let (live, pieces) = LiveOutput::channel(LIVE_OUTPUT_ROOM);
        let running = self
            .shell
            .run_until(command, seq, limit, &self.clock, stop_for, live);
        let watched = Watched { seq, pieces };
        let (mut run, asked_to_stop) = until_done(
            running,
            stop,
            watched,
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        if asked_to_stop && !matches!(run.ending, Ending::Cancelled) {
            self.inbox.cancel_waiting = true;
        }
        let is_too_slow = match &run.ending {
            Ending::CouldNotStart(why) => is_a_slow_look(why),
            _ => was_a_slow_undo(&run.git),
        };
        if is_too_slow && self.close_as_too_slow() {
            on_a_new_line(&mut run.output);
            run.output.push_str(CLOSED_AS_TOO_SLOW_LINE);
        }
        if !run.git.is_empty() {
            self.write(Entry::GitChecked {
                call_id: call_id.map(str::to_owned),
                findings: run.git.clone(),
            })
            .await?;
        }
        if !reaches.unknown.is_empty() {
            on_a_new_line(&mut run.output);
            run.output.push_str(&unknown_ports_line(&reaches.unknown));
        }
        Ok(run)
    }

    /// The record number of the line written last.
    fn last_seq(&self) -> u64 {
        self.log
            .lines
            .last()
            .expect("line 0 is there before any call")
            .seq
    }

    /// Plans an edit, writes its intent line with both hashes, then makes it. An edit that
    /// cannot be planned changes nothing, so it gets only its result line. Returns the reason
    /// the prompt ends, if it was stopped during a snapshot around the edit.
    async fn run_edit(
        &mut self,
        call_id: String,
        name: String,
        input: serde_json::Value,
        edit: &EditInput,
    ) -> Result<Option<EndReason>, SessionError> {
        // The edit runs in the same sandbox, which can't start once an open folder is gone.
        self.open_recorded_folders().await?;
        let (before_sha256, after_sha256) = match self
            .shell
            .edit(&self.edit_request(edit, &call_id, EditStep::Plan))
            .await
        {
            EditReply::Planned {
                before_sha256,
                after_sha256,
            } => (before_sha256, after_sha256),
            EditReply::Refused { text } => {
                self.write(finished(call_id, ToolStatus::Failed, text))
                    .await?;
                return Ok(None);
            }
            other => {
                let text = unexpected_reply(&other);
                self.write(finished(call_id, ToolStatus::Failed, text))
                    .await?;
                return Ok(None);
            }
        };
        let file = links_followed(&self.workspace.join(&edit.path));
        let file = WorkspacePath::of(&file, &self.workspace);
        let checkpoint = self.checkpoint_before(Some(&call_id), &[], file.as_slice());
        let before = match checkpoint.await? {
            Before::Ready { snapshot, .. } => snapshot,
            Before::Ended(end) => return self.end_before(call_id, end).await,
        };
        let hashes = Some((before_sha256.clone(), after_sha256.clone()));
        let before = self.checkpoints.newest_before(before);
        let line = started(&call_id, name.clone(), input.clone(), hashes, before, None);
        self.write(line).await?;
        let mut made = self
            .apply_planned(&call_id, edit, before_sha256, after_sha256)
            .await?;
        let ends = self
            .run_hooks_after_edit(&call_id, &name, &input, &mut made)
            .await?;
        let after = self.checkpoint_after(Some(&call_id)).await?;
        self.write(edit_finished(call_id, made, after.snapshot))
            .await?;
        Ok(if after.stopped {
            Some(EndReason::Cancelled)
        } else {
            ends
        })
    }

    /// Runs the hooks after an edit, unless the file changed just before it and it was not made.
    async fn run_hooks_after_edit(
        &mut self,
        call_id: &str,
        name: &str,
        input: &serde_json::Value,
        made: &mut EditMade,
    ) -> Result<Option<EndReason>, SessionError> {
        if matches!(made.status, ToolStatus::Failed | ToolStatus::Cancelled) {
            return Ok(None);
        }
        self.run_hooks_after(call_id, name, input, made.status, &mut made.output)
            .await
    }

    /// The request for one step of `edit`, for the call `call_id`.
    fn edit_request(&self, edit: &EditInput, call_id: &str, step: EditStep) -> EditRequest {
        EditRequest {
            step,
            input: edit.clone(),
            workspace: self.workspace.clone(),
            session_id: self.id.clone(),
            call_id: call_id.to_owned(),
        }
    }

    /// Makes a planned edit whose intent line is on disk. What was found in Git repositories after it
    /// gets its line and is told to the model too. A cancel or the end of the prompt's time before
    /// the edit keeps it from being made, and the next step ends the prompt.
    async fn apply_planned(
        &mut self,
        call_id: &str,
        edit: &EditInput,
        before_sha256: Option<String>,
        after_sha256: String,
    ) -> Result<EditMade, SessionError> {
        let began = self.clock.now();
        let apply = EditStep::Apply {
            before_sha256,
            after_sha256,
        };
        let request = self.edit_request(edit, call_id, apply);
        let left = self.limits.time_left(self.prompt_time());
        let (stop, stopped) = oneshot::channel::<()>();
        let stop_for = async {
            tokio::select! {
                biased;
                () = only_when_sent(stopped) => Ending::Cancelled,
                () = self.clock.sleep(left) => Ending::TimedOut(TimeLimit::PromptTime(left)),
            }
        };
        let (edited, asked_to_stop) = until_done(
            // On the heap, so the future that holds it stays small.
            Box::pin(self.shell.edit_watched(&request, &self.clock, stop_for)),
            stop,
            Watched::nothing(),
            &mut self.inbox,
            &mut self.log,
            &self.clock,
            self.prompt,
        )
        .await?;
        if asked_to_stop {
            self.inbox.cancel_waiting = true;
        }
        let (reply, git) = match edited {
            Ok(edited) => edited,
            Err(ending) => {
                let (status, output) = not_edited(&ending);
                return Ok(EditMade {
                    status,
                    output,
                    took: self.since(began),
                });
            }
        };
        let (status, mut output) = match reply {
            EditReply::Made { text } => (ToolStatus::Completed, text),
            EditReply::Refused { text } => (ToolStatus::Failed, text),
            EditReply::Unknown { why } => (
                ToolStatus::Unknown,
                format!("{why}, so the edit may or may not have been made"),
            ),
            other => (ToolStatus::Unknown, unexpected_reply(&other)),
        };
        if !git.is_empty() {
            output.push('\n');
            output.push_str(&git.for_the_model());
            self.write(Entry::GitChecked {
                call_id: Some(call_id.to_owned()),
                findings: git,
            })
            .await?;
        }
        Ok(EditMade {
            status,
            output,
            took: self.since(began),
        })
    }

    /// Takes the snapshot just before the call `call_id` starts, or a run of the user's check when
    /// it is none, once the process's first one has ended. Each failure gets its line, and the
    /// call goes on without a snapshot. The prompt's time runs meanwhile. `losses` are what the
    /// call would lose for good. The `wanted` files are in the snapshot even when they are not
    /// copied yet.
    async fn checkpoint_before(
        &mut self,
        call_id: Option<&str>,
        losses: &[WorkspaceLoss],
        wanted: &[WorkspacePath],
    ) -> Result<Before, SessionError> {
        let left = self.limits.time_left(self.prompt_time());
        let Session {
            checkpoints,
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        let waiting = in_time(checkpoints.first_failure(&*clock), left, &*clock);
        let first_failure = match unless_cancelled(waiting, inbox, log, &*clock, *prompt).await? {
            None => return Ok(Before::Ended(EndReason::Cancelled)),
            Some(None) => return Ok(Before::Ended(EndReason::TimeCap)),
            Some(Some(first_failure)) => first_failure,
        };
        // Written before the next snapshot starts, since a cancel then would lose it.
        if let Some(failure) = first_failure {
            self.write(Entry::CheckpointFailed {
                call_id: None,
                failure,
            })
            .await?;
        }

        let left = self.limits.time_left(self.prompt_time());
        let Session {
            checkpoints,
            clock,
            inbox,
            log,
            prompt,
            workspace,
            ..
        } = self;
        let taking = async {
            let taken = checkpoints
                .take(SnapshotNeeds::of_a_call(wanted, left), &*clock)
                .await;
            let not_known = match &taken {
                Some(Ok(snapshot)) if !losses.is_empty() => {
                    checkpoints.not_known(snapshot, &*clock).await
                }
                _ => None,
            };
            (taken, not_known)
        };
        let taking = in_time(taking, left, &*clock);
        let taken = unless_cancelled(taking, inbox, log, &*clock, *prompt).await?;
        let (taken, not_known) = match taken {
            None => return Ok(Before::Ended(EndReason::Cancelled)),
            Some(None) => return Ok(Before::Ended(EndReason::TimeCap)),
            Some(Some(taken)) => taken,
        };
        let lost = losses.iter().filter(|loss| {
            // Nothing is known to be saved when the snapshot can't be asked.
            let not_known = not_known.as_ref();
            not_known.is_none_or(|not_known| loss.may_reach(not_known, workspace))
        });
        let lost = findings_of(lost);
        let snapshot = self.snapshot_or_line(call_id, taken).await?;
        Ok(Before::Ready { snapshot, lost })
    }

    /// Takes a snapshot that `needs` this, or returns none when a cancel came first. In that is none
    /// when it was not ready in `limit`.
    async fn snapshot_until_cancelled(
        &mut self,
        needs: SnapshotNeeds<'_>,
        limit: Duration,
    ) -> Result<Option<Option<Option<Result<String, CheckpointFailure>>>>, SessionError> {
        let Session {
            checkpoints,
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        let taking = in_time(checkpoints.take(needs, &*clock), limit, &*clock);
        unless_cancelled(taking, inbox, log, &*clock, *prompt).await
    }

    /// Takes the snapshot just after the call `call_id` ended, or a run of the user's check when it
    /// is none, whatever ended it, so a rewind
    /// can undo a call that was stopped too. One more cancel ends its wait for the copy of the
    /// workspace, or stops it when it does not wait. So does the later end of the prompt's time and of
    /// [`SNAPSHOT_GRACE`]. A failure gets its line.
    async fn checkpoint_after(&mut self, call_id: Option<&str>) -> Result<After, SessionError> {
        // A cancel that came while the call ran is not meant for its snapshot. It stays for the
        // next step.
        self.write_arrived().await?;
        let cancelled_before = self.inbox.take_cancel();
        let left = self.limits.time_left(self.prompt_time());
        let limit = left.max(SNAPSHOT_GRACE);
        let needs = SnapshotNeeds::of_a_call(&[], limit);
        let mut ended = self.snapshot_until_cancelled(needs, limit).await?;
        let stopped = ended.is_none();
        let snapshots = self.checkpoints.snapshots();
        if stopped && snapshots.is_some_and(|it| it.wait_for_the_copy(&self.clock)) {
            // The cancel ends only the wait, since a snapshot on a part of the copy is better than
            // none.
            let hurried = SnapshotNeeds {
                patience: Duration::ZERO,
                ..needs
            };
            ended = self
                .snapshot_until_cancelled(hurried, SNAPSHOT_GRACE)
                .await?;
        }
        if cancelled_before {
            self.inbox.cancel_waiting = true;
        }
        let taken = match ended {
            None => Some(Err(CheckpointFailure::Stopped)),
            Some(None) => {
                let failure = CheckpointFailure::TimedOut;
                self.checkpoints.tell_of_failure(failure.clone());
                Some(Err(failure))
            }
            Some(Some(taken)) => taken,
        };
        Ok(After {
            snapshot: self.snapshot_or_line(call_id, taken).await?,
            stopped,
        })
    }

    /// Takes the second snapshot of a call that an earlier process left running, or none when it
    /// has no first one or this process takes no checkpoints. It waits until the call's command
    /// is gone for certain, and for the snapshot this process began with, until the later end of
    /// the prompt's time and of [`SNAPSHOT_GRACE`]. A failure gets its line, and a cancel while it
    /// waits or takes the snapshot is left for the next step.
    async fn checkpoint_late(
        &mut self,
        call_id: &str,
        has_before: bool,
    ) -> Result<Option<String>, SessionError> {
        if !has_before || !self.checkpoints.are_on() {
            return Ok(None);
        }
        let until_gone = LEFT_COMMAND_ENDS_WITHIN.saturating_sub(self.since(self.opened));
        let left = self.limits.time_left(self.prompt_time());
        let Session {
            checkpoints,
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        let ready = async {
            clock.sleep(until_gone).await;
            checkpoints.first_failure(&*clock).await
        };
        let ready = in_time(ready, left.max(SNAPSHOT_GRACE), &*clock);
        let first_failure = match unless_cancelled(ready, inbox, log, &*clock, *prompt).await? {
            Some(Some(first_failure)) => first_failure,
            Some(None) => {
                let late = Some(Err(CheckpointFailure::TimedOut));
                return self.snapshot_or_line(Some(call_id), late).await;
            }
            None => {
                self.inbox.cancel_waiting = true;
                let stopped = Some(Err(CheckpointFailure::Stopped));
                return self.snapshot_or_line(Some(call_id), stopped).await;
            }
        };
        if let Some(failure) = first_failure {
            self.write(Entry::CheckpointFailed {
                call_id: None,
                failure,
            })
            .await?;
        }
        let after = self.checkpoint_after(Some(call_id)).await?;
        if after.stopped {
            self.inbox.cancel_waiting = true;
        }
        Ok(after.snapshot)
    }

    /// What the model reads about a command that an earlier process left running: what changed on
    /// disk between its two snapshots, when both are there and can be compared before the later
    /// end of the prompt's time and of [`SNAPSHOT_GRACE`].
    async fn cut_off_result(
        &mut self,
        before: Option<String>,
        after: Option<String>,
        started: Timestamp,
    ) -> Result<String, SessionError> {
        let Some((before, after)) = before.zip(after) else {
            return Ok(cut_off_text::without_list());
        };
        let left = self.limits.time_left(self.prompt_time());
        let Session {
            checkpoints,
            clock,
            inbox,
            log,
            prompt,
            ..
        } = self;
        let comparing = checkpoints.compare(SnapshotPair { before, after }, &*clock);
        let comparing = in_time(comparing, left.max(SNAPSHOT_GRACE), &*clock);
        let found = unless_cancelled(comparing, inbox, log, &*clock, *prompt).await?;
        if found.is_none() {
            self.inbox.cancel_waiting = true;
        }
        // The list is a help and no more, so the result goes without one that can't be made.
        Ok(match found {
            Some(Some(Ok(Some(found)))) => {
                cut_off_text::with_list(&found, started, self.clock.now(), &self.mask)
            }
            Some(Some(Ok(None) | Err(_)) | None) | None => cut_off_text::without_list(),
        })
    }

    /// Adds to `output`, the result of the cut-off call `call_id`, that nobody took away what the
    /// command may have added to Git repositories, and writes the line that tells the user.
    async fn tell_of_unwatched_git(
        &mut self,
        call_id: &str,
        output: &mut String,
    ) -> Result<(), SessionError> {
        if !self.shell.watches_git() {
            return Ok(());
        }
        output.push('\n');
        output.push_str(&nobody_looked().for_the_model());
        self.write_nobody_looked(Some(call_id)).await
    }

    /// Writes the line that tells the user that nobody took away what the command of `call_id`, or
    /// of the user's check when it is none, may have added to Git repositories.
    async fn write_nobody_looked(&mut self, call_id: Option<&str>) -> Result<(), SessionError> {
        if !self.shell.watches_git() {
            return Ok(());
        }
        self.write(Entry::GitChecked {
            call_id: call_id.map(str::to_owned),
            findings: nobody_looked(),
        })
        .await
    }

    /// The id of the snapshot `taken` for the call `call_id`, once the line of a failed one is
    /// written.
    async fn snapshot_or_line(
        &mut self,
        call_id: Option<&str>,
        taken: Option<Result<String, CheckpointFailure>>,
    ) -> Result<Option<String>, SessionError> {
        match taken {
            None => Ok(None),
            Some(Ok(snapshot)) => Ok(Some(snapshot)),
            Some(Err(failure)) => {
                self.write(Entry::CheckpointFailed {
                    call_id: call_id.map(str::to_owned),
                    failure,
                })
                .await?;
                Ok(None)
            }
        }
    }

    /// Calls the model until it replies, the failure is not worth another try, the attempts and the
    /// time to wait for the model run out, the prompt's time would run out during the wait, or the prompt is cancelled.
    async fn call_with_retries(
        &mut self,
        request: &ModelRequest,
        turn: u32,
    ) -> Result<CallOutcome, SessionError> {
        let mut attempt = 1;
        // When the first attempts were used up, by the clock that stands still while the machine
        // sleeps.
        let mut used_up_at = None;
        loop {
            let Attempt {
                started,
                ended,
                usage,
            } = self.call_once(request, turn, attempt).await?;
            let failure = match ended {
                AttemptEnd::Done(Ok(reply)) => return Ok(CallOutcome::Reply(reply, started)),
                AttemptEnd::Done(Err(failure)) => failure,
                AttemptEnd::Cancelled => {
                    self.write_stopped(turn, attempt, usage, started).await?;
                    return Ok(CallOutcome::Ended(EndReason::Cancelled));
                }
                AttemptEnd::OutOfTime => {
                    self.write_stopped(turn, attempt, usage, started).await?;
                    return Ok(CallOutcome::Ended(EndReason::TimeCap));
                }
            };
            let spread = spread_permille(&self.id, self.prompt, turn, attempt);
            let time_left = self.limits.time_left(self.prompt_time());
            let shorten_first =
                failure == ModelFailure::ContextTooLong && can_shorten(&self.log.lines);
            let mut patience = self.limits.wait_for_model();
            if attempt >= MAX_ATTEMPTS {
                let now = self.clock.awake();
                let waited = now.saturating_sub(*used_up_at.get_or_insert(now));
                patience = patience.saturating_sub(waited);
            }
            let (wait, ends) = match retry_wait(&failure, attempt, spread, patience) {
                // A failed attempt can be billed, so it can use up the cost cap too.
                Some(wait) if wait < time_left => match self.cap_after(usage.as_ref(), started) {
                    Some(cap) => (None, Some(cap)),
                    None => (Some(wait), None),
                },
                // A wait that would outlast the prompt's time is not started.
                Some(_) => (None, Some(EndReason::TimeCap)),
                // Tried again at once, as a new request with less in it.
                None if shorten_first => match self.cap_after(usage.as_ref(), started) {
                    Some(cap) => (None, Some(cap)),
                    None => (Some(Duration::ZERO), None),
                },
                None => (None, Some(end_after(&failure, &self.log.lines))),
            };
            self.write(Entry::ModelCallFailed {
                turn,
                attempt,
                failure,
                retry_in_ms: wait.map(millis),
                cost_usd: self.cost_of(usage.as_ref(), started),
                usage,
            })
            .await?;
            if let Some(reason) = ends {
                return Ok(CallOutcome::Ended(reason));
            }
            if shorten_first {
                return Ok(CallOutcome::TooLong);
            }
            if let Some(wait) = wait {
                let waited = self.clock.sleep(wait);
                tokio::pin!(waited);
                loop {
                    tokio::select! {
                        biased;
                        arrival = self.inbox.next() => match arrival {
                            Arrival::Cancel => return Ok(CallOutcome::Ended(EndReason::Cancelled)),
                            Arrival::Message(kept) => {
                                let entry = kept.during(self.prompt);
                                self.log.write_now(&self.clock, entry)?;
                            }
                            Arrival::Line(entry) => self.log.write_now(&self.clock, entry)?,
                            Arrival::Decide { .. } => {}
                        },
                        () = &mut waited => break,
                        () = self.log.send_one() => {}
                    }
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
        started: Timestamp,
    ) -> Result<(), SessionError> {
        self.write(Entry::ModelCallStopped {
            turn,
            attempt,
            cost_usd: self.cost_of(usage.as_ref(), started),
            usage,
        })
        .await
    }

    /// The cap that would end the prompt once an attempt that used `usage` since `started` is
    /// counted, before its line is written.
    fn cap_after(&self, usage: Option<&Usage>, started: Timestamp) -> Option<EndReason> {
        let mut used = self.used();
        used.session_cost_usd = used
            .session_cost_usd
            .map(|cost| cost + self.cost_of(usage, started).unwrap_or_default());
        self.limits.reached(&used)
    }

    /// What the tokens of a call that `started` then and is over now cost with the model in force,
    /// or none without prices or without the tokens.
    fn cost_of(&self, usage: Option<&Usage>, started: Timestamp) -> Option<f64> {
        let prices = profile_now(&self.log.lines)?
            .price_usd_per_million_tokens
            .as_ref();
        cost_usd(usage?, prices, &(started..=self.clock.now()))
    }

    /// Makes one model call, passing its text on as it arrives, unless the prompt is cancelled
    /// or its time runs out first. Either way the attempt carries the token counts the call
    /// reported, since the provider bills a call cut off part way too. A message that comes
    /// during the call is written at once.
    async fn call_once(
        &mut self,
        request: &ModelRequest,
        turn: u32,
        attempt: u32,
    ) -> Result<Attempt, SessionError> {
        let time_left = self.limits.time_left(self.prompt_time());
        let out_of_time = self.clock.sleep(time_left);
        let (sink, mut deltas) = DeltaSink::channel();
        let mut progress = sink.progress();
        let started = self.clock.now();
        let call = self.model.call(request, &sink);
        tokio::pin!(out_of_time, call);
        let ended = loop {
            tokio::select! {
                biased;
                arrival = self.inbox.next() => match arrival {
                    Arrival::Cancel => break AttemptEnd::Cancelled,
                    Arrival::Message(kept) => {
                        let entry = kept.during(self.prompt);
                        self.log.write_now(&self.clock, entry)?;
                    }
                    Arrival::Line(entry) => self.log.write_now(&self.clock, entry)?,
                    Arrival::Decide { .. } => {}
                },
                () = &mut out_of_time => break AttemptEnd::OutOfTime,
                // Before the text, which ends it.
                Ok(()) = progress.changed() => {
                    let newest = *progress.borrow_and_update();
                    self.log.unsent.extend(newest.map(Event::ModelProgress));
                }
                Some(text) = deltas.recv() => {
                    self.log.unsent.push_back(Event::MessageDelta { turn, attempt, text });
                }
                result = &mut call => {
                    // Text pushed just before the reply came back is still waiting.
                    while let Ok(text) = deltas.try_recv() {
                        self.log.unsent.push_back(Event::MessageDelta { turn, attempt, text });
                    }
                    break AttemptEnd::Done(result);
                }
                () = self.log.send_one() => {}
            }
        };
        Ok(Attempt {
            started,
            ended,
            usage: sink.usage_seen(),
        })
    }

    /// Writes `prompt_ended` with the totals counted from the record. A message that came and
    /// is not written yet is written first, so the next prompt reads it.
    async fn end_prompt(&mut self, end: EndReason) -> Result<EndReason, SessionError> {
        self.write_arrived().await?;
        self.write_prompt_ended(end).await
    }

    /// Writes the prompt's last line, with what it and the session have used.
    async fn write_prompt_ended(&mut self, end: EndReason) -> Result<EndReason, SessionError> {
        self.undo_of_jobs_in_git().await?;
        self.inbox.titles.prompt_ended(&end);
        let (prompt_totals, session_totals) = prompt_and_session_totals(&self.log.lines);
        self.write(Entry::PromptEnded {
            prompt: self.prompt,
            end: end.clone(),
            prompt_totals,
            session_totals,
            helper_totals: helper_totals(&self.log.lines).map(Box::new),
            open_findings: Vec::new(),
        })
        .await?;
        Ok(end)
    }

    /// What the prompt and the session have used, counted from the record, so a resumed prompt
    /// keeps the turns it used before.
    fn used(&self) -> Used {
        let (prompt, session) = prompt_and_session_totals(&self.log.lines);
        Used {
            prompt_turns: prompt.turns,
            prompt_time: self.prompt_time(),
            session_cost_usd: session.cost_usd,
        }
    }

    /// How long the prompt has run. Time in which the machine slept is not in it.
    fn prompt_time(&self) -> Duration {
        self.clock.awake().saturating_sub(self.prompt_started)
    }

    /// Goes on from `spent`, the prompt's time when a question was asked, so that the wait for its
    /// answer does not count.
    fn go_on_from_prompt_time(&mut self, spent: Duration) {
        self.prompt_started = self.clock.awake().saturating_sub(spent);
    }

    /// The time since `then`. A clock stepped back counts as no time.
    fn since(&self, then: Timestamp) -> Duration {
        Duration::try_from(self.clock.now().duration_since(then)).unwrap_or_default()
    }

    /// Writes a line to the record, with credentials hidden, then passes it to the client.
    async fn write(&mut self, entry: Entry) -> Result<(), SessionError> {
        let entry = masked_line(entry, &self.mask);
        self.log.write(&self.clock, entry).await
    }

    /// Keeps a line that is already on disk and passes it to the client.
    async fn announce(&mut self, line: Line) {
        self.log.announce(line).await;
    }

    /// Writes a line for each message and each changed setting that came and is not written yet.
    async fn write_arrived(&mut self) -> Result<(), SessionError> {
        for entry in self.inbox.take_lines(self.prompt) {
            self.write(entry).await?;
        }
        Ok(())
    }

    /// Whether a message was written after the last model call started, so the model has not
    /// seen it.
    fn message_unseen(&self) -> bool {
        self.log
            .lines
            .iter()
            .rev()
            .take_while(|line| !matches!(line.entry, Entry::TurnStarted { .. }))
            .any(|line| matches!(line.entry, Entry::UserMessage { .. }))
    }
}

/// The number of the last turn started in the record, or 0 before any.
///
/// It is asked for only inside a prompt, whose lines are the record's last ones: a rewind runs
/// only between prompts.
fn last_turn(lines: &[Line]) -> u32 {
    lines
        .iter()
        .rev()
        .find_map(|line| match line.entry {
            Entry::TurnStarted { turn, .. } => Some(turn),
            Entry::SessionStarted(_)
            | Entry::PromptStarted { .. }
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::ModelCallFailed { .. }
            | Entry::ModelCallStopped { .. }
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
        })
        .unwrap_or(0)
}

/// Passes an event to the client, waiting while its buffer is full.
async fn send(events: &Sender<Event>, event: Event) {
    // The send fails only once the client has stopped listening. The record on disk still gets
    // every line, so the event can go.
    let _ = events.send(event).await;
}

/// Waits for `work` until `left` has passed on `clock`, which drops it and returns none. When both
/// happen at once, the time is over.
async fn in_time<T>(
    work: impl Future<Output = T>,
    left: Duration,
    clock: &impl Clock,
) -> Option<T> {
    tokio::select! {
        biased;
        () = clock.sleep(left) => None,
        done = work => Some(done),
    }
}

/// What to say when Halter was stopped before it could look at the repositories after a command.
fn nobody_looked() -> GitFindings {
    GitFindings {
        not_looked: Some("Halter stopped while it ran".to_owned()),
        ..GitFindings::default()
    }
}

/// Whether a call to `tool` changes files by the program of an MCP server, so that Git repositories
/// are looked at around it. A tool of Halter's own writes nothing, or runs commands that are looked
/// after one by one.
fn writes_by_a_server(tool: &AddedTool) -> bool {
    tool.server.is_some() && tool.writes_workspace
}

/// What to tell the model about a repeat of a cut-off call to the tool `name`.
fn advice_on_a_repeat(name: &str, cannot_write_workspace: bool) -> &'static str {
    if name == VIEW || (name == EXPLORE && cannot_write_workspace) {
        SAFE_TO_REPEAT
    } else {
        MAY_HAVE_BEEN_DONE
    }
}

/// How an edit ends that was not made, since `ending` came before it.
fn not_edited(ending: &Ending) -> (ToolStatus, String) {
    let status = match ending {
        Ending::Cancelled | Ending::Abandoned(_) => ToolStatus::Cancelled,
        Ending::Exited(_)
        | Ending::Signalled(_)
        | Ending::TimedOut(_)
        | Ending::DiskFilled(_)
        | Ending::ClosedFileOpened(_)
        | Ending::CouldNotStart(_) => ToolStatus::Failed,
    };
    let why = match ending {
        Ending::CouldNotStart(problem) => problem.as_str(),
        _ => "the prompt was stopped or its time ran out first",
    };
    (status, format!("the edit was not made: {why}"))
}

/// Resolves once a stop was sent. The sender going away stops nothing.
async fn only_when_sent(stopped: oneshot::Receiver<()>) {
    if stopped.await.is_err() {
        pending::<()>().await;
    }
}

/// The live output of a call under way.
struct Watched {
    /// The record number of the call's `tool_call_started` line.
    seq: u64,
    pieces: Receiver<Piece>,
}

impl Watched {
    /// For a call whose output comes all at once.
    fn nothing() -> Watched {
        // With no sender left, the channel never gives a piece.
        let (_, pieces) = mpsc::channel(1);
        Watched { seq: 0, pieces }
    }
}

/// Waits for `running` to end, however long that takes. The first cancel sends `stop` and the
/// wait goes on. Each message that comes meanwhile is written at once, and each piece of output is
/// passed on. Returns what `running` gave, and whether it was asked to stop.
async fn until_done<T>(
    running: impl Future<Output = T>,
    stop: oneshot::Sender<()>,
    mut watched: Watched,
    inbox: &mut Inbox<impl Clock + Clone + 'static>,
    log: &mut Log,
    clock: &impl Clock,
    prompt: u32,
) -> Result<(T, bool), SessionError> {
    tokio::pin!(running);
    let mut stop = Some(stop);
    let mut dropped = Dropped::default();
    let seq = watched.seq;
    let done = loop {
        tokio::select! {
            biased;
            done = &mut running => break done,
            arrival = inbox.next() => match arrival {
                Arrival::Cancel => {
                    if let Some(stop) = stop.take() {
                        // The receiver lives in the call's future, which is still here.
                        let _ = stop.send(());
                    }
                }
                Arrival::Message(kept) => log.write_now(clock, kept.during(prompt))?,
                Arrival::Line(entry) => log.write_now(clock, entry)?,
                Arrival::Decide { .. } => {}
            },
            () = log.send_one() => {}
            // Last, so output that never pauses can't hold up a cancel or queued lines.
            Some(piece) = watched.pieces.recv() => pass_live(&log.events, &log.unsent, seq, piece, &mut dropped),
        }
    };
    // The last pieces were sent as the call ended, before its result line is written.
    while let Ok(piece) = watched.pieces.try_recv() {
        pass_live(&log.events, &log.unsent, seq, piece, &mut dropped);
    }
    Ok((done, stop.is_none()))
}

/// Waits for `work`, while each message that comes for the running prompt is written at once. A
/// cancel drops `work` and returns none. One that comes as `work` ends is left for the next step.
async fn unless_cancelled<T>(
    work: impl Future<Output = T>,
    inbox: &mut Inbox<impl Clock + Clone + 'static>,
    log: &mut Log,
    clock: &impl Clock,
    prompt: u32,
) -> Result<Option<T>, SessionError> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            done = &mut work => return Ok(Some(done)),
            arrival = inbox.next() => match arrival {
                Arrival::Cancel => return Ok(None),
                Arrival::Message(kept) => log.write_now(clock, kept.during(prompt))?,
                Arrival::Line(entry) => log.write_now(clock, entry)?,
                // No question is open while a snapshot is taken.
                Arrival::Decide { .. } => {}
            },
            () = log.send_one() => {}
        }
    }
}

/// Everything that can happen beside the session's own work: what the client sends, and the end of a
/// job.
struct Inbox<C> {
    jobs: SessionJobs<C>,
    titles: TitleCalls,
    commands: Commands,
    // False once every sender is gone, after which no command can come.
    open: bool,
    /// A cancel, or a close, taken from the channel and not acted on yet.
    cancel_waiting: bool,
    /// Whether a close has come, so the session ends once its prompt has.
    closing: bool,
    /// The question a cut-off prompt was carried on with, until its call's turn comes.
    open_question: Option<OpenQuestion>,
    /// A compaction that the user asked for, until the next turn.
    asked_to_compact: Option<AskedToCompact>,
    /// The messages that came while something ran outside of any prompt, or none while nothing does.
    for_next_prompt: Option<Vec<KeptMessage>>,
}

/// The commands for the session, in the order they came.
struct Commands {
    channel: Receiver<Command>,
    /// Those that came while the model wrote notes with no prompt running, oldest first.
    held: VecDeque<Command>,
}

/// What came with the ask for a compaction.
struct AskedToCompact {
    /// What the model is to keep in its notes.
    keep: Option<String>,
}

/// A question that was open when the session stopped, which the person can answer as soon as
/// they carry the prompt on.
struct OpenQuestion {
    call_id: String,
    // The first answer that came.
    answer: Option<PersonsAnswer>,
}

/// What the person answered, or none when they closed the question without an answer.
struct PersonsAnswer(Option<Decision>);

impl OpenQuestion {
    fn unanswered(call_id: String) -> OpenQuestion {
        OpenQuestion {
            call_id,
            answer: None,
        }
    }
}

/// The call whose question `step` waits on, if there is one. It is the first call left, since
/// no call starts while a question is open.
fn open_question(step: &Step) -> Option<String> {
    match step {
        Step::CloseCalls { not_started, .. } => not_started
            .first()
            .filter(|starting| matches!(starting.asked, Asked::Open { .. }))
            .map(|starting| starting.call.id.clone()),
        Step::NewPrompt { .. } | Step::EndPrompt { .. } | Step::CallModel { .. } => None,
    }
}

/// What can come in while a prompt runs.
enum Arrival {
    Cancel,
    Message(KeptMessage),
    Decide {
        call_id: String,
        /// None when the person gave no answer.
        decision: Option<Decision>,
    },
    /// The line of a setting that the person changed, or of a job that ended.
    Line(Entry),
}

/// What can come in while no prompt runs or waits.
enum WhileIdle {
    /// The next prompt.
    Prompt(KeptMessage),
    Preview(RewindTo),
    Differences(RewindTo),
    Changes,
    /// The line of a setting that the person changed, or of a job that ended.
    Line(Entry),
    Rewind(RewindTo),
    /// The notes for a change of profile that is about to come.
    NotesFor(Box<ChangedProfile>),
    /// An inspection of the work so far by this inspector.
    Inspection(Box<Helper>),
}

/// What can come in while a prompt that was cut off waits.
enum WithCutOff {
    Choice(Choice),
    Preview(RewindTo),
    Differences(RewindTo),
    Changes,
    /// The line of a setting that the person changed, or of a job that ended.
    Line(Entry),
}

/// What the person wants done with a prompt that was cut off.
enum Choice {
    CarryOn,
    /// Carry on, with a message for the model.
    CarryOnWith(KeptMessage),
    Stop,
    /// Stop, and then take the session back.
    Rewind(RewindTo),
}

/// A command that a call wants to start.
struct GatedCommand<'a> {
    /// The call's input as the model wrote it.
    input: &'a serde_json::Value,
    /// The input of a shell call with the command, which the hooks see.
    for_hooks: &'a serde_json::Value,
    command: &'a str,
    /// The granted credentials that the call lists.
    grants: &'a ListedKeys,
    starts: Starts<'a>,
}

/// What is known when a command may start.
struct MayStart {
    /// The snapshot before it, or none when none was taken.
    before: Option<String>,
    /// The ports of jobs that it reaches.
    reaches: OthersPorts,
    /// The check that let it.
    settled_by: SettledBy,
}

/// A call about to run, and what the record shows it was asked before.
#[derive(Debug)]
pub(crate) struct StartingCall {
    pub(crate) call: Call,
    pub(crate) asked: Asked,
}

/// An edit whose intent line is on disk and which never reached its file.
struct NotLanded {
    call_id: String,
    name: String,
    input: serde_json::Value,
    edit: EditInput,
    before_sha256: Option<String>,
    after_sha256: String,
    workspace_before: Option<String>,
}

/// How making a planned edit went.
struct EditMade {
    status: ToolStatus,
    /// What the model reads.
    output: String,
    took: Duration,
}

/// What came of the snapshot before a call.
enum Before {
    /// The call can start, with this snapshot before it, or none when none was taken.
    Ready {
        snapshot: Option<String>,
        /// What a question says of the files that the call would lose and the snapshot lacks.
        lost: Vec<Finding>,
    },
    /// The prompt ends for this reason, and the call does not start.
    Ended(EndReason),
}

/// What came of the snapshot after a call.
struct After {
    snapshot: Option<String>,
    /// Whether the prompt was stopped while the snapshot ran.
    stopped: bool,
}

/// What a call that has not started was asked before a resume, as the record shows it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asked {
    /// No question: the gate reads the call now.
    Nothing,
    /// Allowed: the call runs unless a refuse rule now stops it, or a script file the question
    /// showed is no longer as it was.
    Allowed(Shown),
    /// Refused, with no result yet.
    Refused {
        findings: Vec<Finding>,
        decided_by: DecidedBy,
    },
    /// A question with no decision, written at `asked_at`.
    Open {
        findings: Vec<Finding>,
        script_files: Vec<ScriptFile>,
        asked_at: Timestamp,
        /// Whether it is about the call's credentials alone, so that a yes says nothing about the
        /// command.
        about_keys: bool,
        /// What the reviewer already kept about it, when a review line follows the question.
        reviewed: Option<ReviewAnswer>,
    },
    /// An open question that a resume answers, by its flag or by the setting.
    AnsweredOnResume {
        findings: Vec<Finding>,
        script_files: Vec<ScriptFile>,
        asked_at: Timestamp,
        about_keys: bool,
        decided: (Decision, DecidedBy),
    },
}

/// What a question that was allowed showed. The answer covers nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) findings: Vec<Finding>,
    pub(crate) script_files: Vec<ScriptFile>,
}

/// What a question shows about the code a command runs.
#[derive(Debug, Default)]
struct ScriptsSeen {
    /// The script files it runs, which the answer is tied to.
    files: Vec<ScriptFile>,
    /// The files that changed in this session beside them, the first five.
    changed_beside: Vec<String>,
    /// How many more changed beside them.
    more_changed_beside: u64,
    /// Whether it runs project code no word of it points at.
    runs_unshown_code: bool,
}

/// The question about a command with these `findings` that runs the scripts `seen`.
fn command_question(findings: &[Finding], seen: ScriptsSeen) -> Question {
    Question::Command {
        findings: findings.to_vec(),
        script_files: seen.files,
        changed_beside: seen.changed_beside,
        more_changed_beside: seen.more_changed_beside,
        runs_unshown_code: seen.runs_unshown_code,
    }
}

fn sha256_of_input(input: &serde_json::Value) -> String {
    let input = serde_json::to_vec(input).expect("a JSON value converts to JSON");
    sha256_hex(&input)
}

/// What a question before a call is about.
#[derive(Clone, Copy)]
enum AskedAbout {
    /// A command.
    Command,
    /// A call to a tool beyond the shell and the edit tool.
    ToolCall,
}

impl AskedAbout {
    /// What a question before the call `checked` is about. Nothing asks about an edit or a call
    /// that does not fit its tool.
    fn before(checked: &Checked) -> AskedAbout {
        match checked {
            Checked::Shell { .. }
            | Checked::Job { .. }
            | Checked::Edit { .. }
            | Checked::Rejected(_) => AskedAbout::Command,
            Checked::Other { .. } => AskedAbout::ToolCall,
        }
    }
}

/// How a call's question came out.
enum Answer {
    /// Allowed, for what the question showed.
    Allowed(Shown),
    /// The call was refused and has its result; the prompt ends for the reason given, if any.
    Refused(Option<EndReason>),
}

/// How a review ended.
enum Reviewed {
    /// The reviewer's answer, or its lack of one.
    Answer(ReviewAnswer),
    /// The person answered the question while the review ran.
    ByPerson(Option<Decision>),
    /// The prompt was stopped while the review ran.
    Cancelled,
}

impl Commands {
    /// The next one, or none once every sender is gone. Dropping the future loses none.
    async fn receive(&mut self) -> Option<Command> {
        match self.held.pop_front() {
            Some(command) => Some(command),
            None => self.channel.recv().await,
        }
    }

    /// The next one that is there already.
    fn receive_now(&mut self) -> Option<Command> {
        let held = self.held.pop_front();
        held.or_else(|| self.channel.try_recv().ok())
    }
}

impl<C: Clock + Clone + 'static> Inbox<C> {
    /// Whether a command can still come. One that was held outlives the last sender.
    fn has_more(&self) -> bool {
        self.open || !self.commands.held.is_empty()
    }

    /// Resolves with a cancel or a close that comes while no prompt runs, and never once no command
    /// can come. Every other command is held for `receive`.
    async fn stopped_while_idle(&mut self) {
        while self.open {
            match self.commands.channel.recv().await {
                Some(Command::Cancel) => return,
                Some(Command::Close) => {
                    self.closing = true;
                    return;
                }
                Some(command) => self.commands.held.push_back(command),
                None => self.open = false,
            }
        }
        pending::<()>().await;
    }

    /// Resolves with the next cancel, message or line while a prompt runs, and never once no command
    /// can come and no job runs. A close counts as a cancel.
    async fn next(&mut self) -> Arrival {
        if self.take_cancel() {
            return Arrival::Cancel;
        }
        match self.next_while_open().await {
            Some(arrival) => arrival,
            None => Arrival::Line(next_line(&mut self.jobs, &mut self.titles).await),
        }
    }

    /// Resolves with the next cancel, message, answer or line, or with none once no command can
    /// come. A close counts as a cancel.
    async fn next_while_open(&mut self) -> Option<Arrival> {
        if self.take_cancel() {
            return Some(Arrival::Cancel);
        }
        while self.has_more() {
            tokio::select! {
                biased;
                command = self.commands.receive() => match command {
                    Some(command) => {
                        if let Some(arrival) = self.arrival(command) {
                            return Some(arrival);
                        }
                    }
                    None => self.open = false,
                },
                line = next_line(&mut self.jobs, &mut self.titles) => return Some(Arrival::Line(line)),
            }
        }
        None
    }

    /// Takes every command already in the channel, and returns the lines that the messages and
    /// the changed settings among them get in prompt `prompt`, and then those of the jobs that have
    /// ended. A cancel among them waits for `take_cancel`.
    fn take_lines(&mut self, prompt: u32) -> Vec<Entry> {
        let mut lines = Vec::new();
        while let Some(command) = self.commands.receive_now() {
            match self.arrival(command) {
                Some(Arrival::Message(kept)) => lines.push(kept.during(prompt)),
                Some(Arrival::Line(entry)) => lines.push(entry),
                Some(Arrival::Cancel) => self.cancel_waiting = true,
                // No other question is open between steps.
                Some(Arrival::Decide { call_id, decision }) => {
                    if let Some(question) = &mut self.open_question
                        && question.call_id == call_id
                    {
                        question.answer.get_or_insert(PersonsAnswer(decision));
                    }
                }
                None => {}
            }
        }
        while let Some(line) = self.jobs.next_line_already() {
            lines.push(line);
        }
        lines.extend(self.titles.next_line_already());
        lines
    }

    /// Keeps every message that comes from now on for the next prompt, since none runs. A cancel that
    /// came too late for the last prompt is dropped, so it does not stop what runs now.
    fn keep_messages(&mut self) {
        self.cancel_waiting = false;
        self.for_next_prompt = Some(Vec::new());
    }

    /// Hands over the messages that were kept, and keeps no more. A cancel that came too late for what
    /// ran is dropped, so it stops nothing else.
    fn give_kept_messages(&mut self) -> Vec<KeptMessage> {
        self.cancel_waiting = false;
        self.for_next_prompt.take().unwrap_or_default()
    }

    /// Lets `messages` start the next prompt, before anything that came since.
    fn start_with(&mut self, messages: Vec<KeptMessage>) {
        for message in messages.into_iter().rev() {
            let message = Command::MessageWithFiles(message);
            self.commands.held.push_front(message);
        }
    }

    /// Whether a cancel has been taken in and not acted on. It counts as acted on now.
    fn take_cancel(&mut self) -> bool {
        std::mem::take(&mut self.cancel_waiting)
    }

    /// Waits, while no prompt runs, for the next prompt's text or a rewind. Returns none once the
    /// session is to end: after a close, or once every sender is gone. A cancel is dropped.
    async fn next_while_idle(&mut self) -> Option<WhileIdle> {
        while self.has_more() && !self.closing {
            let command = tokio::select! {
                biased;
                command = self.commands.receive() => command,
                line = next_line(&mut self.jobs, &mut self.titles) => return Some(WhileIdle::Line(line)),
            };
            match command {
                Some(Command::Message(text)) => return Some(WhileIdle::Prompt(text.into())),
                Some(Command::MessageWithFiles(kept)) => return Some(WhileIdle::Prompt(kept)),
                Some(Command::PreviewRewind(to)) => return Some(WhileIdle::Preview(to)),
                Some(Command::ReadDifferences(to)) => return Some(WhileIdle::Differences(to)),
                Some(Command::ReadChanges) => return Some(WhileIdle::Changes),
                Some(Command::Change(change)) => {
                    return Some(WhileIdle::Line(changed(change)));
                }
                Some(Command::Rewind(to)) => return Some(WhileIdle::Rewind(to)),
                Some(Command::StopJob(job)) => self.jobs.stop_for_the_user(job),
                Some(Command::TitleParts(model)) => self.titles.model = model,
                Some(Command::WriteNotesFor(change)) => {
                    return Some(WhileIdle::NotesFor(change));
                }
                Some(Command::Inspect(inspector)) => {
                    return Some(WhileIdle::Inspection(inspector));
                }
                Some(Command::Compact { keep }) => {
                    self.asked_to_compact = Some(AskedToCompact { keep });
                }
                Some(
                    Command::Cancel
                    | Command::CarryOn
                    | Command::Decide { .. }
                    | Command::LeaveUnanswered { .. },
                ) => {}
                Some(Command::Close) | None => return None,
            }
        }
        None
    }

    /// Waits for the person to say what happens to a prompt that was cut off. Returns none once
    /// the session is to end with nothing chosen: after a close, or once every sender is gone.
    async fn next_choice(&mut self) -> Option<WithCutOff> {
        while self.has_more() {
            let command = tokio::select! {
                biased;
                command = self.commands.receive() => command,
                line = next_line(&mut self.jobs, &mut self.titles) => return Some(WithCutOff::Line(line)),
            };
            let choice = match command {
                Some(Command::CarryOn) => Choice::CarryOn,
                Some(Command::Message(text)) => Choice::CarryOnWith(text.into()),
                Some(Command::MessageWithFiles(kept)) => Choice::CarryOnWith(kept),
                Some(Command::Cancel) => Choice::Stop,
                Some(Command::Rewind(to)) => Choice::Rewind(to),
                Some(Command::PreviewRewind(to)) => return Some(WithCutOff::Preview(to)),
                Some(Command::ReadDifferences(to)) => return Some(WithCutOff::Differences(to)),
                Some(Command::ReadChanges) => return Some(WithCutOff::Changes),
                Some(Command::Change(change)) => {
                    return Some(WithCutOff::Line(changed(change)));
                }
                Some(Command::Compact { keep }) => {
                    self.asked_to_compact = Some(AskedToCompact { keep });
                    continue;
                }
                Some(Command::TitleParts(model)) => {
                    self.titles.model = model;
                    continue;
                }
                // No question is open before the prompt is carried on. And a session that was just
                // opened again has no job, since none outlives its process.
                Some(
                    Command::Decide { .. }
                    | Command::LeaveUnanswered { .. }
                    | Command::WriteNotesFor(_)
                    | Command::Inspect(_)
                    | Command::StopJob(_),
                ) => {
                    continue;
                }
                Some(Command::Close) | None => return None,
            };
            return Some(WithCutOff::Choice(choice));
        }
        None
    }

    /// What a message means while a prompt runs, or none for one that is kept for the next.
    fn message_arrival(&mut self, message: KeptMessage) -> Option<Arrival> {
        let Some(kept) = &mut self.for_next_prompt else {
            return Some(Arrival::Message(message));
        };
        kept.push(message);
        None
    }

    /// What a command means while a prompt runs, or none for one that means nothing then.
    fn arrival(&mut self, command: Command) -> Option<Arrival> {
        match command {
            Command::Message(text) => self.message_arrival(text.into()),
            Command::MessageWithFiles(kept) => self.message_arrival(kept),
            Command::Cancel => Some(Arrival::Cancel),
            Command::CarryOn
            | Command::PreviewRewind(_)
            | Command::ReadDifferences(_)
            | Command::ReadChanges
            | Command::WriteNotesFor(_)
            | Command::Inspect(_)
            | Command::Rewind(_) => None,
            Command::Compact { keep } => {
                self.asked_to_compact = Some(AskedToCompact { keep });
                None
            }
            Command::Close => {
                self.closing = true;
                Some(Arrival::Cancel)
            }
            Command::StopJob(job) => {
                self.jobs.stop_for_the_user(job);
                None
            }
            Command::TitleParts(model) => {
                self.titles.model = model;
                None
            }
            Command::Decide { call_id, decision } => Some(Arrival::Decide {
                call_id,
                decision: Some(decision),
            }),
            Command::LeaveUnanswered { call_id } => Some(Arrival::Decide {
                call_id,
                decision: None,
            }),
            Command::Change(change) => Some(Arrival::Line(changed(change))),
        }
    }
}

/// Waits for the next line that is not about the session's own steps: one of a job, or the one about a
/// call for a title. Dropping it loses none.
async fn next_line<C: Clock + Clone + 'static>(
    jobs: &mut SessionJobs<C>,
    titles: &mut TitleCalls,
) -> Entry {
    tokio::select! {
        biased;
        line = jobs.next_line() => line,
        line = titles.next_line() => line,
    }
}

/// The line that writes `change`, which the person made in the open session.
fn changed(change: SessionChange) -> Entry {
    assert!(
        change.profile.is_none(),
        "a change of model needs the session opened again"
    );
    Entry::SessionChanged(Box::new(change))
}

/// How the prompt at the end of `lines` ends when a model call fails and is not tried again.
pub(crate) fn end_after(failure: &ModelFailure, lines: &[Line]) -> EndReason {
    match failure {
        ModelFailure::ContextTooLong => EndReason::ContextFull {
            largest: largest_after_compaction(lines),
        },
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
        | ModelFailure::LocalModelStopped { .. }
        | ModelFailure::UnexpectedStatus { .. }
        | ModelFailure::BadReply { .. } => EndReason::ModelError {
            failure: failure.clone(),
        },
    }
}

/// Whether what was `shown` in a question names each of `losses`.
fn names_each(shown: Option<&Shown>, losses: &[Finding]) -> bool {
    let named = shown.map_or(&[][..], |shown| &shown.findings);
    losses.iter().all(|loss| named.contains(loss))
}

/// Which check settled that a command may start, when it was `shown` in a question or asks for the
/// credentials in `grants`.
fn settled_by(shown: Option<&Shown>, grants: &[String]) -> SettledBy {
    if shown.is_some() {
        SettledBy::Question
    } else if grants.is_empty() {
        SettledBy::NothingToDecide
    } else {
        SettledBy::EarlierAnswer
    }
}

/// The intent line of a call. `edit_hashes` are those of the file an edit changes, before and
/// after it, and `settled_by` is the check that let a command start.
fn started(
    call_id: &str,
    name: String,
    input: serde_json::Value,
    edit_hashes: Option<(Option<String>, String)>,
    workspace_before: Option<String>,
    settled_by: Option<SettledBy>,
) -> Entry {
    let (before_sha256, after_sha256) = match edit_hashes {
        Some((before, after)) => (before, Some(after)),
        None => (None, None),
    };
    Entry::ToolCallStarted {
        call_id: call_id.to_owned(),
        name,
        input: Box::new(input),
        before_sha256,
        after_sha256,
        workspace_before,
        server: None,
        cannot_write_workspace: false,
        settled_by,
    }
}

/// The result line of an edit whose intent line is on disk.
fn edit_finished(call_id: String, made: EditMade, workspace_after: Option<String>) -> Entry {
    Entry::ToolCallFinished {
        page: None,
        call_id,
        status: made.status,
        output: made.output,
        exit_code: None,
        duration_ms: Some(millis(made.took)),
        bytes_left_out: 0,
        output_file: None,
        network: None,
        workspace_after,
        closed_late: false,
        outside_text: false,
        addresses: Vec::new(),
        pictures: Vec::new(),
    }
}

/// The folders of the programs that install others for `tools`.
fn installers(tools: &[AddedTool]) -> impl Iterator<Item = PathBuf> {
    tools.iter().flat_map(|tool| match &tool.runner {
        ToolRunner::Install(installer) => installer.folders().to_vec(),
        ToolRunner::Tool(_)
        | ToolRunner::Helper(_)
        | ToolRunner::Report(_)
        | ToolRunner::Push(_) => Vec::new(),
    })
}

/// The result line of a call that never ran a tool.
pub(crate) fn finished(call_id: String, status: ToolStatus, output: String) -> Entry {
    Entry::ToolCallFinished {
        page: None,
        call_id,
        status,
        output,
        exit_code: None,
        duration_ms: None,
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

/// The result line of a call that an earlier process left running, with the snapshot taken since.
fn closed_late(mut line: Entry, after: Option<String>) -> Entry {
    if let Entry::ToolCallFinished {
        workspace_after,
        closed_late,
        ..
    } = &mut line
    {
        *closed_late = after.is_some();
        *workspace_after = after;
    }
    line
}

/// The line that closes a question nobody answered before its call was closed.
fn closed_question(call_id: String, waited: Duration) -> Entry {
    Entry::ApprovalDecided {
        call_id,
        decision: Decision::Refused,
        decided_by: DecidedBy::Cancel,
        waited_ms: millis(waited),
        editor: None,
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

/// The result text for a reply that does not fit the step asked for, which only a broken edit
/// mode gives.
fn unexpected_reply(reply: &EditReply) -> String {
    format!("the sandbox gave an answer that does not fit the edit: {reply:?}")
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, RwLock};

    use super::*;
    use crate::host_rule::HostRule;

    fn named_reviewer() -> Reviewer<()> {
        Reviewer {
            model: (),
            profile_path: "/home/example/.halter/reviewer.toml".to_owned(),
            profile: Profile::from_toml(
                "schema_version = 1\n[model]\nprovider = \"openai-compatible\"\n\
                 id = \"example-reviewer-1\"\nbase_url = \"http://localhost:8081/v1\"\n",
            )
            .expect("the profile is valid"),
            fallback: Fallback::Person,
            send_files: true,
            words_count: WordsCount::Always,
        }
    }

    #[test]
    fn an_edit_that_was_not_made_says_why() {
        let problem = Ending::CouldNotStart("no room".to_owned());
        let failed = "the edit was not made: no room".to_owned();
        assert_eq!(not_edited(&problem), (ToolStatus::Failed, failed));
        let (status, text) = not_edited(&Ending::Cancelled);
        assert_eq!(status, ToolStatus::Cancelled);
        assert!(text.contains("the prompt was stopped"), "{text}");
    }

    #[test]
    fn a_reviewer_is_told_the_sandboxs_hosts_and_is_needed_only_under_review() {
        let policy = Policy {
            allowed_hosts: vec!["registry.example.org".to_owned()],
            public_hosts: vec!["docs.example.org".to_owned()],
            ..Policy::default()
        };
        let rule = HostRule::new(&policy.allowed_hosts, &[])
            .and_then(|rule| rule.with_public_hosts(&policy.public_hosts))
            .expect("both are hosts");
        let public_hosts = PublicHosts::of(Arc::new(RwLock::new(rule)));
        let os = review_setup(
            WhenAsked::Review,
            SandboxSetting::Os,
            &policy,
            Some(public_hosts.clone()),
            Some(named_reviewer()),
        )
        .expect("a named reviewer sets up")
        .expect("a reviewer is kept under review");
        let reachable = |hosts: &[&str]| Some(hosts.iter().map(|&host| host.to_owned()).collect());
        assert_eq!(
            os.reachable_hosts(),
            reachable(&["registry.example.org", "docs.example.org"])
        );
        public_hosts.update("new.example.org", &["new.example.org".to_owned()]);
        public_hosts.update("docs.example.org", &[]);
        assert_eq!(
            os.reachable_hosts(),
            reachable(&["registry.example.org", "new.example.org"])
        );
        let outside = review_setup(
            WhenAsked::Review,
            SandboxSetting::Outside,
            &policy,
            None,
            Some(named_reviewer()),
        )
        .expect("a named reviewer sets up");
        assert!(outside.is_some_and(|review| review.reachable_hosts().is_none()));
        for other in [
            WhenAsked::Ask,
            WhenAsked::Wait,
            WhenAsked::Refuse,
            WhenAsked::Allow,
        ] {
            let reviewer = Some(named_reviewer());
            let kept = review_setup(other, SandboxSetting::Os, &policy, None, reviewer);
            assert!(matches!(kept, Ok(Some(_))), "{other:?}");
        }
        assert!(matches!(
            review_setup::<()>(WhenAsked::Review, SandboxSetting::Os, &policy, None, None),
            Err(SessionError::NoReviewer)
        ));
    }

    fn piece(text: &str) -> Piece {
        Piece {
            text: text.to_owned(),
            bytes_skipped: 0,
            bytes: text.len() as u64,
        }
    }

    #[test]
    fn output_waits_behind_a_queued_line_and_is_counted_as_skipped() {
        let (events, mut client) = mpsc::channel(8);
        let mut unsent = VecDeque::new();
        unsent.push_back(Event::MessageDelta {
            turn: 1,
            attempt: 1,
            text: "queued".to_owned(),
        });
        let mut dropped = Dropped::default();

        pass_live(&events, &unsent, 7, piece("held"), &mut dropped);
        assert!(
            client.try_recv().is_err(),
            "output went ahead of a queued line"
        );

        unsent.clear();
        pass_live(&events, &unsent, 7, piece("next"), &mut dropped);
        let passed = client.try_recv().expect("the piece found room");
        assert!(
            matches!(
                &passed,
                Event::ToolOutput { call_seq: 7, text, bytes_skipped: 4 } if text == "next"
            ),
            "{passed:?}"
        );
    }

    fn recorded(entries: Vec<Entry>) -> Vec<Line> {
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

    fn asked_hosts(call_id: &str, hosts: &[&str]) -> Entry {
        Entry::ApprovalRequested {
            call_id: call_id.to_owned(),
            input_sha256: "a".repeat(64),
            question: Question::Hosts {
                hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            },
        }
    }

    fn decided(call_id: &str, decision: Decision) -> Entry {
        Entry::ApprovalDecided {
            call_id: call_id.to_owned(),
            decision,
            decided_by: DecidedBy::Person,
            waited_ms: 0,
            editor: None,
        }
    }

    #[test]
    fn each_decision_answers_the_question_just_before_it_even_for_a_reused_id() {
        let lines = recorded(vec![
            asked_hosts("x", &["refused.example"]),
            decided("x", Decision::Refused),
            asked_hosts("x", &["allowed.example", "also.example:8443"]),
            decided("x", Decision::Allowed),
            Entry::ApprovalRequested {
                call_id: "y".to_owned(),
                input_sha256: "b".repeat(64),
                question: Question::Command {
                    findings: Vec::new(),
                    script_files: Vec::new(),
                    changed_beside: Vec::new(),
                    more_changed_beside: 0,
                    runs_unshown_code: false,
                },
            },
            decided("y", Decision::Allowed),
            asked_hosts("z", &["open.example"]),
        ]);
        assert_eq!(
            recorded_allowed_hosts(&lines, WhenAsked::Ask),
            ["allowed.example", "also.example:8443"]
        );
    }

    #[test]
    fn a_host_allowed_on_a_branch_that_was_left_is_asked_about_again() {
        let mut lines = recorded(vec![
            asked_hosts("w", &["kept.example"]),
            decided("w", Decision::Allowed),
            asked_hosts("x", &["left.example"]),
            decided("x", Decision::Allowed),
            asked_hosts("y", &["after.example"]),
            decided("y", Decision::Allowed),
        ]);
        assert_eq!(
            recorded_allowed_hosts(&lines, WhenAsked::Ask),
            ["kept.example", "left.example", "after.example"]
        );
        lines[4].parent = Some(1);
        assert_eq!(
            recorded_allowed_hosts(&lines, WhenAsked::Ask),
            ["kept.example", "after.example"]
        );
    }

    #[test]
    fn a_servers_last_switch_counts_whatever_a_rewind_leaves() {
        let switched = |servers: &[(&str, bool)]| {
            let servers = servers.iter().map(|&(name, on)| (name.to_owned(), on));
            Entry::SessionChanged(Box::new(SessionChange {
                servers: servers.collect(),
                ..SessionChange::default()
            }))
        };
        let mut lines = recorded(vec![
            asked_hosts("w", &[]),
            switched(&[("docs", false), ("github", false)]),
            switched(&[("github", true)]),
            asked_hosts("x", &[]),
        ]);
        // The last line follows the first, as after a rewind.
        lines[3].parent = Some(0);
        assert_eq!(recorded_servers_off(&lines), ["docs".to_owned()].into());
    }

    #[test]
    fn a_host_taken_back_stays_so_after_a_rewind_until_it_is_allowed_again() {
        let taken_back = Entry::SessionChanged(Box::new(SessionChange {
            hosts_taken_back: vec!["back.example".to_owned()],
            ..SessionChange::default()
        }));
        let mut lines = recorded(vec![
            asked_hosts("w", &["back.example", "kept.example"]),
            decided("w", Decision::Allowed),
            taken_back,
            asked_hosts("x", &["back.example"]),
            decided("x", Decision::Allowed),
        ]);
        assert_eq!(
            recorded_allowed_hosts(&lines, WhenAsked::Ask),
            ["kept.example", "back.example"]
        );
        // A rewind to the first answer leaves the line that took the host back.
        lines[3].parent = Some(1);
        assert_eq!(
            recorded_allowed_hosts(&lines[..4], WhenAsked::Ask),
            ["kept.example"]
        );
    }
}
