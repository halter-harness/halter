//! The lines of the session record: every step a session takes, as Rust types.
//!
//! Each line is one JSON object. A client sees the same bytes the record holds, and the record's
//! JSON Schema, `schemas/record.schema.json`, is generated from these types.

use std::collections::BTreeMap;
use std::fmt;

use jiff::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::approval::{DecidedBy, Decision, Question, ReviewAnswer, SettledBy};
use crate::boundary::Boundary;
use crate::changed_profile::ChangedProfile;
use crate::checkpoints::{CheckpointFailure, Checkpoints};
use crate::extensions::{HookEnding, HookTime, OfferedServer, OfferedSkill, SetHook};
use crate::helper_run::{HelperOutcome, HelperRole};
use crate::inspection::{DroppedFault, Fault, TaskPoint};
use crate::job_ending::JobEnding;
use crate::limits::Limits;
use crate::manifest::{BuildInfo, Manifest};
use crate::message_file::MessageFile;
use crate::model::{Block, ModelFailure, ProviderContent, StopReason, Usage};
use crate::more_tools::MoreTools;
use crate::nested_git::GitFindings;
use crate::network_use::NetworkUse;
use crate::pasted_text::PastedPart;
use crate::picture::SavedPicture;
use crate::receipt::{Receipt, RewindKind};
use crate::shown_page::ShownPage;
use crate::tool_word::ToolWord;
use crate::when_asked::WhenAsked;

/// The version of the record format this build writes.
///
/// Adding an optional field, a new kind of line or a new way a tool call can end keeps the
/// version. Removing a field, renaming one or changing what one means raises it, and so does a
/// line that a reader can't skip and still read a true conversation. Version 3 is the first in
/// which a line can follow one that is not just before it, so a reader has to follow each
/// line's parent.
///
/// A tool that only reads a record skips what it does not know. This crate's reader is
/// stricter: it refuses a record in a format it does not read, a line it cannot parse and a
/// field it does not know, because a resume that skipped one could repeat an action. Only a
/// last line that is not JSON at all is cut off, as a write cut short.
pub const SCHEMA_VERSION: u32 = 3;

/// The oldest version of the record format this build reads.
///
/// A session written in it keeps its version, and is carried on without the lines and fields
/// that arrived later.
pub const OLDEST_SCHEMA_VERSION: u32 = 2;

/// The first version of the record format with a place for checkpoints and rewinds.
pub const FIRST_VERSION_WITH_CHECKPOINTS: u32 = 3;

/// A rule that Halter's code applies during a session by sending the model a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Guard {
    /// Asks the model to check its work once, when a prompt would end as completed.
    FinishCheck,
    /// Tells the model once of the user's check, after Halter ran it before the work.
    CheckSet,
    /// Sends the model the output of the user's check when that failed on its work.
    Check,
    /// Tells the model once in a prompt that it would end while jobs are still running.
    RunningJobs,
    /// Sends the model the faults that an inspection of its work showed.
    Inspection,
    /// Tells the model that its reply was cut off at the output limit, so that it goes on.
    CutOffReply,
    /// Tells the model that its reply was empty, so that it goes on.
    EmptyReply,
    /// Tells the model that it wrote a tool call as text, so that it makes the call.
    TypedCall,
}

/// One line of the session record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Line {
    /// The line's position in the record, counted from 0.
    pub seq: u64,
    /// The `seq` of the line this one follows, or none for line 0. It is the line just before,
    /// except for a `rewound` line that took the conversation back, which follows its target.
    pub parent: Option<u64>,
    /// When the line was written, in UTC to the millisecond.
    #[serde(with = "millisecond_time")]
    #[schemars(with = "String", extend("format" = "date-time"))]
    pub ts: Timestamp,
    /// What happened.
    #[serde(flatten)]
    pub entry: Entry,
}

/// What the user changed in an open session. Each part but the opened folder holds until a later
/// change gives it again, whatever a rewind takes back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionChange {
    /// The policy's `public_hosts` as the session goes by them now, or none when they are as
    /// before. They hold in this process: a resume reads the policy file again.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<String>")]
    pub public_hosts: Option<Vec<String>>,
    /// The hosts that the user allowed for the session and took back. A later yes to one allows
    /// it again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hosts_taken_back: Vec<String>,
    /// The folder outside the project that the user opened to commands while they were asked about a
    /// copy into it. It counts like a yes to a question about the folder, so a rewind takes it back.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub opened_folder: Option<String>,
    /// The MCP servers that the user switched on (`true`) or off (`false`), by name. The model
    /// keeps the tools of one that is off, and each call to them is refused.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub servers: BTreeMap<String, bool>,
    /// The word that the user gave tools of MCP servers, by the name the model calls them by.
    /// It holds in this process: a resume goes by the policy file again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, ToolWord>,
    /// The hooks that the user switched on or off. It holds in this process: a resume goes by the
    /// policy file again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<SwitchedHook>,
    /// The skills that the user switched on or off. The next prompt tells the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<SwitchedSkill>,
    /// The tools that the model is offered from here on beside those it had, which stay for the
    /// rest of the session.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MoreTools")]
    pub more_tools: Option<Box<MoreTools>>,
    /// The profile the session goes by from its next request on, or none when it stays the same.
    /// Line 0 keeps the one the session began with.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ChangedProfile")]
    pub profile: Option<Box<ChangedProfile>>,
    /// The check that the user named or took away, or none when it stays the same. A resume keeps
    /// it.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CheckSetting")]
    pub check: Option<CheckSetting>,
    /// Who answers a call that needs a decision from here on, or none when it stays the same. The
    /// person switched it at the terminal, so they answer what a reviewer model doesn't. It holds
    /// in this process: a resume goes by its flags and the policy file again.
    // Left out of the line when absent, so the schema has no null for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WhenAsked")]
    pub when_asked: Option<WhenAsked>,
}

/// The command that tells whether the work is done, as the user set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckSetting {
    /// Halter runs this command. The work is done when it exits with 0.
    Command(String),
    /// No command is run.
    Off,
}

/// A hook that the user switched on or off in an open session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchedHook {
    /// The hook.
    pub hook: SetHook,
    /// Whether it runs from the next call on.
    pub on: bool,
}

/// A skill that the user switched on or off in an open session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchedSkill {
    /// The skill, as the session has it.
    pub skill: OfferedSkill,
    /// Whether commands can read it from here on.
    pub on: bool,
}

/// What a line of the record says happened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Entry {
    /// The session began. Always line 0, and written only there.
    // Boxed because it is many times larger than any other line, and there is only one of it.
    SessionStarted(Box<Manifest>),
    /// A prompt arrived: the task, or a later message from the user.
    PromptStarted {
        /// The prompt's number in the session, counted from 1.
        prompt: u32,
        /// What the user asked, with what the model is told of the files that came with it.
        text: String,
        /// The files that came with it, in their order.
        // Left out of the line when there are none, so a record without one reads and writes the
        // same bytes as before the field existed.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attached: Vec<MessageFile>,
        /// The long pastes in the text, in their order. A reviewer is not shown them, and takes none of
        /// their words for the user's own.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pasted: Vec<PastedPart>,
    },
    /// The user added a message while a prompt ran. It is written when it arrives, and the
    /// model sees it at the prompt's next model call, after the results of the calls running
    /// when it came.
    UserMessage {
        /// The prompt that was running.
        prompt: u32,
        /// What the user wrote, with what the model is told of the files that came with it.
        text: String,
        /// The files that came with it, in their order.
        // Left out of the line when there are none, as in `prompt_started`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attached: Vec<MessageFile>,
        /// The long pastes in the text, as in `prompt_started`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pasted: Vec<PastedPart>,
    },
    /// One of Halter's guards added a message for the model. It is written before the model
    /// call that will see it, and the model sees it as a user message. It is not the user's
    /// words, so nothing that shows what the user asked includes it.
    GuardMessage {
        /// The prompt that was running.
        prompt: u32,
        /// The guard that wrote it.
        guard: Guard,
        /// What the model is told.
        text: String,
    },
    /// A model call is about to be made.
    TurnStarted {
        /// The turn's number in its prompt, counted from 1.
        turn: u32,
        /// The SHA-256 of the request, in lowercase hex. The request itself is rebuilt from the
        /// record, so this is enough to check that a rebuild matches.
        request_sha256: String,
    },
    /// A model call failed. The text streamed during this attempt is void.
    ModelCallFailed {
        /// The turn the call belongs to.
        turn: u32,
        /// Which attempt failed, counted from 1.
        attempt: u32,
        /// Why it failed.
        failure: ModelFailure,
        /// How long the loop waits before the next attempt, or none if it gives up.
        retry_in_ms: Option<u64>,
        /// The tokens the attempt used as far as the server said before it failed, or none
        /// when it said nothing.
        usage: Option<Usage>,
        /// What those tokens cost in US dollars, or none without prices or without usage.
        cost_usd: Option<f64>,
    },
    /// A model call was stopped part way, by a cancel or by the prompt's time running out.
    ModelCallStopped {
        /// The turn the call belongs to.
        turn: u32,
        /// Which attempt was stopped, counted from 1.
        attempt: u32,
        /// The tokens the attempt used as far as the server said before it was stopped, or
        /// none when it said nothing.
        usage: Option<Usage>,
        /// What those tokens cost in US dollars, or none without prices or without usage.
        cost_usd: Option<f64>,
    },
    /// A model's reply arrived in full.
    AssistantMessage {
        /// The turn the reply belongs to.
        turn: u32,
        /// Why the model stopped.
        stop: StopReason,
        /// The text and tool calls in the reply.
        blocks: Vec<Block>,
        /// The tokens the call used, or none when the server did not report them.
        usage: Option<Usage>,
        /// What the call cost in US dollars, or none when the profile has no prices or the
        /// server did not report the tokens.
        cost_usd: Option<f64>,
        /// The model that answered, as the provider named it.
        model: String,
        /// The provider's own id for the backend that answered, or none when it sends none.
        // Left out of the line when absent, so a reply without it reads and writes the same
        // bytes as before the field existed. The schema then has no null for it either, since
        // the reader would refuse a null it cannot write back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        backend: Option<String>,
        /// The reply as the provider sent it, to be sent back on later turns.
        // Boxed, so a line is not many times the size of the other events a client reads.
        provider_content: Box<ProviderContent>,
    },
    /// A call needs a decision before it runs, or before its result is written.
    ///
    /// A question about a command comes before the call's `tool_call_started` line, since
    /// nothing has run. A question about hosts comes between that line and the call's result,
    /// since the command has run.
    ApprovalRequested {
        /// The id of the tool call in the reply.
        call_id: String,
        /// The SHA-256 of the call's input as the reply holds it, in lowercase hex. An approval
        /// holds for this input only.
        input_sha256: String,
        /// What is asked.
        question: Question,
    },
    /// The reviewer model answered a question, or gave no answer. It follows the question for
    /// the same call.
    ApprovalReviewed {
        /// The id of the tool call in the reply.
        call_id: String,
        /// The reviewer's profile file.
        profile: String,
        /// The model the profile names.
        model: String,
        /// What the reviewer said.
        #[serde(flatten)]
        answer: ReviewAnswer,
        /// The user's words an allow quoted, as the reviewer gave them. Empty for any other
        /// answer.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        quotes: Vec<String>,
        /// The tokens the review used.
        usage: Usage,
        /// What the review cost in US dollars, from the reviewer's prices, or none without them.
        cost_usd: Option<f64>,
        /// How long the review took.
        took_ms: u64,
    },
    /// A question was answered. It follows the question for the same call, and the review
    /// line when the reviewer decided.
    ApprovalDecided {
        /// The id of the tool call in the reply.
        call_id: String,
        /// The answer.
        decision: Decision,
        /// Who or what answered.
        decided_by: DecidedBy,
        /// How long the session waited for the answer, across every process that held it.
        waited_ms: u64,
        /// The editor the answer came through, as it names itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        editor: Option<String>,
    },
    /// A tool is about to run. Written before the tool starts, so a resume knows it may have run.
    ToolCallStarted {
        /// The id of the tool call in the reply.
        call_id: String,
        /// The tool.
        name: String,
        /// The tool's input.
        // Boxed, so a line is not many times the size of the other events a client reads.
        input: Box<serde_json::Value>,
        /// For an edit, the file's SHA-256 before it.
        ///
        /// None when the file does not exist yet, or when the tool is not an edit.
        before_sha256: Option<String>,
        /// For an edit, the SHA-256 the file will have after it.
        ///
        /// None when the tool is not an edit. With `before_sha256` it tells a resume whether an
        /// interrupted edit landed.
        after_sha256: Option<String>,
        /// The snapshot of the workspace taken just before the call, or none when there is none.
        // Left out of the line when absent, so a call without one writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_before: Option<String>,
        /// The MCP server the call goes to, or none for one of Halter's own tools.
        // Left out of the line when absent, so a call to Halter's tools writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "CalledServer")]
        server: Option<CalledServer>,
        /// Whether neither the tool nor a hook after the call can change the workspace, so the
        /// call has no snapshots and a rewind has nothing of it to take back.
        // Left out of the line when false, so a command or an edit writes the line as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cannot_write_workspace: bool,
        /// Which of Halter's checks settled that a command may start, or none when the call runs no
        /// command. A command that was refused has no such line. The line of a hook or of an
        /// answer says what refused it, or else its result does.
        // Left out of the line when absent, so any other call writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "SettledBy")]
        settled_by: Option<SettledBy>,
    },
    /// A tool call ended. Every tool call in a complete reply gets exactly one of these.
    ToolCallFinished {
        /// The id of the tool call in the reply.
        call_id: String,
        /// How the call ended.
        status: ToolStatus,
        /// What the model will be shown.
        output: String,
        /// The command's exit code, or none when no command ran to its end.
        exit_code: Option<i32>,
        /// How long the tool ran.
        ///
        /// None when it never started, as with a call that an MCP server was never sent, or when
        /// a resume closed the call and could not time it.
        duration_ms: Option<u64>,
        /// How many bytes of output were cut from the middle to keep it short.
        bytes_left_out: u64,
        /// Where the whole output was saved, as a path inside the session folder, or none when
        /// it was short or could not be saved.
        // Left out of the line when absent, so a result without it reads and writes the same
        // bytes as before the field existed, and the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        output_file: Option<String>,
        /// The hosts the call's command or its MCP server reached and was refused through its
        /// proxy, or none when there is no proxy, the call ran neither or it asked for no host.
        // Left out of the line when absent, so a result without it reads and writes the same
        // bytes as before the field existed, and the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "NetworkUse")]
        // Boxed because few calls have one, and it would make every line larger.
        network: Option<Box<NetworkUse>>,
        /// The snapshot of the workspace taken just after the call, or none when there is none.
        // Left out of the line when absent, so a call without one writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_after: Option<String>,
        /// Whether a later process took that snapshot, because the one that ran the call
        /// stopped. The two snapshots then differ by whatever anyone changed in between.
        // Left out of the line when false, so any other call writes the line as before.
        #[serde(default, skip_serializing_if = "is_false")]
        closed_late: bool,
        /// Whether the output is outside text: it came from the web tools or an MCP server, so
        /// anyone may have written it.
        // Left out of the line when false, so any other call writes the line as before.
        #[serde(default, skip_serializing_if = "is_false")]
        outside_text: bool,
        /// Every address a web search returned, in its order. The output may be cut short or
        /// cleared, and this list stays whole.
        // Left out of the line when empty, so any other call writes the line as before.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        addresses: Vec<String>,
        /// The pictures the model is shown with the output, in their order.
        // Left out of the line when empty, so any other call writes the line as before.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pictures: Vec<SavedPicture>,
        /// The page the call showed the user, or none when it showed none.
        // Left out of the line when absent, so any other call writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "ShownPage")]
        // Boxed because few calls have one, and it would make every line larger.
        page: Option<Box<ShownPage>>,
    },
    /// The user changed a setting of the open session.
    SessionChanged(Box<SessionChange>),
    /// One of the user's hooks ran for a call, or should have and could not start. One before
    /// the call has its line before the call's `tool_call_started`, and one after the call has
    /// its line just before the call's result.
    HookFinished {
        /// The id of the tool call in the reply.
        call_id: String,
        /// When the hook runs.
        when: HookTime,
        /// The hook's program and its arguments.
        command: Vec<String>,
        /// How it ended.
        ending: HookEnding,
        /// How long it ran, or 0 when it never started.
        duration_ms: u64,
    },
    /// A command had added something to Git repositories in the workspace that could start a program
    /// outside the sandbox. Written just after the command ended, and before its result. One for a
    /// command of a helper stands in the helper's record and in the session's.
    GitChecked {
        /// The id of the tool call that ran the command, asked the helper or started the job that was
        /// cut off. It is none for the user's check, and for what is found once a prompt or the jobs
        /// have ended.
        call_id: Option<String>,
        /// What it added, and whether it is gone.
        findings: GitFindings,
    },
    /// A snapshot of the workspace could not be taken. The work goes on without it.
    CheckpointFailed {
        /// The id of the tool call the snapshot was for, or none when it was for no call.
        call_id: Option<String>,
        /// Why it could not be taken.
        failure: CheckpointFailure,
    },
    /// A rewind is about to change files. Written before the first one is touched, so whatever
    /// opens the session next can finish a rewind that was cut off.
    RewindStarted {
        /// The `seq` of the line the rewind goes back to. The line after it starts a prompt, or
        /// it is the last line of a branch that an earlier rewind left.
        target: u64,
        /// What the rewind takes back.
        kind: RewindKind,
        /// Whether it also puts back what changed while a command was cut off.
        include_interrupted: bool,
        /// Whether to put back what changed between two calls while a background job ran as well.
        // Left out of the line when it is not, so a rewind without it writes the line as before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        include_job_changes: bool,
        /// The snapshot of the workspace taken before the rewind, or none when there is none.
        workspace_before: Option<String>,
    },
    /// A rewind is done. A rewind that took the conversation back has its target as its parent,
    /// so what follows carries on from there. After any other rewind the conversation goes on.
    Rewound {
        /// The `seq` of the line the rewind went back to.
        target: u64,
        /// What the rewind took back.
        kind: RewindKind,
        /// What it did and what it could not do.
        receipt: Box<Receipt>,
        /// What the model is told about it, or none when there is nothing it has to know. The
        /// model sees it as a user message.
        message: Option<String>,
        /// The snapshot of the workspace taken after the rewind, or none when there is none.
        workspace_after: Option<String>,
        /// Whether a later process finished the rewind, because the one that began it stopped.
        /// The rewind's two snapshots then differ by whatever anyone changed in between.
        closed_late: bool,
    },
    /// Old tool output was cleared to keep the requests inside the model's window. From here
    /// on, the output of every result up to `through_seq` is replaced in each request by a line
    /// that says it was cleared. The calls stay in the history.
    ContextCleared {
        /// The `seq` of the newest `tool_call_finished` line whose output is cleared.
        through_seq: u64,
        /// How many results this line clears that were not cleared before.
        results: u32,
        /// How many bytes of output those results held.
        bytes: u64,
    },
    /// Old pictures were cleared, since there were too many for one conversation. From here on, each
    /// picture of a line up to `through_seq` is replaced in each request by a line that names its
    /// saved copy.
    PicturesCleared {
        /// The `seq` of the newest line whose pictures are cleared.
        through_seq: u64,
        /// How many pictures this line clears that were not cleared before.
        pictures: u32,
    },
    /// Saved copies of pictures are gone or changed. From here on, each request has a line in the
    /// place of each such picture.
    PicturesMissing {
        /// The copies, each by its path inside the session folder.
        files: Vec<String>,
    },
    /// The model was asked for notes on the work so far, before older turns leave its view. It is
    /// written however the call ended, since the provider bills a failed or stopped one too.
    NotesWritten {
        /// The model that was asked, by the name in its profile.
        model: String,
        /// The notes, or empty when there are none.
        text: String,
        /// The tokens the call used, or none when the server did not report them.
        usage: Option<Usage>,
        /// What the call cost in US dollars, or none without prices or without usage.
        cost_usd: Option<f64>,
        /// Why there are no notes, or none when there are.
        failure: Option<NotesFailure>,
        /// What the user asked the model to keep in them, or none when they did not say.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        asked_to_keep: Option<String>,
    },
    /// The model was asked beside the work which part of it the newest steps belong to, and what to call
    /// that part. Only a client that wants titles to show has it asked. It is written however the call
    /// ended, since the provider bills a failed or stopped one too. No request of the conversation holds
    /// any of it.
    PartTitled {
        /// The model that was asked, by the name in its profile.
        model: String,
        /// The `seq` of the line that starts the newest step the model was told of.
        through_seq: u64,
        /// The `seq` of the line that starts the first step of a new part, or none when the steps go on
        /// with the part before them.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "u64")]
        new_part_from: Option<u64>,
        /// What the part is for, in a few words, or empty when there is no title. It takes the place of
        /// an earlier title of the same part.
        title: String,
        /// What the model said of the part so far, which the next such call gets to read. Later steps can
        /// make it wrong, so nothing shows it.
        so_far: String,
        /// The tokens the call used, or none when the server did not report them.
        usage: Option<Usage>,
        /// What the call cost in US dollars, or none without prices or without usage.
        cost_usd: Option<f64>,
        /// Why there is no title, or none when there is one.
        failure: Option<TitleFailure>,
    },
    /// The older turns left the model's view to keep the requests inside its window. From here on,
    /// each request has the texts of this line in place of the lines up to `through_seq`. Those
    /// stay in the record.
    Compacted {
        /// What made it due.
        because: CompactionCause,
        /// The `seq` of the newest line that the requests no longer show.
        through_seq: u64,
        /// What the model reads about the turns that left with this compaction.
        digest: String,
        /// Every message of the user's up to `through_seq`, in place of the ones an earlier
        /// compaction wrote.
        user_words: String,
        /// The digests of earlier compactions that were made shorter, oldest first.
        shortened: Vec<ShortenedDigest>,
        /// How many tool calls left with this compaction.
        calls: u32,
        /// How many messages of the user's `user_words` holds.
        user_messages: u32,
        /// How many tokens the next request was estimated at before.
        tokens_before: u64,
        /// How many bytes of text the requests no longer hold, before the texts of this line are
        /// added.
        bytes_removed: u64,
    },
    /// The user's check is about to run.
    CheckStarted {
        /// The command.
        command: String,
        /// Whether it runs with bash's `pipefail`, so that it fails when a program in a pipe does.
        #[serde(default, skip_serializing_if = "is_false")]
        pipefail: bool,
        /// The snapshot of the workspace taken just before it, or none when there is none.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_before: Option<String>,
    },
    /// The user's check ended. Only one that ran to its end with the exit code 0 is a pass.
    CheckFinished {
        /// How it ended, in the words for a command of the model's.
        status: ToolStatus,
        /// The output, cut as a command's is.
        output: String,
        /// The exit code, or none when it did not run to its end.
        exit_code: Option<i32>,
        /// How long it ran, or none when it never started.
        duration_ms: Option<u64>,
        /// How many bytes of output were cut from the middle to keep it short.
        bytes_left_out: u64,
        /// Where the whole output was saved, as a path inside the session folder, or none when
        /// it was short or could not be saved.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        output_file: Option<String>,
        /// The hosts it reached and was refused through the proxy, or none when there is no proxy
        /// or it asked for no host.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "NetworkUse")]
        network: Option<Box<NetworkUse>>,
        /// The snapshot of the workspace taken just after it, or none when there is none.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_after: Option<String>,
    },
    /// A background job is about to start. Written before its sandbox starts, inside the call that
    /// starts it, so a job with no `job_ended` line may have run.
    JobStarted {
        /// The job's number, counted from 1. No other job of the session ever has it.
        job: u32,
        /// The id of the tool call that starts it.
        call_id: String,
        /// The command.
        command: String,
        /// The ports it serves.
        ports: Vec<u16>,
        /// Where its output is saved, as a path inside the session folder.
        output_file: String,
        /// The snapshot of the workspace taken just before it, or none when there is none.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_before: Option<String>,
    },
    /// A background job ended, and none of its processes is left. Each one that started gets one of
    /// these.
    JobEnded {
        /// The job's number.
        job: u32,
        /// How it ended.
        #[serde(flatten)]
        ending: JobEnding,
        /// How long it ran, or none when it never started or nobody can tell.
        ran_ms: Option<u64>,
        /// How many bytes it printed, or none when nobody counted them.
        output_bytes: Option<u64>,
        /// The hosts it reached and was refused through its proxy, or none when there is no proxy
        /// or it asked for no host. Whoever makes the line hides the granted credentials in them,
        /// as for a call.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "NetworkUse")]
        network: Option<Box<NetworkUse>>,
        /// The snapshot of the workspace taken just after it, or none when there is none.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_after: Option<String>,
    },
    /// A helper is about to start: a second conversation inside the session.
    HelperStarted {
        /// The helper's number, counted from 1. No other helper of the session ever has it.
        helper: u32,
        /// What it is there for.
        role: HelperRole,
        /// The model, by the name in its profile.
        model: String,
        /// The id of the tool call it runs for, or none for an inspector, which no call asks for.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        call_id: Option<String>,
        /// Its own record, as a path inside the session folder.
        record: String,
        /// The snapshot of the workspace taken just before it, or none when there is none. Only an
        /// inspector has one, since no other helper can change a file.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_before: Option<String>,
    },
    /// A helper ended. Each one that started gets one of these.
    HelperEnded {
        /// The helper's number.
        helper: u32,
        /// How it ended.
        #[serde(flatten)]
        outcome: HelperOutcome,
        /// What its model calls used, failed and stopped ones too.
        used: Totals,
        /// Whether it read outside text, which anyone may have written. The session then counts as
        /// having read it too.
        // Left out of the line when false, as in `tool_call_finished`.
        #[serde(default, skip_serializing_if = "is_false")]
        outside_text: bool,
        /// The hosts that its commands reached and were refused, or none when there was no proxy or
        /// it was asked for no host.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "NetworkUse")]
        network: Option<Box<NetworkUse>>,
    },
    /// An inspection of the work is over, and what it changed was put back as far as Halter can.
    /// Each inspector that ended gets one, after its `helper_ended`, however it ended.
    Inspected {
        /// The inspector's number.
        helper: u32,
        /// What the work must do, as the inspector read it in the task.
        points: Vec<TaskPoint>,
        /// The faults it showed.
        findings: Vec<Fault>,
        /// The faults it reported that did not count.
        dropped: Vec<DroppedFault>,
        /// The files of the workspace that it changed and Halter put back.
        put_back: Vec<String>,
        /// The files that it changed and that may not be as they were. For those that no snapshot
        /// covers, such as in an ignored folder, the folder stands in their place.
        // Left out of the line when there are none.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        not_put_back: Vec<String>,
        /// Whether the project's repository is not as it was before it: its commit, a branch,
        /// a tag, a stash or what is staged.
        repository_moved: bool,
        /// The snapshot of the workspace taken once the files were put back, or none when there is
        /// none.
        // Left out of the line when absent, so the schema has no null for it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "String")]
        workspace_after: Option<String>,
    },
    /// A new process took over the record.
    SessionResumed {
        /// The build that took over.
        halter: Box<BuildInfo>,
        /// How many bytes of a last write that was cut short were cut off the file.
        bytes_cut: u64,
        /// The tool calls that may have been interrupted part way, by call id.
        calls_in_doubt: Vec<String>,
        /// The caps for this process.
        limits: Limits,
        /// The boundary this process runs under, when it differs from line 0's. None when it is
        /// the same, and always for a session whose line 0 has no boundary.
        // Left out of the line when absent, so a resume without it writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Boundary")]
        boundary: Option<Box<Boundary>>,
        /// Whether this process takes checkpoints, or none for a session from before Halter
        /// had them.
        // Left out of the line when absent, so a resume without it writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Checkpoints")]
        checkpoints: Option<Checkpoints>,
        /// The MCP servers this process can use, each with the tools it can use and the user's
        /// words on them now, when that differs from what the model is offered. None when it is the
        /// same.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Vec<OfferedServer>")]
        servers: Option<Vec<OfferedServer>>,
        /// The skills whose files commands can read in this process, when some of line 0's were
        /// taken from them. None when it is all of them, or when the process ran no command, as in
        /// a rewind. The model's list still names each.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Vec<OfferedSkill>")]
        skills: Option<Vec<OfferedSkill>>,
    },
    /// A prompt ended. The session can take another prompt after this.
    PromptEnded {
        /// The prompt that ended.
        prompt: u32,
        /// Why it ended.
        #[serde(flatten)]
        end: EndReason,
        /// What this prompt used, its helpers included. Their turns are not in it.
        prompt_totals: Totals,
        /// What the whole session has used so far, counted in the same way.
        session_totals: Totals,
        /// The part of `prompt_totals` that its helpers used, with their own turns, or none when it
        /// had no helper.
        // Left out of the line when absent, so a prompt without one writes the line as before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Totals")]
        helper_totals: Option<Box<Totals>>,
        /// The faults that the prompt's last inspection showed and that nobody has fixed since.
        // Left out of the line when there are none, so a prompt without one writes the line as
        // before.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        open_findings: Vec<Fault>,
    },
}

/// Why the model gave no notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum NotesFailure {
    /// The call failed.
    ModelError {
        /// How.
        failure: ModelFailure,
    },
    /// The call was stopped part way, by a cancel or by the prompt's time running out.
    Stopped,
    /// The reply held no text, or was refused.
    NoText,
}

/// Why the model gave no title for a part of the work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum TitleFailure {
    /// The call failed.
    ModelError {
        /// How.
        failure: ModelFailure,
    },
    /// The call took too long, or the session was closed meanwhile.
    Stopped,
    /// The reply was not one that the model was asked for.
    NotUsable,
}

/// What made a compaction due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompactionCause {
    /// The next request was estimated at the session's limit or more.
    Limit,
    /// The provider refused a request as too long.
    TooLong,
    /// The user asked for it.
    Asked,
}

/// The digest of an earlier compaction, made shorter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShortenedDigest {
    /// The `seq` of the `compacted` line that wrote the digest.
    pub seq: u64,
    /// What the model reads in its place from here on.
    pub digest: String,
}

/// The MCP server a call goes to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CalledServer {
    /// The name the user gave the server in the policy file.
    pub name: String,
    /// The server's own name for the tool.
    pub tool: String,
    /// The host of a server at an address, or none for a program that Halter runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub host: Option<String>,
}

/// How a tool call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    /// The tool ran. For the shell this includes a command that exited with an error code.
    Completed,
    /// The tool could not do its job, such as an edit whose text was not found.
    Failed,
    /// The command passed its time limit and was stopped.
    TimedOut,
    /// The prompt was cancelled while the tool ran.
    Cancelled,
    /// The prompt ended before this call's turn came.
    NotRun,
    /// The call named no known tool, or its input did not fit the tool's schema. Nothing ran.
    Rejected,
    /// Nobody can tell how far the tool got: the harness stopped while it ran, or the call was
    /// sent to an MCP server or the web and no answer came.
    Unknown,
    /// The boundary refused the call before it ran, so nothing ran.
    // Not the end reason `Refused`, which is the model declining a task, so the code names
    // the two apart.
    #[serde(rename = "refused")]
    RefusedByBoundary,
}

/// Why a prompt ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum EndReason {
    /// The model finished and asked for no more tools.
    Completed,
    /// The prompt used all its turns.
    TurnCap,
    /// The prompt used all its time.
    TimeCap,
    /// The session spent all it may spend.
    CostCap,
    /// The session has a cost cap, and a reply's cost could not be counted because the server
    /// did not report its tokens.
    CostUnknown,
    /// Someone cancelled the prompt.
    Cancelled,
    /// The model declined to answer.
    Refused,
    /// The model's reply was cut off at its output limit.
    OutputLimit,
    /// The model's reply was empty or held a tool call written as text, so nobody knows whether
    /// the work is done.
    NoUsableReply,
    /// The conversation outgrew the model's context window, or the limit it is kept under.
    ContextFull {
        /// The part of the next request that takes the most room, when a compaction could not bring
        /// that request under the limit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "LargestPart")]
        largest: Option<LargestPart>,
    },
    /// The model said it was done, and the user's check still failed after the last try.
    CheckFailed,
    /// The model said it was done, and the user's check could not be run to its end.
    CheckNotRun,
    /// The model call still failed after its retries.
    ModelError {
        /// The last failure.
        failure: ModelFailure,
    },
}

/// The part of a request that takes the most room in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LargestPart {
    /// What it is.
    pub part: RequestPart,
    /// The `seq` of the line that holds it, or none when it isn't one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub seq: Option<u64>,
    /// Its size in tokens, estimated from its text.
    pub tokens: u64,
}

impl fmt::Display for LargestPart {
    /// Names the part for the user, such as `one of your messages, about 350K tokens`.
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let part = match self.part {
            RequestPart::Fixed => "the system prompt with the tools, skills and notes",
            RequestPart::UserMessage => "one of your messages",
            RequestPart::HalterMessage => "a message from Halter to the model",
            RequestPart::Reply => "one reply of the model",
            RequestPart::ToolResult => "the result of one tool call",
            RequestPart::Digests => "the digests of the older turns",
            RequestPart::UserWords => "the block of your earlier messages",
        };
        write!(to, "{part}, about {}K tokens", self.tokens.div_ceil(1000))
    }
}

/// A kind of thing that a request holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequestPart {
    /// What every request starts with: the system prompt, the tool specs, the list of skills and the
    /// user's notes.
    Fixed,
    /// A message of the user's.
    UserMessage,
    /// A message that Halter wrote.
    HalterMessage,
    /// A reply of the model's.
    Reply,
    /// The result of a tool call.
    ToolResult,
    /// The digests of the turns that left the model's view, together.
    Digests,
    /// The block of the user's words that a compaction makes.
    UserWords,
}

/// What a prompt or a session has used.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Totals {
    /// Model calls that got a reply.
    pub turns: u32,
    /// Tokens the server reported, added up over every attempt, failed and stopped ones too.
    pub usage: Usage,
    /// Cost in US dollars of those tokens, or none when the profile has no prices or a reply's
    /// tokens were not reported.
    pub cost_usd: Option<f64>,
}

// Serde hands the field over by reference.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls it with a reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// Writes a timestamp in UTC with exactly three digits of fraction, so every line has the same
/// shape and the record sorts as text.
pub(crate) mod millisecond_time {
    use jiff::Timestamp;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        time: &Timestamp,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{time:.3}"))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Timestamp, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}
