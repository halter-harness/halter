//! Takes a snapshot of the workspace into the store.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Stdio;

use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::index_file::IndexFile;
use crate::checkpoint_store::index_update::{drop_paths, next_batch, store_files};
use crate::checkpoint_store::listing::list_workspace;
use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::repository_state::repository_state;
use crate::checkpoint_store::snapshot_note::{FileModes, LeftOut, SnapshotNote};
use crate::checkpoint_store::sorting::{Coverage, sort_paths};
use crate::checkpoint_store::store_folder::{
    PROGRAM_REFERENCES, SESSION_REFERENCES, remove_leftovers, write_whole,
};
use crate::checkpoint_store::store_git::{StoreGit, output_of, why_it_failed};
use crate::checkpoint_store::tidying::{cannot_pack, remove_half_packs};
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;

/// The most paths a note names as left out.
const NAMED_LEFT_OUT: usize = 10_000;

/// The store's file with the permission bits of what it holds.
const MODES_FILE: &str = "modes.json";

/// How long an unchanged workspace gives the same snapshot. Sessions are dropped by the age of
/// their newest one, after days.
pub(crate) const REUSED_FOR: SignedDuration = SignedDuration::from_hours(24);

/// How far a long snapshot is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotProgress {
    /// How many files are stored.
    pub stored: usize,
    /// How many there are to store.
    pub files: usize,
}

/// Takes a snapshot for the session `session` and returns its id, a commit in the store. The
/// session's last snapshot is returned again when nothing changed since and it is under a day
/// old, so the age of a session's newest snapshot tells when the session last took one.
///
/// The caller holds the store's lock. When the store holds nothing yet, or many files are new or
/// changed, `progress` hears how far the snapshot is, the first time before any file is stored.
/// What cannot be stored is left out and listed in the snapshot's note, so no single file fails a
/// snapshot. Killed or failed at any point, it leaves the earlier snapshots whole, and the next
/// one starts from there.
pub fn take_snapshot(
    git: &WorkspaceGit,
    session: &str,
    coverage: &Coverage,
    now: Timestamp,
    progress: &mut dyn FnMut(SnapshotProgress),
) -> Result<String, CheckpointFailure> {
    let reference = session_reference(session)?;
    remove_leftovers(git.store_git().store())?;
    remove_half_packs(git.store_git().store()).map_err(|error| cannot_pack(&error))?;
    let mut note = update_store(git, coverage, progress)?;
    let tree = write_tree(git.store_git())?;
    let last = last_snapshot(git.store_git(), &reference)?;
    // A damaged note is found by whoever compares the two.
    let note_of_last = last.as_ref().and_then(|last| last.note().ok());
    note.changed_unknown = note_of_last.map_or_default(|last| last.not_known);
    let message = serde_json::to_string(&note).map_err(|error| failure(&error.to_string()))?;
    if let Some(last) = &last
        && last.tree == tree
        && last.message == message
        && now.duration_since(last.taken) < REUSED_FOR
    {
        return Ok(last.id.clone());
    }
    let parent = last.map(|last| last.id);
    let id = write_commit(git.store_git(), &tree, parent.as_deref(), &message, now)?;
    let named = git.store_git().command().map(|mut command| {
        command.args(["update-ref", &reference, &id]);
        command
    });
    output_of("keeping the snapshot", named)?;
    Ok(id)
}

/// Writes what the store's index holds as one tree and returns its id.
///
/// Git can say that it stored a file when the full disk kept the file out of the store. The index
/// then names contents that are not there, and no later snapshot would store them again. So the
/// index is dropped, and the next snapshot stores every file.
fn write_tree(git: &StoreGit) -> Result<String, CheckpointFailure> {
    let written = output_of(
        "writing the snapshot's files",
        git.command().map(|mut command| {
            command.arg("write-tree");
            command
        }),
    );
    let problem = match written {
        Ok(id) => return Ok(id_from(&id)),
        Err(error) => error.to_string(),
    };
    if problem.contains("invalid object") {
        fs::remove_file(git.store().join("index"))
            .map_err(|error| failure(&format!("dropping the store's index failed: {error}")))?;
    }
    Err(failure(&problem))
}

/// Brings the store's index up to date with the workspace, and returns the note of what it
/// holds then.
fn update_store(
    git: &WorkspaceGit,
    coverage: &Coverage,
    progress: &mut dyn FnMut(SnapshotProgress),
) -> Result<SnapshotNote, CheckpointFailure> {
    let store = git.store_git().store();
    let (index, kept_modes) = read_state(store)?;
    let sorted = sort_paths(
        git.workspace(),
        list_workspace(git, &index)?,
        &index,
        coverage,
    )?;
    let mut modes = kept_modes
        .unwrap_or_else(|| FileModes::from_most(sorted.store.iter().filter_map(|file| file.mode)));
    for (path, mode) in &sorted.touched {
        modes.keep(path, *mode);
    }
    for path in &sorted.drop {
        modes.forget(path);
    }
    for file in &sorted.store {
        match file.mode {
            Some(mode) => modes.keep(&file.path, mode),
            None => modes.forget(&file.path),
        }
    }
    // Written before the index. A kill between the two leaves bits for a file the index has yet
    // to take, and the next snapshot lists that file again.
    write_modes(store, &modes)?;
    drop_paths(git, &sorted.drop)?;

    let files = sorted.store.len();
    let is_long = index.files() == 0 || next_batch(&sorted.store) < files;
    let mut report = |stored: usize| {
        if is_long {
            progress(SnapshotProgress { stored, files });
        }
    };
    report(0);
    let refused = store_files(git, &sorted.store, &mut report)?;

    let mut left_out = sorted.left_out;
    left_out.extend(refused);
    let (left_out, no_room) = name_left_out(left_out);
    Ok(SnapshotNote {
        left_out,
        unnamed: no_room.len() as u64,
        not_known: NotKnown::default(),
        not_watched: 0,
        changed_unknown: NotKnown::default(),
        modes,
        repository: repository_state(git.workspace()),
        outside_rules: None,
    })
}

/// The paths a note names of those that were left out, sorted, and those it has no room for.
pub(crate) fn name_left_out(mut left_out: Vec<LeftOut>) -> (Vec<LeftOut>, Vec<LeftOut>) {
    left_out.sort();
    let no_room = left_out.split_off(left_out.len().min(NAMED_LEFT_OUT));
    (left_out, no_room)
}

/// The files `store` holds and their permission bits, which are none before a first snapshot.
///
/// When either file is damaged or the bits are gone, the store starts over as if it held
/// nothing. The next index is then right again, at the cost of reading every file once.
fn read_state(store: &Path) -> Result<(IndexFile, Option<FileModes>), CheckpointFailure> {
    let cannot = |error: io::Error| failure(&format!("reading the store failed: {error}"));
    let modes = match fs::read(store.join(MODES_FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes).ok(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(cannot(error)),
    };
    match IndexFile::read(store) {
        Ok(index) if modes.is_some() || index.files() == 0 => return Ok((index, modes)),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {}
        Err(error) => return Err(cannot(error)),
    }
    fs::remove_file(store.join("index")).map_err(cannot)?;
    Ok((IndexFile::default(), None))
}

fn write_modes(store: &Path, modes: &FileModes) -> Result<(), CheckpointFailure> {
    let written = serde_json::to_vec(modes)
        .map_err(io::Error::from)
        .and_then(|bytes| write_whole(&store.join(MODES_FILE), &bytes));
    written.map_err(|error| failure(&format!("writing the store's file modes failed: {error}")))
}

/// The reference that keeps a session's snapshots.
///
/// Fails for an id that is not plain letters, digits, `-` and `_`: any other could name a
/// place outside the sessions' own folder.
pub(crate) fn session_reference(session: &str) -> Result<String, CheckpointFailure> {
    if !is_plain_id(session) {
        return Err(failure("the session's id cannot name its snapshots"));
    }
    Ok(format!("{SESSION_REFERENCES}/{session}"))
}

/// The reference that keeps the copy a running program makes. Fails as [`session_reference`] does.
pub(crate) fn program_reference(program: &str) -> Result<String, CheckpointFailure> {
    if !is_plain_id(program) {
        return Err(failure("the program's id cannot name its copy"));
    }
    Ok(format!("{PROGRAM_REFERENCES}/{program}"))
}

fn is_plain_id(id: &str) -> bool {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    !id.is_empty() && id.bytes().all(is_plain)
}

/// A snapshot as the store keeps it.
pub(crate) struct StoredSnapshot {
    pub(crate) id: String,
    /// The session's snapshot before it, or the group of a copy it goes on from.
    pub(crate) parent: Option<String>,
    pub(crate) tree: String,
    pub(crate) message: String,
    pub(crate) taken: Timestamp,
}

impl StoredSnapshot {
    /// What the snapshot says about itself.
    pub(crate) fn note(&self) -> Result<SnapshotNote, CheckpointFailure> {
        serde_json::from_str(&self.message).map_err(|_| has_no_note(&self.id))
    }
}

/// The failure of a snapshot whose note is damaged.
pub(crate) fn has_no_note(id: &str) -> CheckpointFailure {
    failure(&format!("the snapshot {id} has no note that can be read"))
}

/// The snapshot that `reference` names, or none when the session has none yet.
fn last_snapshot(
    git: &StoreGit,
    reference: &str,
) -> Result<Option<StoredSnapshot>, CheckpointFailure> {
    let Some(id) = last_id(git.store(), reference)? else {
        return Ok(None);
    };
    let job = "reading the last snapshot";
    let commit = output_of(
        job,
        git.command().map(|mut command| {
            command.args(["cat-file", "commit", &id]);
            command
        }),
    )?;
    let commit = String::from_utf8_lossy(&commit);
    let last = read_commit(id, &commit);
    let last = last.ok_or_else(|| failure(&format!("{job} failed: it is damaged")))?;
    Ok(Some(last))
}

/// The id of the snapshot that `reference` names in `store`, or none when it names none yet.
pub(crate) fn last_id(store: &Path, reference: &str) -> Result<Option<String>, CheckpointFailure> {
    // Every session's reference stays a file of its own, since git never packs them here.
    match fs::read(store.join(reference)) {
        Ok(bytes) => Ok(Some(id_from(&bytes))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failure(&format!(
            "reading the last snapshot failed: {error}"
        ))),
    }
}

/// Reads the text of the commit `id`, as [`write_commit`] had git write it.
pub(crate) fn read_commit(id: String, commit: &str) -> Option<StoredSnapshot> {
    let (header, message) = commit.split_once("\n\n")?;
    let field = |name: &str| header.lines().find_map(|line| line.strip_prefix(name));
    // The time comes before the zone: `Halter <> 1700000000 +0000`.
    let seconds = field("committer ")?.rsplit(' ').nth(1)?.parse().ok()?;
    Some(StoredSnapshot {
        parent: field("parent ").map(str::to_owned),
        tree: field("tree ")?.to_owned(),
        message: message.to_owned(),
        taken: Timestamp::from_second(seconds).ok()?,
        id,
    })
}

/// Writes the commit of a snapshot and returns its id.
fn write_commit(
    git: &StoreGit,
    tree: &str,
    parent: Option<&str>,
    message: &str,
    now: Timestamp,
) -> Result<String, CheckpointFailure> {
    let job = "writing the snapshot";
    let cannot = |error: io::Error| failure(&format!("{job} failed: {error}"));
    let mut command = git.command().map_err(cannot)?;
    command
        .args(["commit-tree", tree])
        .args(parent.map(|parent| ["-p", parent]).into_iter().flatten())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for who in ["AUTHOR", "COMMITTER"] {
        command
            .env(format!("GIT_{who}_NAME"), "Halter")
            .env(format!("GIT_{who}_EMAIL"), "")
            .env(
                format!("GIT_{who}_DATE"),
                format!("@{} +0000", now.as_second()),
            );
    }
    let mut child = command.spawn().map_err(cannot)?;
    // Git prints nothing before it has read the whole message.
    let sent = child
        .stdin
        .take()
        .map_or(Ok(()), |mut input| input.write_all(message.as_bytes()));
    let ended = child.wait_with_output().map_err(cannot)?;
    if !ended.status.success() {
        let why = why_it_failed(&ended);
        return Err(failure(&format!("{job} failed: {why}")));
    }
    sent.map_err(cannot)?;
    Ok(id_from(&ended.stdout))
}

/// The id git printed, or wrote to a file, on a line of its own.
fn id_from(line: &[u8]) -> String {
    String::from_utf8_lossy(line).trim_end().to_owned()
}

/// The failure that `problem` describes, in git's words or the system's.
pub(crate) fn failure(problem: &str) -> CheckpointFailure {
    // What both systems call a full disk, and a disk on which the user has no space left. The
    // last is git's own, for a full disk met while it writes the index.
    if [
        "No space left on device",
        "quota exceeded",
        "Out of diskspace",
    ]
    .iter()
    .any(|full| problem.contains(full))
    {
        return CheckpointFailure::DiskFull;
    }
    CheckpointFailure::GitFailed {
        // The record takes one line.
        problem: problem.trim().replace('\n', "; "),
    }
}

impl From<StoreError> for CheckpointFailure {
    fn from(error: StoreError) -> CheckpointFailure {
        failure(&error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_disk_is_told_apart_from_other_failures() {
        for text in [
            "error: unable to write file x: No space left on device\nfatal: a",
            "fatal: sha1 file 'index.lock' write error. Out of diskspace",
            "cannot write: Disk quota exceeded (os error 122)",
            "cannot write: Disc quota exceeded (os error 69)",
        ] {
            assert_eq!(failure(text), CheckpointFailure::DiskFull, "{text}");
        }
        assert_eq!(
            failure("error: a\nfatal: b\n"),
            CheckpointFailure::GitFailed {
                problem: "error: a; fatal: b".to_owned()
            }
        );
    }
}
