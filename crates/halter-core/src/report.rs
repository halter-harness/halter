//! The report on a session: what was asked, what the check said, what changed and what needs a look,
//! read from its record with no model call.

use std::path::Path;

use crate::active_path::active_path;
use crate::approval::Question;
use crate::context::id_and_name;
use crate::event::{Entry, Line, Totals};
use crate::model::Block;
use crate::rewind::session_changes::SessionChanges;
use crate::totals::session_totals;

mod asked;
mod changed_files;
mod check_runs;
mod jobs;
mod left_machine;
mod model_costs;
mod needs_a_look;
mod time_spent;

pub use crate::check_said::CheckSaid;
pub use crate::past_calls::RefusedBy;

pub use asked::{Asked, AskedAs};
pub(crate) use changed_files::edited_files;
pub use changed_files::{ChangedFiles, ChangesFrom};
pub use check_runs::{CheckRunAt, ReportedCheck, ReportedRun, SinceLastRun};
pub use jobs::ReportedJob;
pub use left_machine::{LeftMachine, ReachedBy, Reaching};
pub use model_costs::ModelCost;
pub use needs_a_look::{CallNamed, NeedsALook};
pub use time_spent::TimeSpent;

/// The facts of a session's report.
///
/// The same lines and the same changes always give the same report. Each fact with a `seq` names the
/// line it comes from, so a reader can open the conversation there. No credential is hidden beyond
/// what the record hides.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionReport {
    /// The session's id, or an empty text when the record does not start with one.
    pub session_id: String,
    /// What the whole session used.
    pub totals: Totals,
    /// The question that waits for an answer, or none.
    pub waiting: Option<OpenQuestion>,
    /// What the user asked, oldest first.
    pub asked: Vec<Asked>,
    /// The user's check and its runs, or none when there never was one.
    pub check: Option<ReportedCheck>,
    /// The files that the session changed.
    pub changed: ChangedFiles,
    /// The background jobs, in the order of their starts.
    pub jobs: Vec<ReportedJob>,
    /// What went out of the machine.
    pub left_machine: LeftMachine,
    /// What the user should look at, in the record's order.
    pub needs_a_look: Vec<NeedsALook>,
    /// Where the session's time went.
    pub time: TimeSpent,
    /// What each model cost, in the order they were first called. Models that were never answered
    /// are not in it.
    pub models: Vec<ModelCost>,
    /// The `seq` of each compaction.
    pub compactions: Vec<u64>,
    /// The model's newest notes on its work, or none when it wrote none.
    pub notes: Option<ModelText>,
    /// The last text of the model's in the conversation, or none when it wrote none.
    pub last_words: Option<ModelText>,
}

/// A question that waits for an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenQuestion {
    /// The line that asks it.
    pub seq: u64,
    /// What is asked.
    pub question: Question,
    /// The call it is about, or none when the record does not hold that.
    pub call: Option<String>,
}

/// A text that the model wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelText {
    /// The line that holds it.
    pub seq: u64,
    /// The text.
    pub text: String,
}

/// The report on the session of `lines`, its whole record.
///
/// `by_snapshots` is what the snapshots say the session changed, or none when it took none or they can't
/// be read. The files are then those of the edit tool's calls. A record of an older version gives
/// what it holds.
#[must_use]
pub fn session_report(lines: &[Line], by_snapshots: Option<&SessionChanges>) -> SessionReport {
    let path = active_path(lines);
    let manifest = lines.first().and_then(|line| match &line.entry {
        Entry::SessionStarted(manifest) => Some(manifest),
        _ => None,
    });
    let workspace = manifest.map_or("", |manifest| manifest.workspace.as_str());
    let changed = changed_files::changed_files(lines, by_snapshots);
    let compactions = lines.iter().filter_map(|line| match line.entry {
        Entry::Compacted { .. } => Some(line.seq),
        _ => None,
    });
    SessionReport {
        session_id: manifest.map_or_else(String::new, |manifest| manifest.session_id.clone()),
        totals: session_totals(lines),
        waiting: open_question(&path),
        asked: asked::asked(lines, &path),
        check: check_runs::reported_check(lines, &changed.files, workspace),
        changed,
        jobs: jobs::reported_jobs(lines),
        left_machine: left_machine::left_machine(lines, Path::new(workspace)),
        needs_a_look: needs_a_look::needs_a_look(lines, &path),
        time: time_spent::time_spent(lines),
        models: model_costs::model_costs(lines),
        compactions: compactions.collect(),
        notes: newest_notes(&path),
        last_words: last_words(&path),
    }
}

/// The question on `path` that has no answer yet.
fn open_question(path: &[&Line]) -> Option<OpenQuestion> {
    let mut open = None;
    for line in path {
        match &line.entry {
            Entry::ApprovalRequested {
                call_id, question, ..
            } => open = Some((line.seq, call_id, question)),
            Entry::ApprovalDecided { .. }
            | Entry::ToolCallFinished { .. }
            | Entry::PromptEnded { .. } => open = None,
            _ => {}
        }
    }
    let (seq, call_id, question) = open?;
    let replies = path.iter().rev().filter_map(|line| match &line.entry {
        Entry::AssistantMessage { blocks, .. } => Some(blocks),
        _ => None,
    });
    let asks = |block: &&Block| id_and_name(block).is_some_and(|(id, _)| id == call_id.as_str());
    Some(OpenQuestion {
        seq,
        question: question.clone(),
        call: replies
            .flat_map(|blocks| blocks.iter())
            .find(asks)
            .map(needs_a_look::call_words),
    })
}

fn newest_notes(path: &[&Line]) -> Option<ModelText> {
    path.iter().rev().find_map(|line| match &line.entry {
        Entry::NotesWritten { text, .. } => model_text(line.seq, text),
        _ => None,
    })
}

fn last_words(path: &[&Line]) -> Option<ModelText> {
    path.iter().rev().find_map(|line| match &line.entry {
        Entry::AssistantMessage { blocks, .. } => {
            let texts = blocks.iter().filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                Block::ToolCall { .. } | Block::MalformedToolCall { .. } => None,
            });
            model_text(line.seq, &texts.collect::<Vec<_>>().join("\n"))
        }
        _ => None,
    })
}

/// The text without the empty lines around it, or none when nothing is left.
fn model_text(seq: u64, text: &str) -> Option<ModelText> {
    let text = text.trim();
    (!text.is_empty()).then(|| ModelText {
        seq,
        text: text.to_owned(),
    })
}
