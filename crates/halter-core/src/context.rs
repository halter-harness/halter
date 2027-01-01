//! The context builder: turns a session record into the next model request.
//!
//! It keeps no memory of its own. The same lines always give the same request, byte for byte.
//! In a record with no branches, each request only adds to the end of the one before it, which
//! keeps a provider's reasoning blocks valid and its prompt cache warm. A clear or a compaction
//! changes what came before once, and later requests only add to the end again.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use serde_json::Value;

use crate::active_path::active_path;
use crate::changed_profile::{RepliesNow, profile_now};
use crate::compacted_view::{CompactedView, compacted_view, is_message};
use crate::event::{Entry, Line, ToolStatus};
use crate::job_ending::JobEnding;
use crate::job_input::JOB;
use crate::job_texts::ended_line;
use crate::manifest::Manifest;
use crate::message_file::{MessageFile, sent_as_pictures};
use crate::model::{
    Block, CLEARED_NOT_SAVED_LINE, CLEARED_PICTURE_LINE, CLEARED_SAVED_LINE, MISSING_PICTURE_LINE,
    Message, ModelRequest, ProviderContent, StopReason, ToolResult, UNREADABLE_PICTURE_LINE,
};
use crate::more_tools::{last_added, offered_tools, system_prompt_now};
use crate::notes;
use crate::picture::{Picture, PictureBytes, SavedPicture};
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
/// - `system`, `tools`, the output limit and the effort come from line 0 and the changes the user
///   made since, never from the build that is running, so a resumed session sends what it sent
///   before. The lines up to an old turn give the request of that turn, whatever changed later.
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
///   which both API formats refuse in the middle of a history. White space is no text. Lines
///   that are not messages, such as `turn_started`, are left out too.
/// - A reply of another model than the one in force keeps its text and its calls and loses that
///   model's own copy, with the reasoning in it. Its calls get ids made from their place in the
///   conversation, since some models use one id twice and some providers refuse the form of another's.
/// - After a change to a model that isn't known to read pictures, a line that names the saved copy
///   stands in place of each one. They are back once a model that reads them is in force.
/// - Results are paired with calls only within the reply they follow, so a call id that a
///   provider reuses in a later reply cannot pick up an earlier result.
/// - A result is marked as an error unless its status is `completed`.
/// - A result whose line is at or before the `through_seq` of a `context_cleared` line on the
///   path is marked as cleared, so the adapter has it cleared: by showing the cleared line in
///   place of its output, or by asking the provider's server to clear it. The line for a tool
///   beyond the shell and the edit tool names the saved output. A clear changes the
///   request once, at its first cleared result, and each later request only adds to the end
///   again.
/// - After a compaction, the lines up to the `through_seq` of the newest `compacted` line on the path
///   give way to the user's first message, the digest of each compaction and the block of the user's
///   words, in this order and as those lines hold them. The rest follows as before, and the replies
///   from before that compaction are marked, since what came before them has changed.
/// - The pictures of a result, and those the user added to a message, go with it, without their
///   bytes. One that a `pictures_missing` line on the path names is left out, and so is one whose
///   line is at or before the `through_seq` of a `pictures_cleared` line. The text ends with a line in
///   its place. The replies between it and what left it out are marked, since what came before them
///   has changed.
/// - The replies from before the newest line that gave the session more tools are marked too, since
///   the tools and the system prompt come before every message.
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
    let model = &profile_now(lines).unwrap_or(&manifest.profile).model;
    let mut messages = Messages {
        opening: opening(manifest),
        cleared_through: cleared_through(rest),
        before_words: told_before_words(lines, &path),
        missing_pictures: missing_pictures(rest),
        cleared_pictures: cleared_pictures(rest),
        offered: &tools,
        changed_by: last_added(lines),
        replies: RepliesNow::of(lines),
        ..Messages::default()
    };
    let compacted = compacted_view(rest);
    let through = compacted.as_ref().map_or(0, |view| view.through_seq);
    let (covered, newest) = rest.split_at(rest.partition_point(|line| line.seq <= through));
    if let Some(view) = compacted {
        messages.add_compacted(covered, &view)?;
    }
    for line in newest {
        messages.add(line)?;
    }
    let messages = messages.finish()?;
    Ok(ModelRequest {
        system: system_prompt_now(manifest, lines),
        tools: tools.into_owned(),
        messages,
        max_output_tokens: model.max_output_tokens,
        effort: model.effort,
    })
}

/// What goes at the top of the first user message: the project instructions, the list of skills
/// and the notes, in the order of how seldom each changes.
pub(crate) fn opening(manifest: &Manifest) -> String {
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

/// The saved pictures that `pictures_missing` lines on the path name, each with the numbers of those
/// lines, oldest first.
fn missing_pictures<'a>(path: &[&'a Line]) -> HashMap<&'a str, Vec<u64>> {
    let mut missing: HashMap<&str, Vec<u64>> = HashMap::new();
    for line in path {
        if let Entry::PicturesMissing { files } = &line.entry {
            for file in files {
                missing.entry(file).or_default().push(line.seq);
            }
        }
    }
    missing
}

/// The pictures that came with a message, each with its file's name as the model knows it.
fn named(attached: &[MessageFile]) -> impl Iterator<Item = (Option<&str>, &SavedPicture)> {
    sent_as_pictures(attached).map(|(file, picture)| (Some(file.path.as_str()), picture))
}

/// The pictures of a result, which has one and says its name.
fn unnamed(pictures: &[SavedPicture]) -> impl Iterator<Item = (Option<&str>, &SavedPicture)> {
    pictures.iter().map(|picture| (None, picture))
}

/// The `pictures_cleared` lines on the path, oldest first: the newest line that each clears, and its own
/// number.
fn cleared_pictures(path: &[&Line]) -> Vec<(u64, u64)> {
    path.iter()
        .filter_map(|line| {
            let Entry::PicturesCleared { through_seq, .. } = line.entry else {
                return None;
            };
            Some((through_seq, line.seq))
        })
        .collect()
}

/// The messages built so far, with the calls of the last reply still waiting for results.
#[derive(Default)]
struct Messages<'a> {
    done: Vec<Message>,
    open: Vec<OpenCall>,
    /// Whether a turn has started whose reply and results are not all in yet. A message the
    /// user adds then waits for them.
    in_turn: bool,
    /// Messages from the user that wait for the current turn's reply and results, with their
    /// pictures.
    waiting: Vec<(String, Vec<Picture>)>,
    /// The blocks that go at the top of the first user message, until they are there.
    opening: String,
    /// What goes above the user's words in a prompt or a message, by its line.
    before_words: BTreeMap<u64, String>,
    /// The newest result line whose output is cleared.
    cleared_through: Option<u64>,
    /// The saved pictures that were found gone or changed, each with the lines that say so.
    missing_pictures: HashMap<&'a str, Vec<u64>>,
    /// The lines that clear pictures: the newest line that each clears, and its own number.
    cleared_pictures: Vec<(u64, u64)>,
    /// Whether a result or a message so far has a picture that isn't missing, shown or left out.
    has_pictures: bool,
    /// The newest line that changed the tools or a message which is built already. The replies before
    /// that line were given when these were as they had been.
    changed_by: Option<u64>,
    /// The tools the model is offered.
    offered: &'a [ToolSpec],
    /// How the replies stand to the model the request is for.
    replies: RepliesNow,
    /// How many calls have a new id so far.
    renamed: u32,
    /// The commands of the jobs that were started so far, by number.
    job_commands: BTreeMap<u32, String>,
    /// The call to the job tool that is running.
    job_call: Option<JobCall>,
}

/// A running call about a background job. Its result says how the job ended, so a line about that
/// end is needed only when the call gets no result of its own.
struct JobCall {
    call_id: String,
    /// The job's number, or none until a start has given it one.
    job: Option<u32>,
    /// The line about its end, if it has ended since the call began.
    ended: Option<String>,
}

struct OpenCall {
    /// The id in the record, which its result names.
    id: String,
    /// The id the model is shown.
    shown_id: String,
    /// Whether it calls a tool beyond the shell and the edit tool.
    to_added_tool: bool,
    result: Option<ToolResult>,
}

impl Messages<'_> {
    /// Gives each call in `blocks` an id made from its place among the renamed calls. It has nine
    /// letters and digits, the one form that every provider takes.
    fn rename_calls(&mut self, blocks: &mut [Block]) {
        for block in blocks {
            if let Block::ToolCall { id, .. } | Block::MalformedToolCall { id, .. } = block {
                self.renamed += 1;
                *id = format!("h{:08}", self.renamed);
            }
        }
    }

    /// Adds the reply of line `seq` and opens its calls.
    fn add_reply(&mut self, seq: u64, blocks: &[Block], provider_content: &ProviderContent) {
        let is_own = !self.replies.of_other_models.contains(&seq);
        let mut shown = blocks.to_vec();
        if !is_own {
            self.rename_calls(&mut shown);
        }
        self.open = blocks
            .iter()
            .zip(&shown)
            .filter_map(|(block, shown)| {
                let (id, name) = id_and_name(block)?;
                Some(OpenCall {
                    id: id.to_owned(),
                    shown_id: id_and_name(shown)?.0.to_owned(),
                    to_added_tool: is_added_tool(name, self.offered),
                    result: None,
                })
            })
            .collect();
        self.done.push(Message::Assistant {
            blocks: shown,
            provider_content: is_own.then(|| provider_content.clone()),
            earlier_changed: self.changed_by.is_some_and(|by| seq < by)
                || (self.has_pictures && self.replies.with_other_pictures.contains(&seq)),
        });
    }

    /// Adds what stands in place of the `covered` lines: the user's first message as it was, since
    /// the instructions, the skills and the notes are at its top, then each digest, then the user's
    /// words. What the model was told of the session's skills with those words goes above them.
    fn add_compacted(
        &mut self,
        covered: &[&Line],
        view: &CompactedView<'_>,
    ) -> Result<(), ContextError> {
        if let Some(first) = covered.iter().find(|line| is_message(line)) {
            self.add(first)?;
        }
        // The end of a job that is still running comes after the digest, and names its command.
        for line in covered {
            if let Entry::JobStarted { job, command, .. } = &line.entry {
                self.job_commands.insert(*job, command.clone());
            }
        }
        for digest in &view.digests {
            self.push_user(digest, Vec::new());
        }
        let newer = self.before_words.split_off(&(view.through_seq + 1));
        let told = std::mem::replace(&mut self.before_words, newer);
        let words: String = told
            .into_values()
            .chain([view.user_words.to_owned()])
            .collect();
        if !words.is_empty() {
            self.push_user(&words, Vec::new());
        }
        self.changed_by = self.changed_by.max(Some(view.by));
        Ok(())
    }

    fn add(&mut self, line: &Line) -> Result<(), ContextError> {
        match &line.entry {
            Entry::PromptStarted { text, attached, .. } => {
                self.close_reply()?;
                self.end_turn();
                let (text, pictures) = self.message(line.seq, text, attached);
                self.push_user(&text, pictures);
            }
            // A rewind runs between two prompts, so a turn still open when it came has ended.
            Entry::Rewound { message, .. } => {
                self.close_reply()?;
                self.end_turn();
                if let Some(text) = message {
                    self.push_user(text, Vec::new());
                }
            }
            // A guard's message reaches the model the way a user's message does.
            Entry::GuardMessage { text, .. } => {
                let text = self.with_what_goes_above(line.seq, text);
                self.add_to_turn(text, Vec::new());
            }
            Entry::UserMessage { text, attached, .. } => {
                let (text, pictures) = self.message(line.seq, text, attached);
                self.add_to_turn(text, pictures);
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
                if goes_back(*stop, blocks) {
                    self.add_reply(line.seq, blocks, provider_content);
                }
                if self.open.is_empty() {
                    self.end_turn();
                }
            }
            Entry::ToolCallStarted {
                call_id,
                name,
                input,
                ..
            } => self.begin_job_call(call_id, name, input),
            Entry::JobStarted {
                job,
                call_id,
                command,
                ..
            } => self.add_started_job(*job, call_id, command),
            Entry::JobEnded {
                job,
                ending,
                ran_ms,
                ..
            } => self.add_ended_job(*job, ending, *ran_ms),
            Entry::ToolCallFinished {
                call_id,
                status,
                output,
                output_file,
                pictures,
                ..
            } => {
                self.end_job_call(call_id, *status);
                let output_file = output_file.as_deref();
                self.add_result(line.seq, call_id, *status, output, output_file, pictures)?;
            }
            Entry::SessionStarted(_)
            | Entry::ModelCallFailed { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::SessionChanged(_)
            | Entry::HookFinished { .. }
            | Entry::GitChecked { .. }
            | Entry::RewindStarted { .. }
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
            | Entry::Inspected { .. }
            | Entry::SessionResumed { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::PromptEnded { .. } => {}
        }
        Ok(())
    }

    /// Adds the result of the call `call_id` in the line `seq`.
    fn add_result<'p>(
        &mut self,
        seq: u64,
        call_id: &str,
        status: ToolStatus,
        output: &str,
        output_file: Option<&'p str>,
        pictures: &'p [SavedPicture],
    ) -> Result<(), ContextError> {
        let saved = output_file.or_else(|| self.saved_copy(pictures, seq));
        let (output, pictures) = self.with_lines_for_left_out(seq, output, unnamed(pictures));
        let result = ToolResult {
            call_id: call_id.to_owned(),
            output,
            is_error: status != ToolStatus::Completed,
            cleared: self.cleared_through.is_some_and(|through| seq <= through),
            cleared_line: None,
            pictures,
        };
        self.answer(seq, result, saved)
    }

    /// The words and the pictures of the user's message in the line `seq`, below what the model is
    /// told with them.
    fn message(
        &mut self,
        seq: u64,
        text: &str,
        attached: &[MessageFile],
    ) -> (String, Vec<Picture>) {
        let (text, pictures) = self.with_lines_for_left_out(seq, text, named(attached));
        (self.with_what_goes_above(seq, &text), pictures)
    }

    /// The user's words of the line `seq`, below what the model is told with them.
    fn with_what_goes_above(&mut self, seq: u64, words: &str) -> String {
        self.before_words.remove(&seq).unwrap_or_default() + words
    }

    /// The line that says that the picture in `file`, which line `seq` brought, is missing. One that
    /// came again after such a line was saved again.
    fn missing_since(&self, file: &str, seq: u64) -> Option<u64> {
        let said = self.missing_pictures.get(file)?;
        said.iter().copied().find(|by| *by > seq)
    }

    /// The first of the `pictures` that line `seq` brought whose saved copy is there, as a path inside
    /// the session folder.
    fn saved_copy<'p>(&self, pictures: &'p [SavedPicture], seq: u64) -> Option<&'p str> {
        let mut files = pictures.iter().map(|picture| picture.file.as_str());
        files.find(|file| self.missing_since(file, seq).is_none())
    }

    /// The output of a result, or the text of a message, that line `seq` holds, with a line for each
    /// of its pictures that is missing, cleared or not read by the model, and the pictures that are left.
    /// Where several can have come, the line has the picture's name.
    fn with_lines_for_left_out<'p>(
        &mut self,
        seq: u64,
        output: &str,
        pictures: impl Iterator<Item = (Option<&'p str>, &'p SavedPicture)>,
    ) -> (String, Vec<Picture>) {
        let mut cleared = self.cleared_pictures.iter();
        let cleared_by = cleared.find_map(|(through, by)| (seq <= *through).then_some(*by));
        let mut output = output.to_owned();
        let mut there = Vec::new();
        for (name, saved) in pictures {
            let copy = saved.file.rsplit('/').next().unwrap_or(&saved.file);
            let left_out = match (self.missing_since(&saved.file, seq), cleared_by) {
                (Some(by), _) => Some((by, MISSING_PICTURE_LINE.to_owned())),
                (None, Some(by)) => Some((by, CLEARED_PICTURE_LINE.replace("{file}", copy))),
                (None, None) => None,
            };
            let line = if let Some((by, line)) = left_out {
                self.changed_by = self.changed_by.max(Some(by));
                line
            } else {
                self.has_pictures = true;
                if !self.replies.leaves_pictures_out {
                    there.push(Picture {
                        saved: saved.clone(),
                        bytes: PictureBytes::default(),
                    });
                    continue;
                }
                UNREADABLE_PICTURE_LINE.replace("{file}", copy)
            };
            output.push('\n');
            if let Some(name) = name {
                // Writing to a String cannot fail.
                let _ = write!(output, "{}: ", Value::from(name));
            }
            output.push_str(&line);
        }
        (output, there)
    }

    /// Gives an open call the `result` that line `seq` holds, whose output or picture was saved in
    /// `output_file`.
    fn answer(
        &mut self,
        seq: u64,
        mut result: ToolResult,
        output_file: Option<&str>,
    ) -> Result<(), ContextError> {
        let call = self
            .open
            .iter_mut()
            .find(|call| call.id == result.call_id && call.result.is_none())
            .ok_or_else(|| ContextError::StrayResult {
                seq,
                call_id: result.call_id.clone(),
            })?;
        result.cleared_line =
            (result.cleared && call.to_added_tool).then(|| cleared_line(output_file));
        result.call_id.clone_from(&call.shown_id);
        call.result = Some(result);
        if self.open.iter().all(|call| call.result.is_some()) {
            self.close_reply()?;
            self.end_turn();
        }
        Ok(())
    }

    /// Notes that a call began, which may be one to the job tool.
    fn begin_job_call(&mut self, call_id: &str, name: &str, input: &Value) {
        self.job_call = (name == JOB).then(|| JobCall {
            call_id: call_id.to_owned(),
            job: input["job"].as_u64().and_then(|job| job.try_into().ok()),
            ended: None,
        });
    }

    /// Notes the job that the call `call_id` started.
    fn add_started_job(&mut self, job: u32, call_id: &str, command: &str) {
        self.job_commands.insert(job, command.to_owned());
        if let Some(call) = &mut self.job_call
            && call.call_id == call_id
        {
            call.job = Some(job);
        }
    }

    /// Adds the line about a job's end, unless the result of a running call tells of it. A job that
    /// was started in a part of the conversation that a rewind took back gets none.
    fn add_ended_job(&mut self, job: u32, ending: &JobEnding, ran_ms: Option<u64>) {
        let Some(command) = self.job_commands.get(&job) else {
            return;
        };
        let line = ended_line(job, command, ending, ran_ms);
        match &mut self.job_call {
            Some(call) if call.job == Some(job) => call.ended = Some(line),
            Some(_) | None => self.add_to_turn(line, Vec::new()),
        }
    }

    /// Ends the running call to the job tool, if it is the one that got its result now. A result
    /// that a later process wrote says nothing of the job.
    fn end_job_call(&mut self, call_id: &str, status: ToolStatus) {
        let ended = self.job_call.take_if(|call| call.call_id == call_id);
        if let Some(line) = ended.and_then(|call| call.ended)
            && status == ToolStatus::Unknown
        {
            self.add_to_turn(line, Vec::new());
        }
    }

    /// Adds a message that came while a prompt ran, after the turn it came in.
    fn add_to_turn(&mut self, text: String, pictures: Vec<Picture>) {
        if self.in_turn {
            self.waiting.push((text, pictures));
        } else {
            self.push_user(&text, pictures);
        }
    }

    /// Adds a message from the user. The first one gets the opening blocks at its top.
    fn push_user(&mut self, text: &str, pictures: Vec<Picture>) {
        let mut message = std::mem::take(&mut self.opening);
        message.push_str(text);
        self.done.push(Message::User {
            text: message,
            pictures,
        });
    }

    /// Ends the current turn: the messages that waited for its reply and results follow them.
    fn end_turn(&mut self) {
        self.in_turn = false;
        let waited = self.waiting.drain(..);
        self.done
            .extend(waited.map(|(text, pictures)| Message::User { text, pictures }));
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

/// Whether a reply goes back to the model: it was not cut off and holds a text or a call. One with
/// nothing but reasoning does not.
pub(crate) fn goes_back(stop: StopReason, blocks: &[Block]) -> bool {
    is_complete(stop) && holds_something(blocks)
}

/// Whether a reply holds a call or a text that is more than white space.
pub(crate) fn holds_something(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match block {
        Block::Text { text } => !text.trim().is_empty(),
        Block::ToolCall { .. } | Block::MalformedToolCall { .. } => true,
    })
}

/// Whether a reply was finished, so its tool calls run and it is sent back on later turns.
pub(crate) fn is_complete(stop: StopReason) -> bool {
    match stop {
        StopReason::EndTurn | StopReason::ToolUse => true,
        StopReason::OutputLimit | StopReason::ContextFull | StopReason::Refused => false,
    }
}

/// The text of the last reply on `path`, or nothing when there is none.
pub(crate) fn last_words(path: &[&Line]) -> String {
    let blocks = path.iter().rev().find_map(|line| match &line.entry {
        Entry::AssistantMessage { blocks, .. } => Some(blocks),
        _ => None,
    });
    blocks.map_or_else(String::new, |blocks| texts(blocks).join("\n"))
}

/// The texts of a reply, in their order.
pub(crate) fn texts(blocks: &[Block]) -> Vec<&str> {
    let texts = blocks.iter().filter_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
    });
    texts.collect()
}

/// The id of a block that asks for a tool and the tool's name, including one whose input is not
/// valid JSON, since that call also needs a result.
pub(crate) fn id_and_name(block: &Block) -> Option<(&str, &str)> {
    match block {
        Block::ToolCall { id, name, .. } | Block::MalformedToolCall { id, name, .. } => {
            Some((id, name))
        }
        Block::Text { .. } => None,
    }
}
