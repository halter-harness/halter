//! What a person needs to pick one of a workspace's earlier sessions: when it was last used,
//! its latest prompt, what it cost, and whether it can be opened.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use jiff::Timestamp;

use crate::active_path::active_path;
use crate::event::{Entry, Line};
use crate::record::{RecordError, in_use, read_lines, record_path};
use crate::totals::prompt_and_session_totals;

/// The sessions of one workspace that had a prompt, the one used last first.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionList {
    /// The sessions whose records could be read.
    pub sessions: Vec<SessionSummary>,
    /// How many more records name the workspace and can't be read, such as one that a later
    /// Halter wrote or a damaged one.
    pub unreadable: usize,
}

/// One session, as its record shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSummary {
    /// The session's id.
    pub session_id: String,
    /// When its last line was written.
    pub last_used: Timestamp,
    /// The latest prompt of the conversation the session is on.
    pub prompt: String,
    /// How many prompts the session has had, those on a branch that a rewind left included.
    pub prompts: usize,
    /// What the session has cost, when its prices are known.
    pub cost_usd: Option<f64>,
    /// Whether it can be opened, and what waits there.
    pub standing: Standing,
}

/// How a session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Its last prompt ended.
    Ended,
    /// Its last prompt was cut off.
    CutOff,
    /// Another Halter process has it open.
    InUse,
}

/// Finds the sessions in `sessions_dir` that worked in `workspace`, which is a path with its
/// links followed, as a session's first line has it.
///
/// It changes nothing in any record. A folder that is no session, or whose record is still
/// empty, is passed over, and a session that never had a prompt is left out, since there is
/// nothing to go back to. A sessions folder that does not exist holds no sessions. Any other
/// failure to list the folder is an error.
pub fn sessions_of(sessions_dir: &Path, workspace: &Path) -> std::io::Result<SessionList> {
    let mut list = SessionList {
        sessions: Vec::new(),
        unreadable: 0,
    };
    let folders = match std::fs::read_dir(sessions_dir) {
        Ok(folders) => folders,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(list),
        Err(error) => return Err(error),
    };
    for folder in folders {
        let name = folder?.file_name();
        let Some(session_id) = name.to_str() else {
            continue;
        };
        let Ok(record) = record_path(sessions_dir, session_id) else {
            continue;
        };
        if !worked_in(&record, workspace) {
            continue;
        }
        match summary(sessions_dir, session_id) {
            Ok(summary) => list.sessions.extend(summary),
            Err(_) => list.unreadable += 1,
        }
    }
    list.sessions
        .sort_by_key(|session| std::cmp::Reverse(session.last_used));
    Ok(list)
}

/// Whether the record at `path` says its session worked in `workspace`. Only the first line is
/// read, whatever its format's version, so a folder full of other workspaces' long records is
/// quick to go through.
fn worked_in(path: &Path, workspace: &Path) -> bool {
    let mut first_line = String::new();
    let read = File::open(path).and_then(|file| BufReader::new(file).read_line(&mut first_line));
    if read.is_err() {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(&first_line)
        .is_ok_and(|line| line["workspace"].as_str().map(Path::new) == Some(workspace))
}

/// The session's summary, or none when it never had a prompt.
fn summary(sessions_dir: &Path, session_id: &str) -> Result<Option<SessionSummary>, RecordError> {
    let lines = read_lines(sessions_dir, session_id)?;
    let path = active_path(&lines);
    let prompt = path.iter().rev().find_map(|line| match &line.entry {
        Entry::PromptStarted { text, .. } => Some(text.clone()),
        _ => None,
    });
    let (Some(prompt), Some(last)) = (prompt, lines.last()) else {
        return Ok(None);
    };
    let prompts = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::PromptStarted { .. }))
        .count();
    let prices = match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) => {
            manifest.profile.price_usd_per_million_tokens.as_ref()
        }
        _ => None,
    };
    let (_, totals) = prompt_and_session_totals(&lines, prices);
    let standing = if in_use(sessions_dir, session_id)? {
        Standing::InUse
    } else if prompt_is_open(&path) {
        Standing::CutOff
    } else {
        Standing::Ended
    };
    Ok(Some(SessionSummary {
        session_id: session_id.to_owned(),
        last_used: last.ts,
        prompt,
        prompts,
        cost_usd: totals.cost_usd,
        standing,
    }))
}

/// Whether the conversation's last prompt has no end yet.
fn prompt_is_open(path: &[&Line]) -> bool {
    path.iter()
        .rev()
        .find_map(|line| match line.entry {
            Entry::PromptStarted { .. } => Some(true),
            Entry::PromptEnded { .. } => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}
