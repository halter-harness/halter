//! The list in a digest: each call, and what else happened between them, in the order of the record.

use std::collections::BTreeMap;

use super::jobs_listed::JobsListed;
use super::{LIST_HEADING, SavedResult, ToDigest, file_name, named, set_in};
use crate::approval::DecidedBy;
use crate::changed_profile::is_same_model;
use crate::context::{id_and_name, is_complete};
use crate::cut_text::{both_ends, last_lines, one_line};
use crate::event::{Entry, Line, ToolStatus};
use crate::job_input::JOB;
use crate::model::Block;
use crate::past_calls::{PastCall, RefusedBy};
use crate::receipt::{Receipt, RewindKind};
use crate::rewind::message::line_ends_written_out;
use crate::run_outside::command_outside;
use crate::show_tool::{SHOW, asked_for};
use crate::tool::job_file::job_file;
use crate::tool_call::{Checked, check};
use crate::view_input::{VIEW, ViewInput};
use crate::web_tools::WebTool;

/// How many characters of a command or a call's input the list holds.
const CALL_CHARACTERS: usize = 110;

/// How many lines of a failed call's output it holds, and how many characters of them.
const FAILURE_LINES: usize = 3;
const FAILURE_CHARACTERS: usize = 300;

/// How many characters it holds of what the model said in one reply, and in the reply that ended a
/// prompt, which the user may answer.
const REPLY_CHARACTERS: usize = 2_000;
const LAST_REPLY_CHARACTERS: usize = 8_000;

/// What the names of the files that a call changed come after.
pub(super) const CHANGED: &str = "changed ";

/// What the list says of a call with no result in the file of its number.
pub(super) const NOT_SAVED: &str = "its result is not saved";
pub(super) const ONLY_SHOWN: &str = "only the part you were shown is saved: ";

/// How many files it names under one call.
const FILES_UNDER_A_CALL: usize = 20;

/// The list for the lines that leave, or none when there is nothing to list. `calls` are all calls of
/// the path. `tells_of_unsaved` is whether a call whose result isn't saved says so.
pub(super) fn section(
    of: &ToDigest<'_>,
    calls: &BTreeMap<u64, PastCall<'_>>,
    tells_of_unsaved: bool,
) -> Option<String> {
    let last_replies = last_replies(of.path);
    let mut text = String::new();
    let mut check_started = None;
    let mut profile = None;
    let mut jobs = JobsListed::default();
    for line in of.path {
        let is_leaving = line.seq > of.after_seq && line.seq <= of.through_seq;
        let mut add = |item: &str| {
            if is_leaving {
                text.push_str(item);
            }
        };
        match &line.entry {
            Entry::SessionStarted(manifest) => profile = Some(&manifest.profile),
            Entry::SessionChanged(change) => {
                let Some(changed) = change.profile.as_deref().map(|change| &change.settings) else {
                    continue;
                };
                if !profile.is_some_and(|before| is_same_model(before, changed)) {
                    add(&changed_model_item(line.seq, &changed.model.id));
                }
                profile = Some(changed);
            }
            Entry::AssistantMessage { stop, blocks, .. } if is_complete(*stop) => {
                let most = if last_replies.contains(&line.seq) {
                    LAST_REPLY_CHARACTERS
                } else {
                    REPLY_CHARACTERS
                };
                add(&said(line.seq, blocks, most));
            }
            Entry::ToolCallFinished { .. } => {
                if let Some(call) = calls.get(&line.seq) {
                    add(&call_item(of, call, tells_of_unsaved));
                }
            }
            Entry::JobStarted { job, command, .. } => {
                add(&jobs.started(line.seq, *job, command));
            }
            Entry::JobEnded {
                job,
                ending,
                ran_ms,
                ..
            } => add(&jobs
                .ended(line.seq, *job, ending, *ran_ms)
                .unwrap_or_default()),
            Entry::CheckStarted { command, .. } => check_started = Some((line.seq, command)),
            Entry::CheckFinished {
                status,
                exit_code,
                output,
                ..
            } => {
                if let Some((seq, command)) = check_started.take() {
                    add(&check_item(seq, command, *status, *exit_code, output));
                }
            }
            Entry::Rewound {
                target,
                kind,
                receipt,
                message,
                ..
            } => add(&rewind_item(
                line.seq,
                *target,
                *kind,
                receipt,
                message.as_deref(),
            )),
            Entry::AssistantMessage { .. }
            | Entry::PromptStarted { .. }
            | Entry::UserMessage { .. }
            | Entry::GuardMessage { .. }
            | Entry::HelperStarted { .. }
            | Entry::HelperEnded { .. }
            // The user decides what the model hears of an inspection, and says it in a message.
            | Entry::Inspected { .. }
            | Entry::TurnStarted { .. }
            | Entry::ModelCallFailed { .. }
            | Entry::ModelCallStopped { .. }
            | Entry::ApprovalRequested { .. }
            | Entry::ApprovalReviewed { .. }
            | Entry::ApprovalDecided { .. }
            | Entry::ToolCallStarted { .. }
            | Entry::HookFinished { .. }
            | Entry::GitChecked { .. }
            | Entry::CheckpointFailed { .. }
            | Entry::RewindStarted { .. }
            | Entry::ContextCleared { .. }
            | Entry::PicturesCleared { .. }
            | Entry::PicturesMissing { .. }
            | Entry::NotesWritten { .. }
            | Entry::PartTitled { .. }
            | Entry::Compacted { .. }
            | Entry::SessionResumed { .. }
            | Entry::PromptEnded { .. } => {}
        }
    }
    (!text.is_empty()).then(|| format!("{LIST_HEADING}\n{text}"))
}

/// The replies that each ended a prompt, by the `seq` of their lines.
fn last_replies(path: &[&Line]) -> Vec<u64> {
    let mut last_replies = Vec::new();
    let mut last = None;
    for line in path {
        match &line.entry {
            Entry::AssistantMessage { .. } => last = Some(line.seq),
            Entry::PromptEnded { .. } => last_replies.extend(last.take()),
            _ => {}
        }
    }
    last_replies
}

/// What the model said in a reply, or nothing when it only called tools.
fn said(seq: u64, blocks: &[Block], most: usize) -> String {
    let text = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.trim()),
            Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        return String::new();
    }
    format!("#{seq} you said\n{}", set_in(&both_ends(&text, most, "")))
}

/// One call with how it ended, and below it the files it changed and the end of a failure's output.
fn call_item(of: &ToDigest<'_>, call: &PastCall<'_>, tells_of_unsaved: bool) -> String {
    let (called, edited) = called(call.block, CALL_CHARACTERS);
    let mut item = format!("#{} {called}", call.number);
    if let Some(end) = end(call).or_else(|| success(call)) {
        item = format!("{item} → {end}");
    }
    let edited = edited.map(|path| in_workspace(of.path, &path));
    let changed = of.changed.get(&call.number).into_iter().flatten();
    let changed: Vec<String> = changed
        .filter(|path| Some(path.as_str()) != edited.as_deref())
        .map(|path| file_name(path, CALL_CHARACTERS))
        .collect();
    let mut below = Vec::new();
    if !changed.is_empty() {
        let names = named(changed.into_iter(), FILES_UNDER_A_CALL);
        below.push(format!("{CHANGED}{names}"));
    }
    if tells_of_unsaved && call.started {
        below.extend(saved_lines(
            call.number,
            of.saved.get(&call.number).copied(),
        ));
    }
    below.extend(why(call));
    format!("{item}\n{}", set_in(&below.join("\n")))
}

/// What a reader has to know of a call's saved result beside that it is in the file of its number.
fn saved_lines(number: u64, saved: Option<SavedResult>) -> Vec<String> {
    let shown = format!("$HALTER_OUTPUTS/{number}-shown.txt");
    match saved {
        None => vec![NOT_SAVED.to_owned()],
        Some(SavedResult::Whole) => Vec::new(),
        Some(SavedResult::Shown) => vec![format!("{ONLY_SHOWN}{shown}")],
        Some(SavedResult::Long { has_all, has_shown }) => {
            let start =
                (!has_all).then(|| "its file holds only the start of the output".to_owned());
            let shown = shown_line(&shown, has_shown);
            start.into_iter().chain([shown]).collect()
        }
        Some(SavedResult::OfJob { job, has_shown }) => {
            let file = job_file(job);
            let newest = format!("the newest output of job {job}: $HALTER_OUTPUTS/{file}");
            vec![newest, shown_line(&shown, has_shown)]
        }
    }
}

fn shown_line(file: &str, is_saved: bool) -> String {
    if is_saved {
        format!("the part you were shown: {file}")
    } else {
        "the part you were shown is not saved".to_owned()
    }
}

/// What was called, on one line with at most `most` characters of a name, a command or an input, and
/// the path of an edit.
pub(crate) fn called(block: &Block, most: usize) -> (String, Option<String>) {
    let with_input = |name: &str, input: &str| {
        let name = one_line(name, most);
        format!("{name} {}", one_line(input, most))
    };
    // The tools with a file are Halter's own, so their names are short.
    let with_file = |name: &str, file: &str| format!("{name} {}", file_name(file, most));
    match block {
        Block::Text { .. } => (String::new(), None),
        Block::MalformedToolCall {
            name, arguments, ..
        } => (with_input(name, arguments), None),
        Block::ToolCall { name, input, .. } => match check(name, input) {
            Checked::Shell { command, .. } => (one_line(&command, most), None),
            Checked::Edit { edit, .. } => (with_file(name, &edit.path), Some(edit.path)),
            Checked::Other { .. } if name == SHOW => (with_file(name, &asked_for(input)), None),
            Checked::Job { .. } | Checked::Other { .. } | Checked::Rejected(_) => {
                if let Some(command) = command_outside(name, input) {
                    return (with_input(name, &command), None);
                }
                let file = (name == VIEW).then(|| ViewInput::read(input));
                match file {
                    Some(Ok(file)) => (with_file(name, &file.path) + &file.part(), None),
                    Some(Err(_)) | None => (with_input(name, &input.to_string()), None),
                }
            }
        },
    }
}

/// `path` as a snapshot names it: from the workspace on, where it lies there.
pub(crate) fn in_workspace(lines: &[&Line], path: &str) -> String {
    let workspace = match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) => manifest.workspace.as_str(),
        _ => "",
    };
    below(workspace, path)
}

/// `path` as a snapshot of the folder `workspace` names it, where it lies there.
pub(crate) fn below(workspace: &str, path: &str) -> String {
    let inside = path
        .strip_prefix(workspace)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path);
    inside.strip_prefix("./").unwrap_or(inside).to_owned()
}

/// The file that a call edited, by the name that the list gives it under a command, or none for
/// another kind of call.
pub(super) fn edited_file(path: &[&Line], call: &PastCall<'_>) -> Option<String> {
    let (_, edited) = called(call.block, CALL_CHARACTERS);
    edited.map(|file| file_name(&in_workspace(path, &file), CALL_CHARACTERS))
}

/// Whether a call did what it was to do.
pub(super) fn worked(call: &PastCall<'_>) -> bool {
    end(call).is_none()
}

/// Whether a call worked and is of a kind that does nothing outside the workspace that a later turn
/// has to know of, for all that the call itself says: a command in the sandbox, a look at a file, a web call or one
/// about a background job, whose start and end are items of their own. A tool of an MCP server may
/// have made something there.
pub(super) fn is_quiet(call: &PastCall<'_>) -> bool {
    let is_look = id_and_name(call.block).is_some_and(|(_, name)| {
        name == VIEW
            || name == JOB
            || name == "shell"
            || WebTool::ALL.iter().any(|tool| tool.name() == name)
    });
    worked(call) && is_look
}

/// What the list says of a call that did what it was to do. An exit code is all that is known of a
/// command: `make test | tail` ends with 0 when the tests fail. A call about a background job can
/// succeed while the job fails or still runs, so it gets the job's exit code, or nothing.
fn success(call: &PastCall<'_>) -> Option<String> {
    let is_about_a_job = id_and_name(call.block).is_some_and(|(_, name)| name == JOB);
    if call.is_command() || is_about_a_job {
        return call.exit_code.map(|code| format!("exit {code}"));
    }
    Some("ok".to_owned())
}

/// How a call ended, or none when it did what it was to do.
pub(crate) fn end(call: &PastCall<'_>) -> Option<String> {
    if call.status == ToolStatus::RefusedByBoundary {
        return Some(refused(call).to_owned());
    }
    if call.is_command() && call.started {
        return shell_end(call.status, call.exit_code, call.output);
    }
    match call.status {
        ToolStatus::Completed => None,
        status => Some(status_words(status).to_owned()),
    }
}

/// How a command ended, or none when it ended with exit code 0. Its `output` starts with a line that
/// says the same in full, which names what no other field holds.
fn shell_end(status: ToolStatus, exit_code: Option<i32>, output: &str) -> Option<String> {
    let first_line = || one_line(output.lines().next().unwrap_or_default(), CALL_CHARACTERS);
    match (status, exit_code) {
        (ToolStatus::Completed, Some(0)) => None,
        (ToolStatus::Completed, Some(code)) => Some(format!("exit {code}")),
        (ToolStatus::Completed, None) => Some(format!("no exit code: {}", first_line())),
        (ToolStatus::Failed, _) => Some(format!("failed: {}", first_line())),
        (status, _) => Some(status_words(status).to_owned()),
    }
}

/// One run of the user's check with how it ended, and below it the end of a failure's output.
fn check_item(
    seq: u64,
    command: &str,
    status: ToolStatus,
    exit_code: Option<i32>,
    output: &str,
) -> String {
    let command = one_line(command, CALL_CHARACTERS);
    let end = check_end(status, exit_code);
    let item = format!("#{seq} the user's check `{command}` → {end}\n");
    if exit_code == Some(0) {
        return item;
    }
    let output = exit_code
        .and_then(|code| below_the_exit_code(output, code))
        .unwrap_or(output);
    item + &set_in(&end_of_output(output).join("\n"))
}

/// What stands below the first line of `output` when that line says the exit `code` again, with or
/// without how long the command ran.
fn below_the_exit_code(output: &str, code: i32) -> Option<&str> {
    let (first, rest) = output.split_once('\n')?;
    let time = first.strip_prefix(&format!("exit code {code}"))?;
    (time.is_empty() || time.starts_with(" after ")).then_some(rest)
}

/// The user's change to the model `id`.
fn changed_model_item(seq: u64, id: &str) -> String {
    let model = one_line(id, CALL_CHARACTERS);
    format!("#{seq} the user changed the model to {model}\n")
}

/// How a run of the user's check ended.
fn check_end(status: ToolStatus, exit_code: Option<i32>) -> String {
    match (status, exit_code) {
        (ToolStatus::Completed, Some(0)) => "exit 0, so it passed".to_owned(),
        (ToolStatus::Completed, Some(code)) => format!("exit {code}"),
        (ToolStatus::Completed, None) => "no exit code".to_owned(),
        (status, _) => status_words(status).to_owned(),
    }
}

fn status_words(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::Completed => "done",
        ToolStatus::Failed => "failed",
        ToolStatus::TimedOut => "timed out",
        ToolStatus::Cancelled => "stopped by the user",
        ToolStatus::NotRun => "not run",
        ToolStatus::Rejected => "not run, since the call was not valid",
        ToolStatus::Unknown => "unknown, it may have run",
        ToolStatus::RefusedByBoundary => "refused by the sandbox",
    }
}

/// Who refused a call, in words.
fn refused(call: &PastCall<'_>) -> &'static str {
    let answered = match call.refused_by {
        None => return status_words(ToolStatus::RefusedByBoundary),
        Some(RefusedBy::Hook) => return "refused by a hook of the user's",
        Some(RefusedBy::Answer(answered)) => answered,
    };
    match answered {
        DecidedBy::Person | DecidedBy::Editor | DecidedBy::ResumeFlag => "refused by the user",
        DecidedBy::Reviewer => "refused by the reviewer model",
        DecidedBy::Cancel => "not run, since the user stopped the prompt",
        DecidedBy::Unanswered => "not run, since the user closed the question or never saw it",
        DecidedBy::RefuseSetting | DecidedBy::AllowSetting | DecidedBy::BypassSetting => {
            "refused, since nobody was there to ask"
        }
    }
}

/// The end of what a call that didn't work said, where that tells more than how it ended.
fn why(call: &PastCall<'_>) -> Vec<String> {
    let says_more = match call.status {
        ToolStatus::Completed => call.is_command() && call.exit_code != Some(0),
        ToolStatus::NotRun | ToolStatus::Unknown => false,
        ToolStatus::RefusedByBoundary => !matches!(call.refused_by, Some(RefusedBy::Answer(_))),
        ToolStatus::Failed
        | ToolStatus::TimedOut
        | ToolStatus::Cancelled
        | ToolStatus::Rejected => true,
    };
    if !says_more {
        return Vec::new();
    }
    // The first line of a command's output says how it ended.
    let below_the_ending = || call.output.split_once('\n').map_or("", |(_, rest)| rest);
    let mut lines = end_of_output(if call.is_command() && call.started {
        below_the_ending()
    } else {
        call.output
    });
    if call.outside_text && !lines.is_empty() {
        lines.insert(0, "it answered with this text from outside:".to_owned());
    }
    lines
}

/// The last lines of an output, each marked so that it can't pass for what Halter says of the call.
fn end_of_output(output: &str) -> Vec<String> {
    last_lines(output, FAILURE_LINES, FAILURE_CHARACTERS)
        .iter()
        .map(|line| format!("| {line}"))
        .collect()
}

/// A rewind that the conversation went on after, with what the model was told of it.
fn rewind_item(
    seq: u64,
    target: u64,
    kind: RewindKind,
    receipt: &Receipt,
    message: Option<&str>,
) -> String {
    let what = match kind {
        RewindKind::FilesAndConversation => "the files and the conversation",
        RewindKind::Conversation => "the conversation and left the files",
        RewindKind::Files => "the files",
    };
    let unfinished = if receipt.files_untouched.is_some() || receipt.files_unfinished.is_some() {
        ", and it could not be finished"
    } else {
        ""
    };
    // It quotes names that a stranger can have chosen, so no name may start a line here.
    let message = line_ends_written_out(message.unwrap_or_default());
    let message = both_ends(&message, REPLY_CHARACTERS, "");
    format!(
        "#{seq} the user took {what} back to #{target}{unfinished}\n{}",
        set_in(&message)
    )
}
