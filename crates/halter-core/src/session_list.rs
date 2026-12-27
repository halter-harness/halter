//! What a person needs to pick one of a workspace's earlier sessions: when it was last used,
//! its latest prompt, what it cost, and whether it can be opened.

use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use jiff::Timestamp;

use crate::active_path::active_path;
use crate::event::{Entry, Line};
use crate::record::{RecordError, in_use, read_lines, record_path};
use crate::resume::is_inspection;
use crate::totals::session_totals;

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
/// empty, is passed over. A session that never had a prompt is left out, since there is nothing to
/// go back to, and so is an inspection, which can't be carried on. A sessions folder that does not
/// exist holds no sessions. Any other failure to list the folder is an error.
pub fn sessions_of(sessions_dir: &Path, workspace: &Path) -> std::io::Result<SessionList> {
    let mut list = SessionList {
        sessions: Vec::new(),
        unreadable: 0,
    };
    for (session_id, folder) in started_sessions(sessions_dir)? {
        if folder != workspace {
            continue;
        }
        match summary(sessions_dir, &session_id) {
            Ok(summary) => list.sessions.extend(summary),
            Err(_) => list.unreadable += 1,
        }
    }
    list.sessions
        .sort_by_key(|session| std::cmp::Reverse(session.last_used));
    Ok(list)
}

/// A session that had a prompt, by what its record says and not by who has it open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    /// The session's id.
    pub session_id: String,
    /// The folder it works in, with its links followed.
    pub workspace: PathBuf,
    /// The latest prompt of the conversation the session is on.
    pub prompt: String,
    /// When its last line was written.
    pub last_used: Timestamp,
}

/// Finds the sessions in `sessions_dir` that had a prompt, the one used last first: those of
/// `workspace`, a path with its links followed, or of every workspace when there is none.
///
/// It takes no session's lock, not even for a moment, so one of them can be opened meanwhile. A
/// record that can't be read is left out. Otherwise it is as `sessions_of`.
pub fn conversations(
    sessions_dir: &Path,
    workspace: Option<&Path>,
) -> std::io::Result<Vec<Conversation>> {
    let mut found = Vec::new();
    for (session_id, folder) in started_sessions(sessions_dir)? {
        if workspace.is_some_and(|workspace| workspace != folder) {
            continue;
        }
        let lines = read_lines(sessions_dir, &session_id).unwrap_or_default();
        if is_inspection(&lines) {
            continue;
        }
        if let (Some(prompt), Some(last)) = (last_prompt(&lines), lines.last()) {
            found.push(Conversation {
                session_id,
                workspace: folder,
                prompt,
                last_used: last.ts,
            });
        }
    }
    found.sort_by_key(|conversation| std::cmp::Reverse(conversation.last_used));
    Ok(found)
}

/// The id of each session in `sessions_dir` whose first line can be read, with its workspace.
fn started_sessions(sessions_dir: &Path) -> std::io::Result<Vec<(String, PathBuf)>> {
    let mut started = Vec::new();
    let folders = match std::fs::read_dir(sessions_dir) {
        Ok(folders) => folders,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(started),
        Err(error) => return Err(error),
    };
    for folder in folders {
        let name = folder?.file_name();
        let Some(session_id) = name.to_str() else {
            continue;
        };
        if let Ok(record) = record_path(sessions_dir, session_id)
            && let Some(workspace) = workspace_of(&record)
        {
            started.push((session_id.to_owned(), workspace));
        }
    }
    Ok(started)
}

/// The workspace that the record at `path` says its session worked in, or none when its first
/// line can't be read. Only that line is read, whatever its format's version, so a folder full
/// of other workspaces' long records is quick to go through.
pub(crate) fn workspace_of(path: &Path) -> Option<PathBuf> {
    let mut first_line = String::new();
    let file = File::open(path).ok()?;
    BufReader::new(file).read_line(&mut first_line).ok()?;
    let line: serde_json::Value = serde_json::from_str(&first_line).ok()?;
    line["workspace"].as_str().map(PathBuf::from)
}

/// The session's summary, or none when it never had a prompt or was an inspection.
fn summary(sessions_dir: &Path, session_id: &str) -> Result<Option<SessionSummary>, RecordError> {
    let lines = read_lines(sessions_dir, session_id)?;
    if is_inspection(&lines) {
        return Ok(None);
    }
    let (Some(prompt), Some(last)) = (last_prompt(&lines), lines.last()) else {
        return Ok(None);
    };
    let prompts = lines
        .iter()
        .filter(|line| matches!(line.entry, Entry::PromptStarted { .. }))
        .count();
    let standing = if in_use(sessions_dir, session_id)? {
        Standing::InUse
    } else if cut_off(&lines) {
        Standing::CutOff
    } else {
        Standing::Ended
    };
    Ok(Some(SessionSummary {
        session_id: session_id.to_owned(),
        last_used: last.ts,
        prompt,
        prompts,
        cost_usd: session_totals(&lines).cost_usd,
        standing,
    }))
}

/// The last prompt of the conversation in `lines`, a session's whole record. A session without
/// one is not in the list.
pub fn last_prompt(lines: &[Line]) -> Option<String> {
    active_path(lines)
        .into_iter()
        .rev()
        .find_map(|line| match &line.entry {
            Entry::PromptStarted { text, .. } => Some(text.clone()),
            _ => None,
        })
}

/// Whether the last prompt of the conversation in `lines`, a session's whole record, has no end
/// yet. When no process has the session open, the prompt was cut off.
pub fn cut_off(lines: &[Line]) -> bool {
    active_path(lines)
        .iter()
        .rev()
        .find_map(|line| match line.entry {
            Entry::PromptStarted { .. } => Some(true),
            Entry::PromptEnded { .. } => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}
