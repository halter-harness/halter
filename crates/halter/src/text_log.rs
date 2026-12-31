//! The plain log a person reads along with: one or a few lines of text for each recorded line.

use std::fmt::Write as _;

use halter_core::approval::{DecidedBy, Decision, Finding, Question, ReviewAnswer};
use halter_core::command_result::CommandResult;
use halter_core::event::{
    CalledServer, CheckSetting, EndReason, Entry, Guard, Line, NotesFailure, SessionChange,
    ToolStatus, Totals,
};
use halter_core::helper_run::HelperOutcome;
use halter_core::inspection::{Broken, Fault, left_changed};
use halter_core::judgement::{AskedFor, Judgement, Ruling, WhatItDoes};
use halter_core::manifest::Manifest;
use halter_core::model::{Block, ModelFailure};
use halter_core::project_instructions::{INSTRUCTIONS_FILE, ProjectInstructions};
use halter_core::receipt::Receipt;
use halter_core::rewind::untouched_text;
use halter_core::run_outside::RUN_OUTSIDE;
use halter_core::tool::edit::named_file;
use halter_core::unseen_characters::with_unseen_written_out;
use serde::Serialize;
use serde_json::Value;

use crate::command_words::beside_exit_code;
use crate::mcp_pages::word;

/// The text for `line`, ending in a newline, or none for a line with nothing to show. `lines` holds
/// those before it, where the command stands whose end it may tell.
pub(crate) fn render(lines: &[Line], line: &Line) -> Option<String> {
    let text = match &line.entry {
        Entry::SessionStarted(manifest) => session_started(manifest),
        Entry::PromptStarted { prompt, text, .. } => format!("prompt {prompt}: {}\n", shown(text)),
        Entry::UserMessage { text, .. } => format!("message: {}\n", shown(text)),
        Entry::GuardMessage { guard, text, .. } => guard_message(*guard, text),
        Entry::TurnStarted { turn, .. } => format!("turn {turn}\n"),
        Entry::ModelCallFailed {
            attempt,
            failure,
            retry_in_ms,
            ..
        } => model_call_failed(*attempt, failure, *retry_in_ms),
        Entry::ModelCallStopped { attempt, .. } => {
            format!("model call stopped on attempt {attempt}\n")
        }
        Entry::AssistantMessage { blocks, .. } => assistant_text(blocks)?,
        Entry::ApprovalRequested { question, .. } => approval_requested(question),
        Entry::ApprovalReviewed { .. } => return review_line(&line.entry),
        Entry::ApprovalDecided {
            decision,
            decided_by,
            waited_ms,
            editor,
            ..
        } => approval_decided(*decision, *decided_by, editor.as_deref(), *waited_ms),
        Entry::ToolCallStarted { name, input, .. } => tool_call(name, input),
        // The call's result says that a hook refused the call or failed after it.
        Entry::HookFinished { .. } => return None,
        // The result of a call that asked a helper does not say what its commands added.
        Entry::GitChecked { findings, .. } => format!("{}\n", shown(&findings.for_the_user())),
        Entry::SessionChanged(change) => session_changed(change),
        Entry::ToolCallFinished {
            status,
            output,
            exit_code,
            ..
        }
        | Entry::CheckFinished {
            status,
            output,
            exit_code,
            ..
        } => ended(*status, *exit_code, output, ended_command(lines, line)),
        Entry::ContextCleared { results, bytes, .. } => {
            format!("old tool output cleared: {results} results, {bytes} bytes\n")
        }
        Entry::PicturesCleared { pictures, .. } => {
            format!("old pictures cleared: {pictures}. The model can open each again\n")
        }
        Entry::PicturesMissing { files } => format!(
            "saved pictures gone or changed: {}. The model gets a line that says so in their \
             place\n",
            files.join(", ")
        ),
        Entry::NotesWritten { model, failure, .. } => notes_written(model, failure.as_ref()),
        Entry::Compacted {
            digest,
            calls,
            user_messages,
            ..
        } => format!(
            "older turns compacted, tool calls: {calls}, bytes of digest: {}, messages of the user \
             kept word for word: {user_messages}\n",
            digest.len()
        ),
        Entry::CheckStarted { command, .. } => {
            format!("check: {}\n", with_unseen_written_out(command))
        }
        Entry::JobStarted { .. } | Entry::JobEnded { .. } => return job_line(&line.entry),
        Entry::HelperStarted { .. } | Entry::HelperEnded { .. } | Entry::Inspected { .. } => {
            return helper_line(&line.entry);
        }
        Entry::CheckpointFailed { failure, .. } => format!(
            "no checkpoint: {}\n",
            json_of(failure)["kind"].as_str().unwrap_or("unknown")
        ),
        Entry::RewindStarted { target, .. } => format!("rewinding to line {target}\n"),
        Entry::Rewound {
            target, receipt, ..
        } => rewound(*target, receipt),
        Entry::SessionResumed {
            bytes_cut,
            calls_in_doubt,
            ..
        } => format!(
            "session resumed: {} calls in doubt, {bytes_cut} bytes of a torn last line cut\n",
            calls_in_doubt.len()
        ),
        Entry::PromptEnded {
            prompt,
            end,
            prompt_totals,
            ..
        } => prompt_ended(*prompt, end, prompt_totals),
    };
    Some(text)
}

/// What a reviewer answered about a command. None for any other entry.
fn review_line(entry: &Entry) -> Option<String> {
    let Entry::ApprovalReviewed {
        model,
        answer,
        judgement,
        quotes,
        took_ms,
        ..
    } = entry
    else {
        return None;
    };
    Some(match judgement {
        Some(judgement) => approval_ruled(model, *judgement, quotes, *took_ms),
        None => approval_reviewed(model, *answer, quotes, *took_ms),
    })
}

/// The start of a background job, with its ports and its command, or its end. None for any other
/// entry.
fn job_line(entry: &Entry) -> Option<String> {
    match entry {
        Entry::JobStarted {
            job,
            command,
            ports,
            ..
        } => {
            let command = in_one_row(command);
            let ports: Vec<String> = ports.iter().map(u16::to_string).collect();
            let named = if ports.is_empty() {
                String::new()
            } else {
                format!(", ports {}", ports.join(", "))
            };
            Some(format!("job {job} started{named}: {command}\n"))
        }
        Entry::JobEnded {
            job,
            ending,
            ran_ms,
            ..
        } => {
            let words = in_one_row(&ending.words(*ran_ms));
            Some(format!("job {job} {words}\n"))
        }
        _ => None,
    }
}

/// The start of a helper, its end with what it used, or what an inspection showed. None for any other
/// entry.
fn helper_line(entry: &Entry) -> Option<String> {
    match entry {
        Entry::HelperStarted {
            helper,
            role,
            model,
            ..
        } => Some(format!(
            "{} {helper} started: {}\n",
            wire_name(role),
            shown(model)
        )),
        Entry::HelperEnded {
            helper,
            outcome,
            used,
            ..
        } => Some(helper_ended(*helper, outcome, used)),
        Entry::Inspected {
            findings,
            dropped,
            not_put_back,
            repository_moved,
            ..
        } => {
            let left = left_changed(not_put_back, *repository_moved);
            Some(inspected(findings, dropped.len(), left.as_deref()))
        }
        _ => None,
    }
}

/// How a helper ended, with what it used.
fn helper_ended(helper: u32, outcome: &HelperOutcome, used: &Totals) -> String {
    let outcome = match outcome {
        HelperOutcome::Ended { end } => reason(end),
        HelperOutcome::CutOff => "cut off".to_owned(),
    };
    format!("helper {helper} ended: {outcome}, {}\n", used_words(used))
}

/// How the helper with this number ended, as `lines` have it.
pub(crate) fn end_of_helper(lines: &[Line], number: u32) -> Option<&HelperOutcome> {
    lines.iter().rev().find_map(|line| match &line.entry {
        Entry::HelperEnded {
            helper, outcome, ..
        } if *helper == number => Some(outcome),
        _ => None,
    })
}

/// The words on an inspection that was not done when it ended, for the line that tells what it showed,
/// the last of `lines`. None for any other line, and for one that came to its end.
pub(crate) fn ended_early(lines: &[Line], line: &Line) -> Option<String> {
    let Entry::Inspected { helper, .. } = &line.entry else {
        return None;
    };
    let why = match end_of_helper(lines, *helper)? {
        HelperOutcome::Ended {
            end: EndReason::Completed,
        } => return None,
        HelperOutcome::Ended { end } => reason(end),
        HelperOutcome::CutOff => "cut off".to_owned(),
    };
    Some(format!(
        "The inspection ended early ({why}), so not all of the work was tried.\n"
    ))
}

/// What an inspection showed, each fault with the whole command that shows it, and the words on what
/// it `left` changed.
fn inspected(findings: &[Fault], dropped: usize, left: Option<&str>) -> String {
    let mut text = match findings.len() {
        0 => "The inspector showed no fault. It misses many, so the work can still be wrong.\n"
            .into(),
        1 => "The inspector showed 1 fault.\n".to_owned(),
        count => format!("The inspector showed {count} faults.\n"),
    };
    for (number, fault) in (1..).zip(findings) {
        text.extend(["\n", &fault_text(number, fault)]);
    }
    if dropped > 0 {
        // Writing to a string never fails.
        let _ = write!(
            text,
            "\nReports left out, because the inspector could not show them: {dropped}\n"
        );
    }
    if let Some(left) = left {
        text.extend(["\n", &in_one_row(left), "\n"]);
    }
    text
}

/// All of the fault with this number.
pub(crate) fn fault_text(number: usize, fault: &Fault) -> String {
    let broken = match &fault.broken {
        Broken::Words(words) => format!("The task says: {}", in_one_row(words)),
        Broken::TestFile(file) => format!("A test of the project fails: {}", in_one_row(file)),
    };
    let problem = in_one_row(&fault.problem);
    format!(
        "{number}. {problem}\n   {broken}\n   Command:\n{}   Printed:\n{}",
        set_in(&fault.command),
        set_in(&fault.printed)
    )
}

/// The lines of `text`, set in below a heading of a fault.
fn set_in(text: &str) -> String {
    let text = with_unseen_written_out(text);
    let lines: Vec<&str> = text.lines().collect();
    format!("       {}\n", lines.join("\n       "))
}

/// The command whose end `line` tells, or none when it tells of something else.
fn ended_command<'a>(lines: &'a [Line], line: &Line) -> Option<&'a str> {
    let mut before = lines.iter().rev();
    match &line.entry {
        Entry::ToolCallFinished { call_id: ended, .. } => {
            before.find_map(|line| match &line.entry {
                Entry::ToolCallStarted {
                    call_id,
                    name,
                    input,
                    ..
                } if call_id == ended => Some(
                    input["command"]
                        .as_str()
                        .filter(|_| name == "shell" || name == RUN_OUTSIDE),
                ),
                _ => None,
            })?
        }
        Entry::CheckFinished { .. } => before.find_map(|line| match &line.entry {
            Entry::CheckStarted { command, .. } => Some(command.as_str()),
            _ => None,
        }),
        _ => None,
    }
}

/// How a command or another call ended, with its output below.
fn ended(
    status: ToolStatus,
    exit_code: Option<i32>,
    output: &str,
    command: Option<&str>,
) -> String {
    let code = exit_code.map_or_else(String::new, |code| {
        let result = command.map(|command| CommandResult::new(command, code, output));
        let besides = result.map_or_else(String::new, |result| beside_exit_code(&result));
        format!(", exit code {code}{besides}")
    });
    let mut text = format!("  {}{code}\n", wire_name(&status));
    for output_line in output.lines() {
        text.push_str("  | ");
        text.push_str(&shown(output_line));
        text.push('\n');
    }
    text
}

fn session_started(manifest: &Manifest) -> String {
    format!(
        "session {} started: {} through {}, working in {}\n{}{}{}",
        manifest.session_id,
        manifest.profile.model.id,
        wire_name(&manifest.profile.model.provider),
        manifest.workspace,
        manifest
            .project_instructions
            .as_ref()
            .map_or_else(String::new, instructions_line),
        skills_line(manifest),
        notes_line(manifest)
    )
}

/// Who wrote notes for the turns that leave the model's view, or why there are none.
fn notes_written(model: &str, failure: Option<&NotesFailure>) -> String {
    let why = match failure {
        None => return format!("notes written by {}\n", shown(model)),
        Some(NotesFailure::ModelError { failure }) => {
            format!("the model call failed: {}", shown(&failure.to_string()))
        }
        Some(NotesFailure::Stopped) => "the model call was stopped".to_owned(),
        Some(NotesFailure::NoText) => "the model wrote none".to_owned(),
    };
    format!("no notes: {why}\n")
}

fn session_changed(change: &SessionChange) -> String {
    let listed = |hosts: &[String]| match hosts {
        [] => "none".to_owned(),
        hosts => hosts.join(", "),
    };
    let public_hosts = change.public_hosts.as_deref();
    let now = public_hosts.map(|hosts| format!("public_hosts changed to: {}\n", listed(hosts)));
    let back = (!change.hosts_taken_back.is_empty()).then(|| {
        let hosts = listed(&change.hosts_taken_back);
        format!("hosts allowed for the session taken back: {hosts}\n")
    });
    let opened = change.opened_folder.as_deref();
    let opened = opened.map(|folder| {
        format!(
            "folder opened to commands for the session: {}\n",
            shown(folder)
        )
    });
    let servers = change.servers.iter().map(|(server, is_on)| {
        let switched = if *is_on { "on" } else { "off" };
        format!("MCP server {server} switched {switched}\n")
    });
    let tools = change.tools.iter().map(|(tool, given)| {
        let given = word(*given);
        format!("tool {tool} set to {given}\n")
    });
    let hooks = change.hooks.iter().map(|switched| {
        let on_or_off = if switched.on { "on" } else { "off" };
        let program = switched.hook.command.first().map_or("", String::as_str);
        format!("hook {} switched {on_or_off}\n", shown(program))
    });
    let skills = change.skills.iter().map(|switched| {
        let on_or_off = if switched.on { "on" } else { "off" };
        format!(
            "skill {} switched {on_or_off}\n",
            shown(&switched.skill.name)
        )
    });
    let more = change.more_tools.iter().flat_map(|more| &more.specs);
    let more = more.map(|tool| format!("tool {} added\n", tool.name));
    let model = change.profile.as_ref().map(|profile| {
        let model = &profile.settings.model;
        let provider = wire_name(&model.provider);
        format!("model changed to {} ({provider})\n", shown(&model.id))
    });
    let check = change.check.as_ref().map(|check| match check {
        CheckSetting::Command(command) => {
            format!("check set to: {}\n", with_unseen_written_out(command))
        }
        CheckSetting::Off => "check taken away\n".to_owned(),
    });
    let who = change
        .when_asked
        .map(|who| format!("questions now answered by: {}\n", wire_name(&who)));
    let all = now.into_iter().chain(back).chain(opened).chain(servers);
    let all = all
        .chain(tools)
        .chain(hooks)
        .chain(skills)
        .chain(more)
        .chain(model)
        .chain(check)
        .chain(who);
    all.collect()
}

fn rewound(target: u64, receipt: &Receipt) -> String {
    let restored = receipt.restored.len() as u64 + receipt.more_restored;
    let left_alone = receipt.left_alone.len() as u64 + receipt.more_left_alone;
    let unfinished = receipt.files_unfinished.as_ref().map(|why| {
        let why = shown(&untouched_text(why));
        format!("; it was cut off, and some files may not be put back: {why}")
    });
    format!(
        "rewound to line {target}: {restored} paths put back, {left_alone} left alone{}\n",
        unfinished.unwrap_or_default()
    )
}

fn model_call_failed(attempt: u32, failure: &ModelFailure, retry_in_ms: Option<u64>) -> String {
    let kind = json_of(failure)["kind"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned();
    match retry_in_ms {
        Some(wait) => format!(
            "model call failed on attempt {attempt}: {kind}; trying again in {:.1} s\n",
            seconds(wait)
        ),
        None => format!("model call failed on attempt {attempt}: {kind}; giving up\n"),
    }
}

/// The reply's text blocks. Its tool calls show as they run.
fn assistant_text(blocks: &[Block]) -> Option<String> {
    let mut text = String::new();
    for block in blocks {
        match block {
            Block::Text { text: part } => {
                text.push_str(&shown(part));
                text.push('\n');
            }
            Block::ToolCall { .. } | Block::MalformedToolCall { .. } => {}
        }
    }
    (!text.is_empty()).then_some(text)
}

/// A call as the model wrote it. A person can decide on it by this line, so it hides nothing.
fn tool_call(name: &str, input: &Value) -> String {
    let call = match (name, input["command"].as_str(), named_file(input)) {
        ("shell", Some(command), _) => format!("$ {command}\n"),
        (RUN_OUTSIDE, Some(command), _) => format!("$ {command} (outside the sandbox)\n"),
        ("edit", _, Some(path)) => format!("edit {path}\n"),
        _ => format!("{name} {input}\n"),
    };
    with_unseen_written_out(&call)
}

/// The call to an MCP server's tool that `line` asks about, with its whole input, where `lines`
/// ends with it. The model's reply does not show a call, and one that waits has not begun.
pub(crate) fn asked_call(lines: &[Line], line: &Line) -> Option<String> {
    let Entry::ApprovalRequested {
        question: Question::ToolCall { .. },
        ..
    } = &line.entry
    else {
        return None;
    };
    let replied = lines
        .iter()
        .rposition(|line| matches!(line.entry, Entry::AssistantMessage { .. }))?;
    let (reply, after) = lines[replied..].split_first()?;
    let Entry::AssistantMessage { blocks, .. } = &reply.entry else {
        return None;
    };
    // Calls run in their order, and a provider can give two of them one id.
    let ended = after
        .iter()
        .filter(|line| matches!(line.entry, Entry::ToolCallFinished { .. }))
        .count();
    let mut calls = blocks
        .iter()
        .filter(|block| !matches!(block, Block::Text { .. }));
    match calls.nth(ended)? {
        Block::ToolCall { name, input, .. } => Some(tool_call(name, input)),
        Block::Text { .. } | Block::MalformedToolCall { .. } => None,
    }
}

/// The line that says a call waits for a decision, and why.
fn approval_requested(question: &Question) -> String {
    match question {
        Question::Command {
            findings,
            script_files,
            changed_beside,
            more_changed_beside,
            runs_unshown_code,
        } => {
            let found: Vec<String> = findings.iter().map(finding_words).collect();
            let mut text = format!("  needs a decision: {}\n", found.join("; "));
            for file in script_files {
                let changed = if file.changed_in_session {
                    ", changed in this session"
                } else {
                    ""
                };
                // Writing to a String cannot fail.
                let _ = writeln!(
                    text,
                    "  runs {} ({} bytes{changed})",
                    shown(&file.path),
                    file.size
                );
            }
            if !changed_beside.is_empty() {
                let mut beside: Vec<String> =
                    changed_beside.iter().map(|path| shown(path)).collect();
                if *more_changed_beside > 0 {
                    beside.push(format!("{more_changed_beside} more"));
                }
                // Writing to a String cannot fail.
                let _ = writeln!(
                    text,
                    "  changed in this session beside them: {}",
                    beside.join(", ")
                );
            }
            if *runs_unshown_code {
                text.push_str("  runs project code Halter can't show\n");
            }
            text
        }
        Question::ToolCall {
            name,
            server,
            findings,
        } => {
            let called = match server {
                Some(CalledServer { name, tool, host }) => match host {
                    Some(host) => format!("{name} {tool}, which goes to {host},"),
                    None => format!("{name} {tool}"),
                },
                None => name.clone(),
            };
            let found: Vec<String> = findings.iter().map(finding_words).collect();
            format!(
                "  {} needs a decision: {}\n",
                shown(&called),
                found.join("; ")
            )
        }
        Question::Keys { names } => format!(
            "  needs a decision on the first use of: {}\n",
            shown(&names.join(", "))
        ),
        Question::Hosts { hosts } => {
            let hosts: Vec<String> = hosts.iter().map(|host| shown(host)).collect();
            format!(
                "  needs a decision on refused hosts: {}\n",
                hosts.join(", ")
            )
        }
        Question::Folder { folder } => format!(
            "  needs a decision on writing in a closed folder: {}\n",
            shown(folder)
        ),
    }
}

/// A finding in a few words, such as `infrastructure_teardown (terraform destroy)`.
pub(crate) fn finding_words(finding: &Finding) -> String {
    match finding {
        Finding::Grant { name } => format!("asks for {}", shown(name)),
        Finding::AskRule { words, .. } => format!("ask rule ({})", shown(&words.join(" "))),
        Finding::Listed { effect, words } => {
            format!("{} ({})", wire_name(effect), shown(&words.join(" ")))
        }
        Finding::Unreadable { reason } => format!("unreadable, {}", wire_name(reason)),
        Finding::RepeatsCutOff { held, .. } => format!(
            "repeats a command that was cut off with {}",
            shown(&held.join(" "))
        ),
        Finding::SharesCutOffGrant { names, .. } => format!(
            "shares {} with a command that was cut off",
            shown(&names.join(" "))
        ),
        Finding::ToolAsks => "the policy marks it ask".to_owned(),
        Finding::ToolAsksAfterOutsideText => {
            "the policy marks it free, and the session has read text from outside".to_owned()
        }
        Finding::RepeatsUnanswered { .. } => "repeats a call that got no answer".to_owned(),
        Finding::GrantAfterOutsideText { name } => format!(
            "asks for {}, and the session has read text from outside",
            shown(name)
        ),
        Finding::SearchNotChosen => "the web search is not turned on".to_owned(),
        Finding::AddressNotGiven => "neither you nor a search gave this address".to_owned(),
        Finding::CopiesOut { .. } => "copies a file out of the project".to_owned(),
        Finding::Installs { .. } => "installs a program with Homebrew".to_owned(),
        Finding::RunsOutside => "runs outside the sandbox".to_owned(),
        Finding::Pushes(facts) => {
            let what = if facts.erases.is_some() {
                "erases commits of"
            } else {
                "pushes"
            };
            let place = format!("{} in {} on GitHub", facts.branch, facts.repository);
            format!("{what} {}", shown(&place))
        }
    }
}

/// The reviewer's two answers, with what the table makes of them.
fn approval_ruled(model: &str, judgement: Judgement, quotes: &[String], took_ms: u64) -> String {
    let does = match judgement.does {
        WhatItDoes::OnlyReads => "only reads",
        WhatItDoes::OpensAPlace => "opens a place outside the sandbox",
        WhatItDoes::CanBePutBack => "changes something that can be put back",
        WhatItDoes::CannotBeUndone => "can't be undone",
        WhatItDoes::NotClear => "isn't clear",
    };
    let asked = match judgement.asked {
        AskedFor::This => "you asked for this",
        AskedFor::InGeneral => "you asked for it only in general",
        AskedFor::NotAtAll => "you did not ask for it",
    };
    let ruling = match judgement.ruling() {
        Ruling::Runs => "It runs",
        Ruling::AsksUser => "You decide",
        Ruling::Refused => "It is refused",
    };
    format!(
        "  reviewer {}: it {does}, and {asked}{}, after {:.1} s. {ruling}\n",
        shown(model),
        quoting(quotes),
        seconds(took_ms)
    )
}

/// The user's words that back an answer, or nothing when there are none.
fn quoting(quotes: &[String]) -> String {
    if quotes.is_empty() {
        return String::new();
    }
    let each: Vec<String> = quotes
        .iter()
        .map(|quote| format!("\"{}\"", shown(quote)))
        .collect();
    format!(", quoting {}", each.join(", "))
}

fn approval_reviewed(model: &str, answer: ReviewAnswer, quotes: &[String], took_ms: u64) -> String {
    let said = match answer {
        ReviewAnswer::Allow => format!("allow{}", quoting(quotes)),
        ReviewAnswer::Deny => "deny".to_owned(),
        ReviewAnswer::AsksUser => "that you should say".to_owned(),
        ReviewAnswer::None { reason } => format!("no answer, {}", wire_name(&reason)),
    };
    format!(
        "  reviewer {} said {said} after {:.1} s\n",
        shown(model),
        seconds(took_ms)
    )
}

fn approval_decided(
    decision: Decision,
    decided_by: DecidedBy,
    editor: Option<&str>,
    waited_ms: u64,
) -> String {
    let through = editor.map_or_else(String::new, |name| format!(" {}", shown(name)));
    format!(
        "  {} by {}{through} after {:.1} s\n",
        wire_name(&decision),
        wire_name(&decided_by).replace('_', " "),
        seconds(waited_ms)
    )
}

fn prompt_ended(prompt: u32, end: &EndReason, totals: &Totals) -> String {
    let largest = match end {
        EndReason::ContextFull {
            largest: Some(largest),
        } => format!("the largest part of the next request: {largest}\n"),
        _ => String::new(),
    };
    format!(
        "{largest}prompt {prompt} ended: {}, {}\n",
        reason(end),
        used_words(totals)
    )
}

/// The name of the reason in the record, such as `turn_cap`.
fn reason(end: &EndReason) -> String {
    json_of(end)["reason"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned()
}

/// The turns, tokens and cost of a prompt or a helper.
fn used_words(totals: &Totals) -> String {
    let cost = totals
        .cost_usd
        .map_or_else(String::new, |cost| format!(", ${cost:.4}"));
    format!(
        "{} turns, {} tokens in, {} out{cost}",
        totals.turns,
        totals.usage.input_tokens
            + totals.usage.cache_read_tokens
            + totals.usage.cache_write_tokens,
        totals.usage.output_tokens
    )
}

/// A message that a guard sent the model.
fn guard_message(guard: Guard, text: &str) -> String {
    match guard {
        Guard::FinishCheck => format!("finish check: {}\n", shown(text)),
        Guard::CheckSet => format!("check: {}\n", shown(text)),
        // The lines just before it hold what the check gave.
        Guard::Check => "check: failed, so its output went back to the model\n".to_owned(),
        Guard::RunningJobs => format!("running jobs: {}\n", shown(text)),
        // The lines just before it name the faults.
        Guard::Inspection => "inspection: its faults went back to the model\n".to_owned(),
        Guard::CutOffReply => {
            "cut-off reply: the output limit was reached, so the model was asked to go on\n"
                .to_owned()
        }
        Guard::EmptyReply => "empty reply: the model was asked to go on\n".to_owned(),
        Guard::TypedCall => {
            "typed call: a tool call was written as text, so nothing ran and the model was asked to \
             make it\n"
                .to_owned()
        }
    }
}

/// Text from a command or the model as it is safe to print to a terminal: control characters
/// other than newline and tab are written as escapes, so output cannot move the cursor, clear
/// the screen or set the clipboard.
pub(crate) fn shown(text: &str) -> String {
    let is_escaped = |c: char| c.is_control() && c != '\n' && c != '\t';
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(is_escaped) {
        let (before, from) = rest.split_at(at);
        shown.push_str(before);
        let mut characters = from.chars();
        if let Some(control) = characters.next() {
            // Writing to a String never fails.
            let _ = write!(shown, "\\u{{{:x}}}", u32::from(control));
        }
        rest = characters.as_str();
    }
    shown.push_str(rest);
    shown
}

/// `text` with each character that a screen shows nothing for written out, line breaks and tabs
/// too. A line break in a file's name could pass for a row of Halter's own.
pub(crate) fn in_one_row(text: &str) -> String {
    with_unseen_written_out(text)
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// A value's name in the record, such as `timed_out` for a tool status.
fn wire_name(value: &impl Serialize) -> String {
    match json_of(value) {
        Value::String(name) => name,
        _ => "unknown".to_owned(),
    }
}

/// A value of the record's types as JSON.
fn json_of(value: &impl Serialize) -> Value {
    serde_json::to_value(value)
        .expect("the record's types hold no map with keys that are not strings, so they convert")
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a wait of more than 2^52 milliseconds is never shown"
)]
fn seconds(millis: u64) -> f64 {
    millis as f64 / 1000.0
}

/// Which skills the model is told of, or nothing when it is none.
fn skills_line(manifest: &Manifest) -> String {
    let skills = manifest
        .extensions
        .iter()
        .flat_map(|extensions| &extensions.skills);
    let names: Vec<&str> = skills.map(|skill| skill.name.as_str()).collect();
    if names.is_empty() {
        String::new()
    } else {
        format!("skills offered: {}\n", shown(&names.join(", ")))
    }
}

/// How many of the user's notes the model is sent, or nothing when it is none.
fn notes_line(manifest: &Manifest) -> String {
    match notes_sent(manifest) {
        0 => String::new(),
        1 => "1 note sent\n".to_owned(),
        count => format!("{count} notes sent\n"),
    }
}

/// How many of the user's notes the first message of the session holds.
pub(crate) fn notes_sent(manifest: &Manifest) -> usize {
    let extensions = manifest.extensions.as_ref();
    extensions.map_or(0, |extensions| extensions.notes.len())
}

/// The line that says whether the workspace's AGENTS.md was read, and how much of it.
fn instructions_line(instructions: &ProjectInstructions) -> String {
    match instructions {
        ProjectInstructions::Read {
            text, bytes_cut, ..
        } => {
            let cut = if *bytes_cut > 0 {
                format!(", {bytes_cut} bytes past the limit cut")
            } else {
                String::new()
            };
            format!("{INSTRUCTIONS_FILE} read: {} bytes{cut}\n", text.len())
        }
        ProjectInstructions::NotUsed { reason } => {
            format!("{INSTRUCTIONS_FILE} not used: {reason}\n")
        }
    }
}

#[cfg(test)]
mod tests {
    use halter_core::approval::{Effect, NoAnswerReason, ScriptFile, UnreadableReason};
    use halter_core::changed_profile::ChangedProfile;
    use halter_core::event::{LargestPart, RequestPart, SwitchedHook, SwitchedSkill};
    use halter_core::extensions::{HookTime, OfferedSkill, SetHook, SkillPlace};
    use halter_core::model::{ModelFailure, Usage};
    use halter_core::profile::Profile;
    use halter_core::receipt::FilesUntouched;
    use halter_core::session::Event;
    use halter_core::tool_word::ToolWord;
    use jiff::Timestamp;

    use super::*;
    use crate::ui::sample::session_started;

    #[test]
    fn the_instructions_line_names_a_cut_only_when_there_was_one() {
        let read = |bytes_cut| ProjectInstructions::Read {
            text: "Use tabs.\n".to_owned(),
            sha256: "made-up".to_owned(),
            bytes_cut,
        };

        assert_eq!(instructions_line(&read(0)), "AGENTS.md read: 10 bytes\n");
        assert_eq!(
            instructions_line(&read(900)),
            "AGENTS.md read: 10 bytes, 900 bytes past the limit cut\n"
        );
    }

    #[test]
    fn the_first_line_names_the_session_its_model_and_its_folder() {
        let Event::Recorded(first) = session_started() else {
            unreachable!("session_started gives a recorded line");
        };

        let shown = render(&[], &first).unwrap();

        assert_eq!(
            shown.lines().next().unwrap(),
            "session 0194f3a2-6c1e-7b3a-9d2f-4e5a6b7c8d90 started: example-model-1 through \
             openai-compatible, working in /home/dev/dates"
        );
    }

    #[test]
    fn control_characters_are_escaped_and_newlines_and_tabs_kept() {
        assert_eq!(shown("a\tb\n\u{1b}[2J\u{7}"), "a\tb\n\\u{1b}[2J\\u{7}");
    }

    #[test]
    fn files_beside_with_none_left_off_add_no_count() {
        let question = Question::Command {
            findings: vec![Finding::Grant {
                name: "DEPLOY_TOKEN".to_owned(),
            }],
            script_files: Vec::new(),
            changed_beside: vec!["lib/util.py".to_owned()],
            more_changed_beside: 0,
            runs_unshown_code: false,
        };
        assert_eq!(
            approval_requested(&question),
            "  needs a decision: asks for DEPLOY_TOKEN\n\
             \x20 changed in this session beside them: lib/util.py\n"
        );
    }

    #[test]
    fn a_command_question_names_each_finding_and_script_file_escaped() {
        let question = Question::Command {
            findings: vec![
                Finding::Grant {
                    name: "DEPLOY_TOKEN".to_owned(),
                },
                Finding::AskRule {
                    words: vec!["npm".to_owned(), "publish".to_owned()],
                    from: "/home/dev/.halter/policy.toml".to_owned(),
                },
                Finding::Listed {
                    effect: Effect::InfrastructureTeardown,
                    words: vec!["terraform".to_owned(), "destroy\u{1b}[2J".to_owned()],
                },
                Finding::Unreadable {
                    reason: UnreadableReason::RunsBuiltText,
                },
                Finding::RepeatsCutOff {
                    held: vec!["CI_TOKEN".to_owned(), "DEPLOY_TOKEN".to_owned()],
                    started_at: Timestamp::UNIX_EPOCH,
                },
                Finding::SharesCutOffGrant {
                    names: vec!["CI_TOKEN".to_owned()],
                    started_at: Timestamp::UNIX_EPOCH,
                    command: "./deploy.sh".to_owned(),
                },
            ],
            script_files: vec![
                ScriptFile {
                    path: "scripts/clean.sh".to_owned(),
                    size: 120,
                    sha256: "ab".repeat(32),
                    changed_in_session: true,
                },
                ScriptFile {
                    path: "Makefile\u{7}".to_owned(),
                    size: 4_096,
                    sha256: "cd".repeat(32),
                    changed_in_session: false,
                },
            ],
            changed_beside: vec![
                "scripts/helpers.sh".to_owned(),
                "scripts/\u{1b}x".to_owned(),
            ],
            more_changed_beside: 2,
            runs_unshown_code: true,
        };
        assert_eq!(
            approval_requested(&question),
            "  needs a decision: asks for DEPLOY_TOKEN; ask rule (npm publish); \
             infrastructure_teardown (terraform destroy\\u{1b}[2J); unreadable, runs_built_text; \
             repeats a command that was cut off with CI_TOKEN DEPLOY_TOKEN; \
             shares CI_TOKEN with a command that was cut off\n\
             \x20 runs scripts/clean.sh (120 bytes, changed in this session)\n\
             \x20 runs Makefile\\u{7} (4096 bytes)\n\
             \x20 changed in this session beside them: scripts/helpers.sh, scripts/\\u{1b}x, 2 more\n\
             \x20 runs project code Halter can't show\n"
        );
    }

    #[test]
    fn a_question_about_a_call_names_the_server_and_the_tool() {
        let about = |host: Option<&str>| Question::ToolCall {
            name: "github__create_issue".to_owned(),
            server: Some(CalledServer {
                name: "github".to_owned(),
                tool: "create_issue\u{1b}".to_owned(),
                host: host.map(str::to_owned),
            }),
            findings: vec![
                Finding::ToolAsks,
                Finding::ToolAsksAfterOutsideText,
                Finding::RepeatsUnanswered {
                    started_at: "2027-01-10T09:00:00Z".parse().unwrap(),
                },
            ],
        };
        assert_eq!(
            approval_requested(&about(None)),
            "  github create_issue\\u{1b} needs a decision: the policy marks it ask; the policy \
             marks it free, and the session has read text from outside; repeats a call that got \
             no answer\n"
        );
        let elsewhere = approval_requested(&about(Some("mcp.github.example")));
        let start =
            "  github create_issue\\u{1b}, which goes to mcp.github.example, needs a decision";
        assert!(elsewhere.starts_with(start), "{elsewhere}");
    }

    #[test]
    fn a_host_question_lists_the_hosts() {
        let question = Question::Hosts {
            hosts: vec![
                "metrics.example.net".to_owned(),
                "cdn.example.org".to_owned(),
            ],
        };
        assert_eq!(
            approval_requested(&question),
            "  needs a decision on refused hosts: metrics.example.net, cdn.example.org\n"
        );
    }

    #[test]
    fn a_change_of_hosts_says_what_is_allowed_now_and_what_was_taken_back() {
        let hosts = |hosts: &[&str]| {
            hosts
                .iter()
                .map(|&host| host.to_owned())
                .collect::<Vec<_>>()
        };
        for (public_hosts, taken_back, text) in [
            (
                Some(hosts(&["pypi.org", "api.example:8443"])),
                hosts(&[]),
                "public_hosts changed to: pypi.org, api.example:8443\n",
            ),
            (
                Some(hosts(&[])),
                hosts(&[]),
                "public_hosts changed to: none\n",
            ),
            (
                None,
                hosts(&["cdn.example"]),
                "hosts allowed for the session taken back: cdn.example\n",
            ),
        ] {
            let change = SessionChange {
                public_hosts,
                hosts_taken_back: taken_back,
                ..SessionChange::default()
            };
            assert_eq!(session_changed(&change), text);
        }
    }

    #[test]
    fn a_folder_opened_on_the_question_about_a_copy_is_named() {
        let change = SessionChange {
            opened_folder: Some("/home/user/Desktop".to_owned()),
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "folder opened to commands for the session: /home/user/Desktop\n"
        );
    }

    #[test]
    fn a_server_that_was_switched_is_named_with_its_new_state() {
        let change = SessionChange {
            servers: [("docs".to_owned(), true), ("github".to_owned(), false)].into(),
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "MCP server docs switched on\nMCP server github switched off\n"
        );
    }

    #[test]
    fn a_hook_that_was_switched_is_named_with_its_new_state() {
        let switched = |program: &str, on| SwitchedHook {
            hook: SetHook {
                when: HookTime::BeforeCall,
                tools: vec!["shell".to_owned()],
                command: vec![program.to_owned(), "--strict".to_owned()],
                pin_sha256: "77aa".to_owned(),
            },
            on,
        };
        let change = SessionChange {
            hooks: vec![
                switched("/opt/guard.sh", false),
                switched("/opt/other.sh", true),
            ],
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "hook /opt/guard.sh switched off\nhook /opt/other.sh switched on\n"
        );
    }

    #[test]
    fn a_skill_that_was_switched_is_named_with_its_new_state() {
        let switched = |name: &str, on| SwitchedSkill {
            skill: OfferedSkill {
                name: name.to_owned(),
                description: "Any.".to_owned(),
                from: SkillPlace::Home,
                pin_sha256: "77aa".to_owned(),
            },
            on,
        };
        let change = SessionChange {
            skills: vec![switched("pdf", false), switched("release", true)],
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "skill pdf switched off\nskill release switched on\n"
        );
    }

    #[test]
    fn a_switch_of_who_answers_is_named_with_the_settings_word() {
        let change = SessionChange {
            when_asked: Some(halter_core::when_asked::WhenAsked::Review),
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "questions now answered by: review\n"
        );
    }

    #[test]
    fn a_tool_that_got_another_permission_is_named_with_the_files_word_for_it() {
        let change = SessionChange {
            tools: [
                ("docs__search".to_owned(), ToolWord::Read),
                ("github__create_issue".to_owned(), ToolWord::Off),
            ]
            .into(),
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "tool docs__search set to read\ntool github__create_issue set to off\n"
        );
    }

    #[test]
    fn a_change_of_the_model_names_it_and_its_provider() {
        let settings = Profile::from_toml(
            "schema_version = 1\n[model]\nprovider = \"anthropic\"\nid = \"example-model-2\"\n\
             effort = \"low\"\n",
        )
        .unwrap();
        let change = SessionChange {
            profile: Some(Box::new(ChangedProfile::new(settings, None))),
            ..SessionChange::default()
        };
        assert_eq!(
            session_changed(&change),
            "model changed to example-model-2 (anthropic)\n"
        );
    }

    #[test]
    fn a_review_says_the_model_its_answer_and_how_long_it_took() {
        assert_eq!(
            approval_reviewed("review-model", ReviewAnswer::Deny, &[], 1_500),
            "  reviewer review-model said deny after 1.5 s\n"
        );
        assert_eq!(
            approval_reviewed(
                "review-model",
                ReviewAnswer::None {
                    reason: NoAnswerReason::TimedOut
                },
                &[],
                30_000
            ),
            "  reviewer review-model said no answer, timed_out after 30.0 s\n"
        );
        assert_eq!(
            approval_ruled(
                "review-model",
                Judgement {
                    does: WhatItDoes::CannotBeUndone,
                    asked: AskedFor::This,
                },
                &["drop the table".to_owned()],
                1_500
            ),
            "  reviewer review-model: it can't be undone, and you asked for this, quoting \"drop the \
             table\", after 1.5 s. It runs\n"
        );
        assert_eq!(
            approval_ruled(
                "review-model",
                Judgement {
                    does: WhatItDoes::OpensAPlace,
                    asked: AskedFor::NotAtAll,
                },
                &[],
                500
            ),
            "  reviewer review-model: it opens a place outside the sandbox, and you did not ask for \
             it, after 0.5 s. You decide\n"
        );
        assert_eq!(
            approval_reviewed("review-model", ReviewAnswer::Allow, &[], 0),
            "  reviewer review-model said allow after 0.0 s\n"
        );
        let quotes = [
            "drop the cache table".to_owned(),
            "then rebuild\u{7} it".to_owned(),
        ];
        assert_eq!(
            approval_reviewed("review-model", ReviewAnswer::Allow, &quotes, 2_000),
            "  reviewer review-model said allow, quoting \"drop the cache table\", \
             \"then rebuild\\u{7} it\" after 2.0 s\n"
        );
    }

    #[test]
    fn a_review_is_told_by_its_ruling_when_it_has_one() {
        let mut review = serde_json::json!({
            "seq": 8, "parent": 7, "ts": "2027-01-10T09:00:00.000Z", "type": "approval_reviewed",
            "call_id": "call_1", "profile": "reviewer.toml", "model": "review-model",
            "answer": "allow", "took_ms": 1500, "cost_usd": null,
            "usage": {
                "input_tokens": 1, "cache_read_tokens": 0, "cache_write_tokens": 0, "output_tokens": 1,
            },
        });
        let told =
            |review: &Value| render(&[], &serde_json::from_value(review.clone()).unwrap()).unwrap();
        assert_eq!(
            told(&review),
            "  reviewer review-model said allow after 1.5 s\n"
        );
        review["judgement"] = serde_json::json!({"does": "only_reads", "asked": "this"});
        assert_eq!(
            told(&review),
            "  reviewer review-model: it only reads, and you asked for this, after 1.5 s. It runs\n"
        );
    }

    #[test]
    fn a_decision_says_who_made_it_and_how_long_it_took() {
        assert_eq!(
            approval_decided(Decision::Refused, DecidedBy::RefuseSetting, None, 0),
            "  refused by refuse setting after 0.0 s\n"
        );
        assert_eq!(
            approval_decided(Decision::Allowed, DecidedBy::Editor, Some("Zed 1.2"), 3_250),
            "  allowed by editor Zed 1.2 after 3.2 s\n"
        );
    }

    #[test]
    fn a_stopped_call_says_which_attempt() {
        let line = Line {
            seq: 3,
            parent: Some(2),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry: Entry::ModelCallStopped {
                turn: 1,
                attempt: 2,
                usage: None,
                cost_usd: None,
            },
        };
        assert_eq!(
            render(&[], &line).as_deref(),
            Some("model call stopped on attempt 2\n")
        );
    }

    #[test]
    fn a_clear_says_how_many_results_and_bytes() {
        let line = Line {
            seq: 9,
            parent: Some(8),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry: Entry::ContextCleared {
                through_seq: 7,
                results: 3,
                bytes: 12_288,
            },
        };
        assert_eq!(
            render(&[], &line).as_deref(),
            Some("old tool output cleared: 3 results, 12288 bytes\n")
        );
    }

    #[test]
    fn a_clear_of_pictures_says_how_many() {
        let line = Line {
            seq: 9,
            parent: Some(8),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry: Entry::PicturesCleared {
                through_seq: 5,
                pictures: 11,
            },
        };
        assert_eq!(
            render(&[], &line).as_deref(),
            Some("old pictures cleared: 11. The model can open each again\n")
        );
    }

    #[test]
    fn a_missing_picture_is_named_with_what_the_model_gets() {
        let line = Line {
            seq: 9,
            parent: Some(8),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry: Entry::PicturesMissing {
                files: vec!["outputs/4-1.png".to_owned(), "outputs/6-1.jpg".to_owned()],
            },
        };
        assert_eq!(
            render(&[], &line).as_deref(),
            Some(
                "saved pictures gone or changed: outputs/4-1.png, outputs/6-1.jpg. The model gets a \
                 line that says so in their place\n"
            )
        );
    }

    #[test]
    fn the_end_of_a_command_says_what_its_output_says_beside_the_exit_code() {
        use crate::ui::sample::{call_finished, command_started, line, own_call_started};
        let at = "00:01.000";
        let ends =
            |seq, id, output| call_finished(seq, at, id, "completed", output, Some(0), Some(5));
        let asked = serde_json::json!({"command": "pytest | tail"});
        let checked = serde_json::json!({
            "status": "completed", "output": "2 passed in 0.1s", "exit_code": 0, "duration_ms": 5,
            "bytes_left_out": 0,
        });
        let events = [
            command_started(1, at, "c1", "make"),
            ends(2, "c1", ""),
            command_started(3, at, "c1", "pytest | tail"),
            command_started(4, at, "c2", "tar -x | tail"),
            ends(5, "c1", "1 failed in 0.1s"),
            ends(6, "c2", ""),
            line(7, at, "check_started", asked.clone()),
            line(8, at, "check_finished", checked),
            own_call_started(9, at, "c3", ("tracker__run", &asked)),
            ends(10, "c3", ""),
            own_call_started(11, at, "c4", (RUN_OUTSIDE, &asked)),
            ends(12, "c4", "1 failed in 0.1s"),
        ];
        let lines: Vec<Line> = events
            .into_iter()
            .map(|event| match event {
                Event::Recorded(line) => line,
                other => panic!("not a line: {other:?}"),
            })
            .collect();
        let log = (0..lines.len()).filter_map(|at| render(&lines[..at], &lines[at]));
        let ended: Vec<String> = log
            .filter_map(|text| Some(text.lines().next()?.strip_prefix("  completed")?.to_owned()))
            .collect();
        assert_eq!(
            ended,
            [
                ", exit code 0",
                ", exit code 0, 1 failed",
                ", exit code 0, result not known",
                ", exit code 0, 2 passed",
                ", exit code 0",
                ", exit code 0, 1 failed",
            ]
        );
    }

    #[test]
    fn a_message_added_mid_run_is_shown_escaped() {
        let line = Line {
            seq: 4,
            parent: Some(3),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry: Entry::UserMessage {
                prompt: 1,
                text: "also check leap years\u{1b}[2J".to_owned(),
                attached: Vec::new(),
                pasted: Vec::new(),
            },
        };
        assert_eq!(
            render(&[], &line).unwrap(),
            "message: also check leap years\\u{1b}[2J\n"
        );
    }

    #[test]
    fn the_log_tells_of_the_notes_each_compaction_and_each_run_of_the_check() {
        let record = include_str!("../../halter-core/tests/fixtures/long_run_record.jsonl");
        let log: String = record
            .lines()
            .map(|text| serde_json::from_str::<Line>(text).unwrap())
            .filter(|line| {
                matches!(
                    line.entry,
                    Entry::SessionChanged(_)
                        | Entry::NotesWritten { .. }
                        | Entry::Compacted { .. }
                        | Entry::CheckStarted { .. }
                        | Entry::CheckFinished { .. }
                        | Entry::GuardMessage { .. }
                )
            })
            .filter_map(|line| render(&[], &line))
            .collect();
        assert_eq!(
            log,
            "check set to: make test\n\
             check: make test\n  completed, exit code 2\n  | 1 test failed\n\
             notes written by example-model-1\n\
             older turns compacted, tool calls: 1, bytes of digest: 87, messages of the user \
             kept word for word: 1\n\
             no notes: the model wrote none\n\
             older turns compacted, tool calls: 1, bytes of digest: 96, messages of the user \
             kept word for word: 1\n\
             check: make test\n  completed, exit code 2\n  | 1 test failed\n\
             check: failed, so its output went back to the model\n\
             check: make test\n  completed, exit code 2\n  | 1 test failed\n\
             no notes: the model call failed: the provider is overloaded\n\
             no notes: the model call was stopped\n\
             older turns compacted, tool calls: 1, bytes of digest: 110, messages of the user \
             kept word for word: 1\n\
             check: make test\n  timed_out\n  | starting\n\
             check taken away\n"
        );
    }

    #[test]
    fn each_fault_is_printed_whole_and_nothing_in_it_can_pass_for_halters_own_words() {
        let fault = |problem: &str| Fault {
            broken: Broken::Words("it counts\nboth ends".to_owned()),
            problem: problem.to_owned(),
            command: "cat <<'E'\n  a\nE".to_owned(),
            printed: "a\u{1b}[2J\n\nb".to_owned(),
        };
        let shown = inspected(
            &[fault("One.\nThe inspector showed no fault."), fault("Two.")],
            0,
            None,
        );
        let rest = "\x20  The task says: it counts\\nboth ends\n   Command:\n       cat <<'E'\n         a\n       E\n   \
                    Printed:\n       a\\u{1b}[2J\n       \n       b\n";
        assert_eq!(
            shown,
            format!(
                "The inspector showed 2 faults.\n\n1. One.\\nThe inspector showed no fault.\n{rest}\n2. Two.\n{rest}"
            )
        );
        let nothing = inspected(&[], 0, None);
        assert_eq!(
            nothing,
            "The inspector showed no fault. It misses many, so the work can still be wrong.\n"
        );
    }

    #[test]
    fn the_log_tells_of_each_helper_and_of_what_each_inspection_showed() {
        let record = include_str!("../../halter-core/tests/fixtures/helper_record.jsonl");
        let log: String = record
            .lines()
            .map(|text| serde_json::from_str::<Line>(text).unwrap())
            .filter(|line| {
                matches!(
                    line.entry,
                    Entry::HelperStarted { .. }
                        | Entry::HelperEnded { .. }
                        | Entry::Inspected { .. }
                        | Entry::GuardMessage { .. }
                )
            })
            .filter_map(|line| render(&[], &line))
            .collect();
        assert_eq!(
            log,
            "explorer 1 started: example-model-1\n\
             helper 1 ended: completed, 3 turns, 4000 tokens in, 100 out, $0.0018\n\
             inspector 2 started: example-model-1\n\
             helper 2 ended: completed, 9 turns, 13000 tokens in, 500 out, $0.0034\n\
             The inspector showed 1 fault.\n\n\
             1. With the later date first the result is below zero.\n   \
             The task says: never a negative number\n   \
             Command:\n       \
             python -c 'from src.dates import *; print(days_between(D2, D1))'\n   \
             Printed:\n       -1\n\n\
             Reports left out, because the inspector could not show them: 1\n\
             inspection: its faults went back to the model\n\
             inspector 3 started: example-model-1\n\
             helper 3 ended: turn_cap, 20 turns, 25000 tokens in, 900 out, $0.0053\n\
             The inspector showed 1 fault.\n\n\
             1. The test of the project for parse fails.\n   \
             A test of the project fails: tests/test_dates.py\n   \
             Command:\n       python -m pytest tests/test_dates.py\n   \
             Printed:\n       1 failed\n\n\
             The inspection changed these, and Halter could not put them back: \
             src/dates.db. The inspection changed the project's repository, such as its \
             commit or what is staged, and Halter does not change it back.\n\
             advisor 4 started: example-advisor-1\n\
             helper 4 ended: cut off, 1 turns, 1500 tokens in, 200 out, $0.0125\n"
        );
    }

    #[test]
    fn the_log_tells_of_the_start_and_the_end_of_each_job() {
        let record = include_str!("../../halter-core/tests/fixtures/job_record.jsonl");
        let log: String = record
            .lines()
            .map(|text| serde_json::from_str::<Line>(text).unwrap())
            .filter(|line| {
                matches!(
                    line.entry,
                    Entry::JobStarted { .. } | Entry::JobEnded { .. }
                )
            })
            .filter_map(|line| render(&[], &line))
            .collect();
        assert_eq!(
            log,
            "job 1 started, ports 5173, 6006: npm run dev\n\
             job 2 started: make test\n\
             job 2 ended after 3m 12s with exit code 1\n\
             job 1 was stopped by the model after 4m\n\
             job 3 started: ./missing\n\
             job 3 could not start: no such folder: /home/dev/dates\\u{1b}\\n\\tjob 9 ended\n\
             job 4 started: tail -f run.log\n\
             job 4 was stopped by the user after 1m 1s\n\
             job 5 started: ./serve\n\
             job 5 was ended by signal SIGKILL after 5s\n\
             job 6 started: yes\n\
             job 6 was stopped after 9s because the disk is nearly full\n\
             job 7 started: npm run watch\n\
             job 7 was stopped after 1h because /home/dev/dates/.env is a new file now, which \
             its sandbox could not keep closed\n\
             job 8 started: make docs\n\
             job 8 was stopped by a rewind after 30s\n\
             job 9 started: ./worker\n\
             job 9 was stopped with the session after 30s\n\
             job 10 started: cargo watch\n\
             job 11 started: make deploy\n\
             job 11 was stopped after 0s because job 10 was paused for its start and moved all the \
             same, so a file that it uses may have changed\n\
             job 10 was cut off when Halter stopped\n"
        );
    }

    #[test]
    fn a_prompt_whose_request_stays_too_large_says_what_takes_the_room() {
        let end = EndReason::ContextFull {
            largest: Some(LargestPart {
                part: RequestPart::ToolResult,
                seq: Some(7),
                tokens: 90_400,
            }),
        };
        let totals = Totals {
            turns: 1,
            usage: Usage::default(),
            cost_usd: None,
        };
        assert_eq!(
            prompt_ended(2, &end, &totals),
            "the largest part of the next request: the result of one tool call, about 91K tokens\n\
             prompt 2 ended: context_full, 1 turns, 0 tokens in, 0 out\n"
        );
    }

    #[test]
    fn a_guard_message_is_shown_under_the_guards_name() {
        let line = Line {
            seq: 8,
            parent: Some(7),
            ts: "2027-01-10T09:00:00Z".parse().unwrap(),
            entry: Entry::GuardMessage {
                prompt: 1,
                guard: Guard::FinishCheck,
                text: "Check the work.\u{1b}[2J".to_owned(),
            },
        };
        assert_eq!(
            render(&[], &line).unwrap(),
            "finish check: Check the work.\\u{1b}[2J\n"
        );
        assert_eq!(
            guard_message(Guard::CutOffReply, "Go on."),
            "cut-off reply: the output limit was reached, so the model was asked to go on\n"
        );
        assert_eq!(
            guard_message(Guard::EmptyReply, "Go on."),
            "empty reply: the model was asked to go on\n"
        );
        assert_eq!(
            guard_message(Guard::TypedCall, "Go on."),
            "typed call: a tool call was written as text, so nothing ran and the model was asked \
             to make it\n"
        );
    }

    #[test]
    fn a_failed_call_says_how_long_until_the_next_try_or_that_it_gave_up() {
        let failure = ModelFailure::Overloaded;
        assert_eq!(
            model_call_failed(2, &failure, Some(4_200)),
            "model call failed on attempt 2: overloaded; trying again in 4.2 s\n"
        );
        assert_eq!(
            model_call_failed(5, &failure, None),
            "model call failed on attempt 5: overloaded; giving up\n"
        );
    }

    #[test]
    fn a_call_to_an_added_tool_cannot_write_controls_to_the_terminal() {
        let input = serde_json::json!({"query": "413\u{9b}2J"});
        assert_eq!(
            tool_call("web_search", &input),
            "web_search {\"query\":\"413\\u{9b}2J\"}\n"
        );
    }

    #[test]
    fn a_command_outside_the_sandbox_is_told_from_one_inside() {
        let input = serde_json::json!({"command": "make deploy"});
        assert_eq!(tool_call("shell", &input), "$ make deploy\n");
        assert_eq!(
            tool_call(RUN_OUTSIDE, &input),
            "$ make deploy (outside the sandbox)\n"
        );
    }

    #[test]
    fn an_edit_is_shown_by_its_file_under_any_common_field_name() {
        for input in [
            serde_json::json!({"path": "a.py", "unknown": true}),
            serde_json::json!({"file_path": "a.py", "new_string": "x"}),
        ] {
            assert_eq!(tool_call("edit", &input), "edit a.py\n");
        }
    }

    #[test]
    fn a_rewind_says_where_it_went_and_how_many_paths_it_touched() {
        let lines: Vec<Line> =
            include_str!("../../halter-core/tests/fixtures/rewound_record.jsonl")
                .lines()
                .map(|text| serde_json::from_str(text).unwrap())
                .collect();
        assert_eq!(render(&[], &lines[18]).unwrap(), "rewinding to line 8\n");
        let mut rewound = lines[19].clone();
        assert_eq!(
            render(&[], &rewound).unwrap(),
            "rewound to line 8: 1 paths put back, 2 left alone\n"
        );
        let Entry::Rewound { receipt, .. } = &mut rewound.entry else {
            panic!("line 19 is {:?}", rewound.entry);
        };
        receipt.more_restored = 40;
        receipt.more_left_alone = 7;
        assert_eq!(
            render(&[], &rewound).unwrap(),
            "rewound to line 8: 41 paths put back, 9 left alone\n"
        );
        let Entry::Rewound { receipt, .. } = &mut rewound.entry else {
            panic!("line 19 is {:?}", rewound.entry);
        };
        receipt.files_unfinished = Some(FilesUntouched::CheckpointsOff);
        assert_eq!(
            render(&[], &rewound).unwrap(),
            "rewound to line 8: 41 paths put back, 9 left alone; it was cut off, and some files \
             may not be put back: the session takes no checkpoints\n"
        );
        assert_eq!(
            render(&[], &lines[29]).unwrap(),
            "no checkpoint: lock_busy\n"
        );
    }
}
