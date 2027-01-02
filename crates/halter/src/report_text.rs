//! The report on a session as blocks of rows, each with the line of the record it comes from.

use halter_core::approval::{DecidedBy, Question};
use halter_core::command_result::CommandResult;
use halter_core::duration_words::duration;
use halter_core::event::{EndReason, Line, NotesFailure, ToolStatus};
use halter_core::grant::GrantedValues;
use halter_core::inspection::left_changed;
use halter_core::job_ending::JobEnding;
use halter_core::receipt::RewindKind;
use halter_core::report::{
    Asked, AskedAs, CallNamed, ChangesFrom, CheckRunAt, CheckSaid, ModelText, NeedsALook,
    OpenQuestion, ReachedBy, Reaching, RefusedBy, ReportedCheck, ReportedJob, ReportedRun,
    SessionReport, SinceLastRun, TimeSpent, session_report,
};
use halter_core::rewind::session_changes::SessionChanges;
use halter_core::web_tools::WebTool;

use crate::command_words::beside_exit_code;
use crate::meter_line::grouped;
use crate::receipt_text::counted;
use crate::text_log::{finding_words, in_one_row, keys_text};
use crate::ui::file_differences::{LinesChanged, lines_changed};
use crate::ui::item_lines::{dollars, why_it_ended};
use crate::ui::theme::marks;

/// A session's report in words. Nothing in it is escaped yet, so whoever shows it does that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportText {
    /// The session's id.
    pub(crate) session_id: String,
    /// How long the session was, what it cost and how many turns it had.
    pub(crate) summary: String,
    /// The blocks, in the order they are read.
    pub(crate) blocks: Vec<ReportBlock>,
}

/// A part of the report under a heading of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReportBlock {
    pub(crate) heading: &'static str,
    /// Its rows, at least one.
    pub(crate) rows: Vec<ReportRow>,
}

/// One fact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReportRow {
    /// The line of the record it comes from, or none when it comes from many.
    pub(crate) seq: Option<u64>,
    /// What the user, the model or a command wrote, or a file's path. Empty for none.
    pub(crate) quoted: String,
    /// What Halter says of it. Empty for nothing.
    pub(crate) words: String,
    /// Whether the conversation doesn't show what this quotes, so that the page has to.
    pub(crate) is_only_here: bool,
}

/// What the report has besides the facts from the record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BesidesTheRecord {
    /// How many lines the session added to its files and removed from them, as far as that can be
    /// told.
    lines_changed: Option<LinesChanged>,
    /// Why the snapshots don't say what changed, or none when they do.
    no_snapshots: Option<String>,
}

/// The report on the session whose whole record is `lines`, with what the snapshots say it changed, or
/// why they say nothing, in words that go on after "because".
pub(crate) fn report_text(lines: &[Line], changes: Result<&SessionChanges, String>) -> ReportText {
    let report = session_report(lines, changes.as_ref().ok().copied());
    let besides = match changes {
        Ok(changes) => BesidesTheRecord {
            lines_changed: lines_changed(&changes.files.files),
            no_snapshots: None,
        },
        Err(why) => BesidesTheRecord {
            lines_changed: None,
            no_snapshots: Some(why),
        },
    };
    ReportText::new(&report, &besides)
}

/// The most characters of a command that the short form shows.
const MOST_QUOTED_CHARS: usize = 60;

/// The most hosts and the most things to look at that the short form names.
const MOST_NAMED: usize = 3;

/// A few lines on the session for a user who comes back to it, each a sentence or two.
pub(crate) fn short_form(report: &SessionReport) -> String {
    let mut lines = vec![format!("The session so far: {}.", summary(report))];
    let check = report.check.as_ref().map_or_else(Vec::new, check);
    lines.extend(
        check
            .last()
            .filter(|row| row.seq.is_some())
            .map(|run| format!("The check's last run: {}", run.words)),
    );
    let mut hosts: Vec<&str> = Vec::new();
    for host in report
        .left_machine
        .calls
        .iter()
        .flat_map(|call| &call.hosts)
    {
        if !hosts.contains(&host.as_str()) {
            hosts.push(host);
        }
    }
    if !hosts.is_empty() {
        lines.push(format!("It reached {}.", first_ones(&hosts)));
    }
    let looks = &report.needs_a_look;
    if looks.is_empty() {
        lines.push("Nothing needs a look.".to_owned());
    } else {
        let needs = if looks.len() == 1 { "needs" } else { "need" };
        let things = counted(looks.len() as u64, "thing");
        lines.push(format!("{things} {needs} a look:"));
        lines.extend(looks.iter().take(MOST_NAMED).map(|found| {
            let row = looked_at(found);
            let quoted: String = row.quoted.lines().next().unwrap_or_default().to_owned();
            let quoted: String = quoted.chars().take(MOST_QUOTED_CHARS).collect();
            let gap = if quoted.is_empty() { "" } else { "   " };
            format!("  {quoted}{gap}{}", row.words)
        }));
        if looks.len() > MOST_NAMED {
            lines.push(format!("  and {} more", looks.len() - MOST_NAMED));
        }
    }
    lines.push("Type /report for all of it, with the files that changed.".to_owned());
    lines.join("\n")
}

/// The first of `names`, and how many more there are.
fn first_ones(names: &[&str]) -> String {
    let more = names.len().saturating_sub(MOST_NAMED);
    let first = names[..names.len() - more].join(", ");
    match more {
        0 => first,
        _ => format!("{first} and {more} more"),
    }
}

impl ReportText {
    /// The words of `report`.
    fn new(report: &SessionReport, besides: &BesidesTheRecord) -> ReportText {
        let blocks = [
            ("Waiting for you", waiting(report.waiting.as_ref())),
            ("Asked", report.asked.iter().map(asked).collect()),
            ("Check", report.check.as_ref().map_or_else(Vec::new, check)),
            ("Changed", changed(report, besides)),
            ("Tests", tests(report)),
            ("Jobs", report.jobs.iter().map(job).collect()),
            ("Left the machine", left_the_machine(report)),
            ("Needs a look", needs_a_look(&report.needs_a_look)),
            ("Time", time(report)),
            ("Compacted", compacted(&report.compactions)),
            (
                "The model's notes, newest",
                only_here(text(report.notes.as_ref())),
            ),
            ("The model's last words", text(report.last_words.as_ref())),
        ];
        let blocks = blocks
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(heading, rows)| ReportBlock { heading, rows });
        ReportText {
            session_id: report.session_id.clone(),
            summary: summary(report),
            blocks: blocks.collect(),
        }
    }

    /// The same report with every value of `granted` replaced by its name.
    pub(crate) fn masked(mut self, granted: &GrantedValues) -> ReportText {
        for row in self.blocks.iter_mut().flat_map(|block| &mut block.rows) {
            row.quoted = granted.masked(&row.quoted);
            row.words = granted.masked(&row.words);
        }
        self
    }
}

impl ReportRow {
    fn said(words: impl Into<String>) -> ReportRow {
        ReportRow {
            words: words.into(),
            ..ReportRow::default()
        }
    }

    fn at(seq: u64, words: impl Into<String>) -> ReportRow {
        ReportRow {
            seq: Some(seq),
            ..ReportRow::said(words)
        }
    }

    fn quoting(self, quoted: impl Into<String>) -> ReportRow {
        ReportRow {
            quoted: quoted.into(),
            ..self
        }
    }
}

fn summary(report: &SessionReport) -> String {
    let mut parts = vec![time_of(report.time.length_ms())];
    parts.extend(report.totals.cost_usd.map(dollars));
    parts.push(counted(report.totals.turns.into(), "turn"));
    parts.join(", ")
}

/// A time in milliseconds, to the second.
fn time_of(milliseconds: u64) -> String {
    duration(milliseconds / 1000)
}

fn waiting(question: Option<&OpenQuestion>) -> Vec<ReportRow> {
    let Some(OpenQuestion {
        seq,
        question,
        call,
    }) = question
    else {
        return vec![ReportRow::said("Nothing.")];
    };
    let words = match question {
        Question::Command { findings, .. } | Question::ToolCall { findings, .. } => {
            let found: Vec<String> = findings.iter().map(finding_words).collect();
            format!("May it run? It {}.", found.join("; "))
        }
        Question::Keys { names, servers } => {
            format!("May commands use {}?", keys_text(names, servers))
        }
        Question::Hosts { hosts } => format!("May it reach {}?", hosts.join(", ")),
        Question::Folder { folder } => format!("May commands write in {folder}?"),
    };
    vec![ReportRow::at(*seq, words).quoting(call.clone().unwrap_or_default())]
}

fn asked(asked: &Asked) -> ReportRow {
    let mut words = match &asked.sent_as {
        AskedAs::Prompt { end: None, .. } => "It has not ended.".to_owned(),
        AskedAs::Prompt {
            end: Some(end),
            check,
        } => prompt_end(end, *check),
        AskedAs::WhileItWorked => "Sent while it worked.".to_owned(),
    };
    if asked.taken_back {
        words.push_str(" A rewind took it back.");
    }
    ReportRow::at(asked.seq, words).quoting(asked.text.clone())
}

fn prompt_end(end: &EndReason, check: Option<CheckSaid>) -> String {
    let ended = if let EndReason::ModelError { failure } = end {
        format!("The model call failed: {failure}.")
    } else {
        why_it_ended(end).into_owned()
    };
    let check = match (end, check) {
        // These ends are about the check themselves.
        (EndReason::CheckFailed | EndReason::CheckNotRun, _) | (_, None) => "",
        (_, Some(CheckSaid::Passed)) => " The check passed.",
        (_, Some(CheckSaid::Failed)) => " The check failed.",
        (_, Some(CheckSaid::NotRun)) => " The check did not run to its end.",
        (_, Some(CheckSaid::NotKnown)) => " The result of the check is not known.",
    };
    ended + check
}

fn check(check: &ReportedCheck) -> Vec<ReportRow> {
    let now = match &check.command {
        Some(command) => ReportRow {
            is_only_here: true,
            ..ReportRow::default().quoting(command)
        },
        None => ReportRow::said("It is off now."),
    };
    let last_ended = check.runs.iter().rposition(|run| run.status.is_some());
    let runs = check.runs.iter().enumerate().map(|(index, run)| {
        let mut row = ReportRow::at(run.seq, run_words(run));
        if check.command.as_ref() != Some(&run.command) {
            row = row.quoting(&run.command);
        }
        if let Some(since) = check.since_last_run.filter(|_| Some(index) == last_ended) {
            row.words.push_str(match since {
                SinceLastRun::NothingChanged => " No file changed since.",
                SinceLastRun::Changed => " A file changed since.",
                SinceLastRun::NotKnown => " A file may have changed since.",
            });
        }
        row
    });
    std::iter::once(now).chain(runs).collect()
}

/// The exit code, with what the command's output says besides.
fn exit_words(result: &CommandResult) -> String {
    format!("Exit {}{}", result.exit_code, beside_exit_code(result))
}

/// How a run of the check ended and what it ran on, in a sentence.
fn run_words(run: &ReportedRun) -> String {
    let ended = match (run.status, &run.result) {
        (Some(ToolStatus::Completed), Some(result)) => exit_words(result),
        (Some(ToolStatus::Completed), None) => "Ended by a signal".to_owned(),
        (Some(ToolStatus::TimedOut), _) => match run.duration_ms {
            Some(after) => format!("Timed out after {}", time_of(after)),
            None => "Timed out".to_owned(),
        },
        (Some(ToolStatus::Cancelled), _) => "Stopped".to_owned(),
        (
            Some(
                ToolStatus::Failed
                | ToolStatus::NotRun
                | ToolStatus::Rejected
                | ToolStatus::RefusedByBoundary,
            ),
            _,
        ) => "Halter could not run it to its end".to_owned(),
        (Some(ToolStatus::Unknown) | None, _) => "Cut off".to_owned(),
    };
    let on = match run.at {
        CheckRunAt::BeforeAnyWork => " before any work",
        CheckRunAt::WhenSet => " when you named it",
        CheckRunAt::SentBack => ", sent back to the model",
        CheckRunAt::FinishedWork => "",
    };
    format!("{ended}{on}.")
}

fn changed(report: &SessionReport, besides: &BesidesTheRecord) -> Vec<ReportRow> {
    let changed = &report.changed;
    let count = changed.files.len() as u64 + changed.more;
    let mut total = vec![match count {
        0 => match changed.from {
            ChangesFrom::Snapshots { .. } => "No file.".to_owned(),
            ChangesFrom::Edits => "No file by the edit tool.".to_owned(),
        },
        _ => counted(count, "file"),
    }];
    if let Some(lines) = besides.lines_changed {
        let added = format!("{}{}", marks::ADDED, grouped(lines.added as u64));
        let removed = format!("{}{}", marks::REMOVED, grouped(lines.removed as u64));
        // Not every file is text, and a session can change more of them than Halter opens.
        let of = match lines.files as u64 {
            files if files == count => String::new(),
            files => format!(" in {} of them", grouped(files)),
        };
        total.push(format!("{added} {removed}{of}"));
    }
    let mut rows = vec![ReportRow::said(total.join(", "))];
    let files = changed.files.iter();
    rows.extend(files.map(|file| ReportRow::default().quoting(file)));
    if changed.more > 0 {
        rows.push(ReportRow::said(format!(
            "And {} more.",
            grouped(changed.more)
        )));
    }
    match changed.from {
        ChangesFrom::Snapshots {
            calls_without_one: 0,
        } => {}
        ChangesFrom::Snapshots { calls_without_one } => rows.push(ReportRow::said(format!(
            "{} ran without a snapshot, so what changed then may be missing.",
            counted(calls_without_one.into(), "call")
        ))),
        ChangesFrom::Edits => {
            let why = besides.no_snapshots.as_deref();
            let why = why.map_or_else(String::new, |why| format!(", because {why}"));
            rows.push(ReportRow::said(format!(
                "Changes that commands made are missing{why}."
            )));
        }
    }
    rows
}

fn tests(report: &SessionReport) -> Vec<ReportRow> {
    let files: Vec<&str> = report.changed.tests().map(String::as_str).collect();
    let mut rows = Vec::new();
    if !files.is_empty() {
        rows.push(ReportRow::said(format!(
            "{} with test or spec in the path changed.",
            counted(files.len() as u64, "file")
        )));
        rows.extend(files.iter().map(|file| ReportRow::default().quoting(*file)));
    }
    let Some(check) = &report.check else {
        return rows;
    };
    let named = check.names_changed.iter();
    rows.extend(
        named.map(|file| {
            ReportRow::said("The check names this file, and it changed.").quoting(file)
        }),
    );
    if !check.runners.is_empty() {
        rows.push(ReportRow::said(format!(
            "{} can run files that Halter doesn't know of.",
            check.runners.join(" and ")
        )));
    }
    rows
}

fn job(job: &ReportedJob) -> ReportRow {
    let ports: Vec<String> = job.ports.iter().map(u16::to_string).collect();
    let on = match &ports[..] {
        [] => String::new(),
        [port] => format!(" on port {port}"),
        ports => format!(" on ports {}", ports.join(", ")),
    };
    let ended = match &job.ending {
        Some(ending) => job_end(ending, job.ran_ms),
        None => "has not ended".to_owned(),
    };
    ReportRow::at(job.seq, format!("Job {}{on} {ended}.", job.job)).quoting(&job.command)
}

/// How a job ended. A file's name in it starts no row of its own.
fn job_end(ending: &JobEnding, ran_ms: Option<u64>) -> String {
    in_one_row(&ending.words(ran_ms))
}

fn left_the_machine(report: &SessionReport) -> Vec<ReportRow> {
    let left = &report.left_machine;
    let mut rows: Vec<ReportRow> = left.calls.iter().map(reached).collect();
    if !left.hosts_known {
        rows.push(ReportRow::said(
            "Halter did not see what every command reached, so more may have left.",
        ));
    } else if rows.is_empty() {
        rows.push(ReportRow::said("Nothing."));
    }
    rows
}

fn reached(call: &Reaching) -> ReportRow {
    let by = match &call.by {
        ReachedBy::Command(command) => command.clone(),
        ReachedBy::Server(server) => format!("{} {}", server.name, server.tool),
        ReachedBy::Web(WebTool::Search) => "web search".to_owned(),
        ReachedBy::Web(WebTool::Fetch) => "web fetch".to_owned(),
        ReachedBy::Advisor(model) => format!("advisor {model}"),
    };
    let mut hosts = call.hosts.clone();
    if call.requests_unnamed > 0 {
        let more = if hosts.is_empty() { "" } else { "more " };
        hosts.push(counted(call.requests_unnamed, &format!("{more}request")));
    }
    let mut parts = Vec::new();
    if !hosts.is_empty() {
        parts.push(format!("Reached {}.", hosts.join(", ")));
    }
    if !call.credentials.is_empty() {
        parts.push(format!("It was given {}.", call.credentials.join(", ")));
    }
    if parts.is_empty() {
        let sent = match call.by {
            ReachedBy::Advisor(_) => "Got the user's messages, what ran and the diff.",
            ReachedBy::Command(_) | ReachedBy::Server(_) | ReachedBy::Web(_) => "Sent.",
        };
        parts.push(sent.to_owned());
    }
    ReportRow::at(call.seq, parts.join(" ")).quoting(by)
}

fn needs_a_look(found: &[NeedsALook]) -> Vec<ReportRow> {
    if found.is_empty() {
        return vec![ReportRow::said("Nothing.")];
    }
    found.iter().map(looked_at).collect()
}

fn looked_at(found: &NeedsALook) -> ReportRow {
    let call = |call: &CallNamed, words: String| ReportRow::at(call.seq, words).quoting(&call.text);
    match found {
        NeedsALook::CommandFailed {
            call: failed,
            result,
        } => {
            let ended = match result {
                Some(result) => exit_words(result),
                // A signal ended it, or Halter did.
                None => "No exit code".to_owned(),
            };
            call(failed, format!("{ended}, and it never ran again."))
        }
        NeedsALook::CommandTimedOut {
            call: stopped,
            after_ms,
        } => {
            let after = after_ms.map(|after| format!(" after {}", time_of(after)));
            let after = after.unwrap_or_default();
            call(
                stopped,
                format!("Timed out{after}, and it never ran again."),
            )
        }
        NeedsALook::CommandStopped { call: stopped } => {
            call(stopped, "Stopped, and it never ran again.".to_owned())
        }
        NeedsALook::ResultUnknown { call: unknown } => {
            call(unknown, "Nobody can tell how far it got.".to_owned())
        }
        NeedsALook::NoResult { call: open } => call(open, "It has no result yet.".to_owned()),
        NeedsALook::Refused { call: refused, by } => {
            call(refused, format!("Refused by {}.", refuser(*by)))
        }
        NeedsALook::JobEnded {
            seq,
            job,
            command,
            ending,
            ran_ms,
            result,
        } => {
            let what = if *ending == JobEnding::CutOff {
                "Nobody can tell how far it got."
            } else {
                "It never ran again."
            };
            let ended = job_end(ending, *ran_ms);
            let counts = result.as_ref().map_or_default(beside_exit_code);
            ReportRow::at(*seq, format!("Job {job} {ended}{counts}. {what}")).quoting(command)
        }
        NeedsALook::SnapshotsFailed {
            seq,
            times,
            failure,
        } => {
            let failed = match times {
                1 => "A snapshot failed".to_owned(),
                _ => format!(
                    "{} failed, the last one",
                    counted((*times).into(), "snapshot")
                ),
            };
            let what = "A rewind can't take back what ran then.";
            ReportRow::at(*seq, format!("{failed} because {failure}. {what}"))
        }
        NeedsALook::Rewound {
            seq,
            target,
            kind,
            is_whole,
        } => {
            let what = match kind {
                RewindKind::FilesAndConversation => "The files and the conversation went",
                RewindKind::Conversation => "The conversation went",
                RewindKind::Files => "The files went",
            };
            let part = if *is_whole {
                ""
            } else {
                " Some of it could not be taken back."
            };
            ReportRow::at(*seq, format!("{what} back to #{target}.{part}"))
        }
        NeedsALook::CompactedWithoutNotes { seq, failure } => {
            let why = why_no_notes(failure.as_ref());
            ReportRow::at(
                *seq,
                format!("Older turns left the model's view with no notes: {why}."),
            )
        }
        NeedsALook::InspectionLeftAChange {
            seq,
            files,
            repository_moved,
        } => {
            let words = left_changed(files, *repository_moved);
            ReportRow::at(*seq, words.unwrap_or_default())
        }
    }
}

fn why_no_notes(failure: Option<&NotesFailure>) -> String {
    match failure {
        None => "the model was not asked for any".to_owned(),
        Some(NotesFailure::ModelError { failure }) => {
            format!("the call for them failed: {failure}")
        }
        Some(NotesFailure::Stopped) => "the call for them was stopped".to_owned(),
        Some(NotesFailure::NoText) => "the model wrote none".to_owned(),
    }
}

fn refuser(by: Option<RefusedBy>) -> &'static str {
    match by {
        None => "Halter's own rules",
        Some(RefusedBy::Hook) => "one of your hooks",
        Some(RefusedBy::Answer(by)) => match by {
            DecidedBy::Person | DecidedBy::Editor | DecidedBy::ResumeFlag => "you",
            DecidedBy::Reviewer => "the reviewer model",
            DecidedBy::RefuseSetting => "the refuse setting",
            // An allow never refuses, but the record can say so.
            DecidedBy::AllowSetting => "the allow setting",
            DecidedBy::BypassSetting => "bypass mode",
            DecidedBy::Cancel => "a cancel",
            DecidedBy::Unanswered => "no answer",
        },
    }
}

fn time(report: &SessionReport) -> Vec<ReportRow> {
    let TimeSpent {
        model_ms,
        commands_ms,
        check_ms,
        inspection_ms,
        model_waits_ms,
        questions_ms,
        between_prompts_ms,
        stopped_ms,
        halter_ms,
    } = report.time;
    let parts = [
        ("model", model_ms),
        ("commands", commands_ms),
        ("check", check_ms),
        ("inspection", inspection_ms),
        ("waiting to call the model again", model_waits_ms),
        ("waiting for your answers", questions_ms),
        ("between prompts", between_prompts_ms),
        ("with no Halter running", stopped_ms),
        ("Halter itself", halter_ms),
    ];
    let long = parts.iter().filter(|(_, spent)| *spent >= 1000);
    let long: Vec<String> = long
        .map(|(on, spent)| format!("{on} {}", time_of(*spent)))
        .collect();
    let spent = if long.is_empty() {
        "Less than a second.".to_owned()
    } else {
        long.join(", ")
    };
    let mut rows = vec![ReportRow::said(spent)];
    if report.models.len() > 1 || report.models.iter().any(|model| model.account.is_some()) {
        rows.extend(report.models.iter().map(|model| {
            let cost = model.cost_usd.map(dollars);
            let name = match &model.account {
                Some(account) => format!("{} (API key {account})", model.model),
                None => model.model.clone(),
            };
            ReportRow::said(cost.unwrap_or_else(|| "Its cost is not known.".to_owned()))
                .quoting(&name)
        }));
    }
    rows
}

fn compacted(at: &[u64]) -> Vec<ReportRow> {
    let words = "Older turns left the model's view.";
    at.iter().map(|&seq| ReportRow::at(seq, words)).collect()
}

fn only_here(mut rows: Vec<ReportRow>) -> Vec<ReportRow> {
    for row in &mut rows {
        row.is_only_here = true;
    }
    rows
}

fn text(text: Option<&ModelText>) -> Vec<ReportRow> {
    let row = |text: &ModelText| ReportRow::at(text.seq, "").quoting(&text.text);
    text.map(row).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use halter_core::checkpoints::CheckpointFailure;
    use halter_core::model::ModelFailure;
    use halter_core::report::ChangedFiles;
    use serde_json::json;

    use super::*;

    const LONG_RUN: &str = include_str!("../../halter-core/tests/fixtures/long_run_record.jsonl");
    const BOUNDARY: &str = include_str!("../../halter-core/tests/fixtures/boundary_record.jsonl");
    const EXTENSION: &str = include_str!("../../halter-core/tests/fixtures/extension_record.jsonl");

    fn report_on(record: &str) -> SessionReport {
        let lines = record.lines().map(serde_json::from_str::<Line>);
        session_report(&lines.collect::<Result<Vec<_>, _>>().unwrap(), None)
    }

    fn told(report: &SessionReport) -> ReportText {
        ReportText::new(report, &BesidesTheRecord::default())
    }

    /// The rows under `heading`, each with its line's number, what it quotes and its words.
    fn rows<'a>(text: &'a ReportText, heading: &str) -> Vec<(Option<u64>, &'a str, &'a str)> {
        let block = text.blocks.iter().find(|block| block.heading == heading);
        let rows = block.map_or(&[][..], |block| &block.rows);
        rows.iter()
            .map(|row| (row.seq, row.quoted.as_str(), row.words.as_str()))
            .collect()
    }

    fn look(found: &NeedsALook) -> String {
        looked_at(found).words
    }

    fn named(text: &str) -> CallNamed {
        CallNamed {
            seq: 4,
            text: text.to_owned(),
        }
    }

    #[test]
    fn a_long_run_reads_from_what_waits_to_the_last_words() {
        let text = told(&report_on(LONG_RUN));

        assert_eq!(text.summary, "1m 27s, $0.0040, 6 turns");
        let headings: Vec<_> = text.blocks.iter().map(|block| block.heading).collect();
        assert_eq!(
            headings,
            [
                "Waiting for you",
                "Asked",
                "Check",
                "Changed",
                "Left the machine",
                "Needs a look",
                "Time",
                "Compacted",
                "The model's notes, newest",
                "The model's last words"
            ]
        );
        assert_eq!(rows(&text, "Waiting for you"), [(None, "", "Nothing.")]);
        assert_eq!(
            rows(&text, "Asked"),
            [
                (
                    Some(4),
                    "make the failing test pass",
                    "The check still fails."
                ),
                (
                    Some(31),
                    "start the server first",
                    "The check did not run to its end."
                ),
            ]
        );
        assert_eq!(
            rows(&text, "Check"),
            [
                (None, "", "It is off now."),
                (Some(2), "make test", "Exit 2 before any work."),
                (Some(23), "make test", "Exit 2, sent back to the model."),
                (Some(28), "make test", "Exit 2."),
                (
                    Some(37),
                    "make test",
                    "Timed out after 3s. No file changed since."
                ),
            ]
        );
        assert_eq!(
            rows(&text, "Needs a look"),
            [
                (
                    Some(20),
                    "",
                    "Older turns left the model's view with no notes: the model wrote none."
                ),
                (
                    Some(34),
                    "",
                    "Older turns left the model's view with no notes: the call for them was \
                     stopped."
                ),
            ]
        );
        let time = "model 15s, check 6s, between prompts 1m 5s";
        assert_eq!(rows(&text, "Time"), [(None, "", time)]);
        let left = "Older turns left the model's view.";
        assert_eq!(
            rows(&text, "Compacted"),
            [
                (Some(14), "", left),
                (Some(20), "", left),
                (Some(34), "", left)
            ]
        );
        let last = [(Some(36), "The server is up.", "")];
        assert_eq!(rows(&text, "The model's last words"), last);
    }

    #[test]
    fn what_left_the_machine_and_who_refused_what_is_told() {
        let text = told(&report_on(BOUNDARY));
        assert_eq!(
            rows(&text, "Left the machine"),
            [(
                Some(5),
                "pip install -r requirements.txt",
                "Reached pypi.org, files.pythonhosted.org."
            )]
        );
        assert_eq!(
            rows(&text, "Needs a look"),
            [
                (
                    Some(4),
                    "terraform destroy",
                    "Refused by Halter's own rules."
                ),
                (Some(15), "make deploy", "Refused by the reviewer model."),
            ]
        );
        // Two models answered, so each has its cost.
        assert_eq!(
            rows(&text, "Time")[1..],
            [
                (None, "example-model-1", "$0.0032"),
                (None, "example-reviewer-1", "$0.0004"),
            ]
        );

        let text = told(&report_on(EXTENSION));
        assert_eq!(
            rows(&text, "Left the machine"),
            [
                (Some(4), "github get_issue", "Reached api.github.com."),
                (Some(8), "web search", "Sent."),
            ]
        );
    }

    #[test]
    fn a_call_that_reached_out_tells_of_the_requests_and_the_credentials() {
        let call = |hosts: &[&str], requests_unnamed, credentials: &[&str]| {
            let owned = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();
            reached(&Reaching {
                seq: 3,
                by: ReachedBy::Web(WebTool::Fetch),
                hosts: owned(hosts),
                requests_unnamed,
                credentials: owned(credentials),
            })
        };
        let all = call(&["a.example", "b.example"], 2, &["CI_TOKEN", "KEY"]);
        assert_eq!(
            all.words,
            "Reached a.example, b.example, 2 more requests. It was given CI_TOKEN, KEY."
        );
        assert_eq!(all.quoted, "web fetch");
        assert_eq!(call(&[], 1, &[]).words, "Reached 1 request.");
        assert_eq!(call(&[], 0, &["KEY"]).words, "It was given KEY.");
        let asked = reached(&Reaching {
            seq: 3,
            by: ReachedBy::Advisor("example-model-2".to_owned()),
            hosts: Vec::new(),
            requests_unnamed: 0,
            credentials: Vec::new(),
        });
        assert_eq!(asked.quoted, "advisor example-model-2");
        assert_eq!(
            asked.words,
            "Got the user's messages, what ran and the diff."
        );
    }

    #[test]
    fn a_question_that_waits_says_what_is_asked() {
        let mut report = report_on(LONG_RUN);
        let mut ask = |question: serde_json::Value| {
            report.waiting = Some(OpenQuestion {
                seq: 9,
                question: serde_json::from_value(question).unwrap(),
                call: Some("curl a.example".to_owned()),
            });
            let text = told(&report);
            let [(Some(9), "curl a.example", words)] = rows(&text, "Waiting for you")[..] else {
                panic!("one question waits");
            };
            words.to_owned()
        };
        let command = json!({"kind": "command", "findings": [{"finding": "grant", "name": "KEY"}],
            "script_files": []});
        assert_eq!(ask(command), "May it run? It asks for KEY itself.");
        let hosts = json!({"kind": "hosts", "hosts": ["a.example", "b.example"]});
        assert_eq!(ask(hosts), "May it reach a.example, b.example?");
    }

    #[test]
    fn how_a_prompt_ended_is_told_with_its_check() {
        let asked_as = |sent_as| {
            asked(&Asked {
                seq: 1,
                text: "Go".to_owned(),
                sent_as,
                taken_back: false,
            })
            .words
        };
        let prompt = |end, check| asked_as(AskedAs::Prompt { end, check });
        let done = Some(EndReason::Completed);
        assert_eq!(prompt(None, None), "It has not ended.");
        assert_eq!(prompt(done.clone(), None), "Done.");
        for (verdict, words) in [
            (CheckSaid::Passed, "Done. The check passed."),
            (CheckSaid::Failed, "Done. The check failed."),
            (CheckSaid::NotRun, "Done. The check did not run to its end."),
            (
                CheckSaid::NotKnown,
                "Done. The result of the check is not known.",
            ),
        ] {
            assert_eq!(prompt(done.clone(), Some(verdict)), words);
        }
        let failed = prompt(Some(EndReason::CheckFailed), Some(CheckSaid::Failed));
        assert_eq!(failed, "The check still fails.");
        let failure = ModelFailure::ConnectionLost;
        let words = format!("The model call failed: {failure}.");
        assert_eq!(prompt(Some(EndReason::ModelError { failure }), None), words);
        assert_eq!(asked_as(AskedAs::WhileItWorked), "Sent while it worked.");
        let taken_back = asked(&Asked {
            seq: 1,
            text: "Go".to_owned(),
            sent_as: AskedAs::WhileItWorked,
            taken_back: true,
        });
        assert_eq!(
            taken_back.words,
            "Sent while it worked. A rewind took it back."
        );
    }

    #[test]
    fn each_end_of_a_run_of_the_check_has_words() {
        let run = |status, exit_code: Option<i32>, duration_ms| {
            run_words(&ReportedRun {
                seq: 2,
                command: "make test".to_owned(),
                status,
                result: exit_code.map(|code| CommandResult::new("make test", code, "")),
                duration_ms,
                at: CheckRunAt::WhenSet,
            })
        };
        let done = Some(ToolStatus::Completed);
        let late = Some(ToolStatus::TimedOut);
        for (told, words) in [
            (run(done, Some(0), None), "Exit 0"),
            (run(done, None, None), "Ended by a signal"),
            (run(late, None, Some(90_000)), "Timed out after 1m 30s"),
            (run(late, None, None), "Timed out"),
            (run(Some(ToolStatus::Cancelled), None, None), "Stopped"),
            (
                run(Some(ToolStatus::Failed), None, None),
                "Halter could not run it to its end",
            ),
            (run(Some(ToolStatus::Unknown), None, None), "Cut off"),
            (run(None, None, None), "Cut off"),
        ] {
            assert_eq!(told, format!("{words} when you named it."));
        }
    }

    #[test]
    fn the_last_run_that_ended_says_whether_a_file_changed_since() {
        let mut report = report_on(LONG_RUN);
        let check = report.check.as_mut().unwrap();
        check.command = Some("make test".to_owned());
        check.runs[3].status = None;
        for (since, words) in [
            (SinceLastRun::NothingChanged, "No file changed since."),
            (SinceLastRun::Changed, "A file changed since."),
            (SinceLastRun::NotKnown, "A file may have changed since."),
        ] {
            report.check.as_mut().unwrap().since_last_run = Some(since);
            let text = told(&report);
            assert_eq!(
                rows(&text, "Check")[3..],
                [
                    (Some(28), "", format!("Exit 2. {words}").as_str()),
                    (Some(37), "", "Cut off."),
                ]
            );
        }
    }

    #[test]
    fn the_check_as_it_is_now_and_the_notes_are_read_on_the_page() {
        let mut report = report_on(LONG_RUN);
        report.check.as_mut().unwrap().command = Some("make test".to_owned());
        let blocks = told(&report).blocks;
        let only_here = blocks
            .iter()
            .flat_map(|block| &block.rows)
            .filter(|row| row.is_only_here);
        assert_eq!(
            only_here.map(|row| row.quoted.as_str()).collect::<Vec<_>>(),
            [
                "make test",
                "The test wants whole days. Next: run the test."
            ]
        );
    }

    #[test]
    fn what_changed_says_what_it_does_not_know() {
        let mut report = report_on(LONG_RUN);
        report.changed = ChangedFiles {
            files: vec!["src/a.rs".to_owned(), "tests/a.rs".to_owned()],
            more: 1_200,
            from: ChangesFrom::Snapshots {
                calls_without_one: 2,
            },
        };
        let check = report.check.as_mut().unwrap();
        check.names_changed = vec!["tests/a.rs".to_owned()];
        check.runners = vec!["make".to_owned(), "npm".to_owned()];
        let besides = BesidesTheRecord {
            lines_changed: Some(LinesChanged {
                added: 1_612,
                removed: 340,
                files: 200,
            }),
            no_snapshots: None,
        };
        let text = ReportText::new(&report, &besides);
        assert_eq!(
            rows(&text, "Changed"),
            [
                (None, "", "1202 files, +1,612 −340 in 200 of them"),
                (None, "src/a.rs", ""),
                (None, "tests/a.rs", ""),
                (None, "", "And 1,200 more."),
                (
                    None,
                    "",
                    "2 calls ran without a snapshot, so what changed then may be missing."
                ),
            ]
        );
        assert_eq!(
            rows(&text, "Tests"),
            [
                (None, "", "1 file with test or spec in the path changed."),
                (None, "tests/a.rs", ""),
                (
                    None,
                    "tests/a.rs",
                    "The check names this file, and it changed."
                ),
                (
                    None,
                    "",
                    "make and npm can run files that Halter doesn't know of."
                ),
            ]
        );

        let every_file = BesidesTheRecord {
            lines_changed: Some(LinesChanged {
                added: 5,
                removed: 0,
                files: 1_202,
            }),
            no_snapshots: None,
        };
        let total = &changed(&report, &every_file)[0];
        assert_eq!(total, &ReportRow::said("1202 files, +5 −0"));

        report.changed.files.clear();
        report.changed.more = 0;
        report.changed.from = ChangesFrom::Snapshots {
            calls_without_one: 0,
        };
        let changed = changed(&report, &BesidesTheRecord::default());
        assert_eq!(changed, [ReportRow::said("No file.")]);
    }

    #[test]
    fn each_thing_that_needs_a_look_says_why() {
        let failed = |exit_code: Option<i32>| NeedsALook::CommandFailed {
            call: named("make"),
            result: exit_code.map(|code| CommandResult::new("make", code, "")),
        };
        assert_eq!(look(&failed(Some(2))), "Exit 2, and it never ran again.");
        assert_eq!(look(&failed(None)), "No exit code, and it never ran again.");
        let timed_out = NeedsALook::CommandTimedOut {
            call: named("npm run e2e"),
            after_ms: Some(120_000),
        };
        assert_eq!(
            look(&timed_out),
            "Timed out after 2m, and it never ran again."
        );
        let open = NeedsALook::NoResult {
            call: named("npm run e2e"),
        };
        assert_eq!(look(&open), "It has no result yet.");
        let snapshots = |times| {
            look(&NeedsALook::SnapshotsFailed {
                seq: 4,
                times,
                failure: CheckpointFailure::DiskFull,
            })
        };
        assert_eq!(
            snapshots(1),
            "A snapshot failed because the disk is full. A rewind can't take back what ran then."
        );
        assert!(snapshots(3).starts_with("3 snapshots failed, the last one because the disk"));
        let rewound = |kind, is_whole| {
            look(&NeedsALook::Rewound {
                seq: 9,
                target: 4,
                kind,
                is_whole,
            })
        };
        let inspected = NeedsALook::InspectionLeftAChange {
            seq: 9,
            files: vec!["a.db".to_owned()],
            repository_moved: false,
        };
        assert_eq!(
            look(&inspected),
            "The inspection changed these, and Halter could not put them back: a.db."
        );
        assert_eq!(
            rewound(RewindKind::Files, true),
            "The files went back to #4."
        );
        assert_eq!(
            rewound(RewindKind::Conversation, false),
            "The conversation went back to #4. Some of it could not be taken back."
        );
        for (by, words) in [
            (RefusedBy::Hook, "Refused by one of your hooks."),
            (RefusedBy::Answer(DecidedBy::Person), "Refused by you."),
            (
                RefusedBy::Answer(DecidedBy::RefuseSetting),
                "Refused by the refuse setting.",
            ),
        ] {
            let refused = NeedsALook::Refused {
                call: named("git push"),
                by: Some(by),
            };
            assert_eq!(look(&refused), words);
        }
    }

    #[test]
    fn each_job_says_how_it_ended_and_after_how_long() {
        let mut report = report_on(LONG_RUN);
        assert_eq!(rows(&told(&report), "Jobs"), []);
        let job = |seq, job, command: &str, ports: &[u16], ending, ran_ms| ReportedJob {
            seq,
            job,
            command: command.to_owned(),
            ports: ports.to_vec(),
            ending,
            ran_ms,
        };
        let failed = JobEnding::Exited {
            exit_code: Some(1),
            signal: None,
        };
        report.jobs = vec![
            job(5, 1, "npm run dev", &[5173], None, None),
            job(9, 2, "make test", &[], Some(failed), Some(192_400)),
            job(
                12,
                3,
                "make serve",
                &[8000, 8001],
                Some(JobEnding::StoppedByModel),
                Some(4_000),
            ),
        ];

        assert_eq!(
            rows(&told(&report), "Jobs"),
            [
                (Some(5), "npm run dev", "Job 1 on port 5173 has not ended."),
                (
                    Some(9),
                    "make test",
                    "Job 2 ended after 3m 12s with exit code 1."
                ),
                (
                    Some(12),
                    "make serve",
                    "Job 3 on ports 8000, 8001 was stopped by the model after 4s."
                ),
            ]
        );
    }

    #[test]
    fn a_job_that_needs_a_look_says_whether_it_may_have_done_a_part() {
        let ended = |ending, ran_ms| {
            looked_at(&NeedsALook::JobEnded {
                seq: 7,
                job: 2,
                command: "make test".to_owned(),
                ending,
                ran_ms,
                result: None,
            })
        };
        let failed = JobEnding::Exited {
            exit_code: Some(1),
            signal: None,
        };
        assert_eq!(
            ended(failed, Some(3_000)),
            ReportRow::at(
                7,
                "Job 2 ended after 3s with exit code 1. It never ran again."
            )
            .quoting("make test")
        );
        let command = "pytest | tail";
        let result = CommandResult::new(command, 0, "1 failed in 0.10s");
        let hidden = looked_at(&NeedsALook::JobEnded {
            seq: 7,
            job: 2,
            command: command.to_owned(),
            ending: JobEnding::Exited {
                exit_code: Some(0),
                signal: None,
            },
            ran_ms: Some(3_000),
            result: Some(result),
        });
        assert_eq!(
            hidden.words,
            "Job 2 ended after 3s with exit code 0, 1 failed. It never ran again."
        );
        assert_eq!(
            ended(JobEnding::CutOff, None).words,
            "Job 2 was cut off when Halter stopped. Nobody can tell how far it got."
        );
        let reason = "no such folder\nJob 3 is fine".to_owned();
        assert_eq!(
            ended(JobEnding::FailedToStart { reason }, None).words,
            "Job 2 could not start: no such folder\\nJob 3 is fine. It never ran again."
        );
    }

    #[test]
    fn the_short_form_names_the_check_the_hosts_and_the_first_things_to_look_at() {
        let mut report = report_on(LONG_RUN);
        let last = "The check's last run: Timed out after 3s. No file changed since.";
        assert_eq!(
            short_form(&report),
            format!(
                "The session so far: 1m 27s, $0.0040, 6 turns.\n\
                 {last}\n\
                 2 things need a look:\n  \
                 Older turns left the model's view with no notes: the model wrote none.\n  \
                 Older turns left the model's view with no notes: the call for them was stopped.\n\
                 Type /report for all of it, with the files that changed."
            )
        );

        let reaching = |hosts: &[&str]| Reaching {
            seq: 1,
            by: ReachedBy::Command("uv sync".to_owned()),
            hosts: hosts.iter().map(|&host| host.to_owned()).collect(),
            requests_unnamed: 0,
            credentials: Vec::new(),
        };
        report.left_machine.calls = vec![
            reaching(&["a.example", "b.example"]),
            reaching(&["a.example", "c.example", "d.example"]),
        ];
        let failed = NeedsALook::CommandFailed {
            call: named(&format!("{}\nsecond line", "x".repeat(70))),
            result: Some(CommandResult::new("make", 2, "")),
        };
        report.needs_a_look = vec![failed; 5];
        let short = short_form(&report);
        let lines: Vec<&str> = short.lines().collect();
        assert_eq!(
            lines[2],
            "It reached a.example, b.example, c.example and 1 more."
        );
        assert_eq!(lines[3], "5 things need a look:");
        let row = format!("  {}   Exit 2, and it never ran again.", "x".repeat(60));
        assert_eq!(lines[4..7], [&row; 3]);
        assert_eq!(lines[7], "  and 2 more");
        report.needs_a_look.truncate(3);
        report.left_machine.calls.truncate(1);
        report.left_machine.calls[0]
            .hosts
            .push("c.example".to_owned());
        let short = short_form(&report);
        assert!(short.contains("It reached a.example, b.example, c.example.\n"));
        assert!(!short.contains(" more"), "{short}");
        report.needs_a_look.truncate(1);
        assert!(short_form(&report).contains("1 thing needs a look:\n"));
    }

    #[test]
    fn a_credential_is_hidden_in_what_is_quoted_and_in_the_words() {
        let granted = GrantedValues::new(
            &["CI_TOKEN".to_owned()],
            &[("CI_TOKEN".into(), "made-up-token-01".into())],
        );
        let row = ReportRow::at(1, "Reached made-up-token-01.example.")
            .quoting("curl -H made-up-token-01");
        let report = ReportText {
            session_id: "s".to_owned(),
            summary: String::new(),
            blocks: vec![ReportBlock {
                heading: "Left the machine",
                rows: vec![row],
            }],
        };
        assert_eq!(
            rows(&report.masked(&granted), "Left the machine"),
            [(Some(1), "curl -H [CI_TOKEN]", "Reached [CI_TOKEN].example.")]
        );
    }
}
