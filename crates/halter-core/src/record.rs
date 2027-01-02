//! The session record: one append-only file of JSON lines per session, held by one process at a time.
//!
//! A session lives in its own folder, `<sessions folder>/<session id>/`, which holds `record.jsonl`
//! and an empty `lock` file. Lines are written once and never changed.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
// Halter runs on Linux and macOS, so the folders and files can be made private to their owner.
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use jiff::Timestamp;

use crate::event::{
    Entry, FIRST_VERSION_WITH_CHECKPOINTS, Line, OLDEST_SCHEMA_VERSION, SCHEMA_VERSION,
};
use crate::manifest::Manifest;
use crate::receipt::RewindKind;
use crate::skills::{SKILLS_FOLDER, waiting_copy};
use crate::unknown_key::first_unknown_key;

pub(crate) const RECORD_FILE: &str = "record.jsonl";
const LOCK_FILE: &str = "lock";
const NO_LINE_0: &str = "the record has no complete line 0";

// A record holds whatever the tools printed, which can include secrets, so only its owner may
// read it or list its folder.
const PRIVATE_FOLDER: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;

/// An open session record, the only one for its session across every process.
///
/// It holds the session's lock until it is dropped. The operating system drops the lock when the
/// process dies, so a crash never leaves a session locked.
#[derive(Debug)]
pub struct Record {
    file: File,
    path: PathBuf,
    next_seq: u64,
    // The format line 0 names. Every line of the file keeps to it.
    schema_version: u32,
    // Set while a line is being written and left set if the write fails, because the file may
    // then end in half a line, and a line written after it would land in the middle.
    stopped: bool,
    // Kept only to hold the lock until the record is dropped.
    _lock: SessionLock,
}

/// The lock on a session's folder, given up when this is dropped.
///
/// A process that starts a command forks first, and until the command starts, the copy of the
/// process holds a copy of every open file, this one too. Closing this file alone would leave
/// the lock with that copy for a moment, so dropping this unlocks the file first, which frees it
/// for every copy.
#[derive(Debug)]
pub struct SessionLock(File);

impl Drop for SessionLock {
    fn drop(&mut self) {
        // An unlock that fails leaves the lock to be freed when the file closes, just after this,
        // or when the last copy of it closes. Nothing more can be done in a drop.
        let _ = self.0.unlock();
    }
}

/// A record opened again, with the lines already in it.
#[derive(Debug)]
pub struct Reopened {
    /// The record, ready for the next line.
    pub record: Record,
    /// Every complete line, from line 0 on.
    pub lines: Vec<Line>,
    /// How many bytes of a half-written last write were cut off, or 0.
    pub bytes_cut: u64,
}

/// Why a record could not be created, opened or written.
#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    /// The session id could be read as a path, so it is not used as a folder name.
    #[error("session id {0:?} may hold only lowercase letters, digits, '-' and '_'")]
    BadSessionId(String),
    /// A session with this id already has a folder.
    #[error("a session already exists at {}", .folder.display())]
    AlreadyExists {
        /// The session's folder.
        folder: PathBuf,
    },
    /// No session with this id has a folder.
    #[error("no session at {}", .folder.display())]
    NotFound {
        /// The folder that was looked for.
        folder: PathBuf,
    },
    /// A reader found the session's folder but no complete line 0. The session may be starting
    /// right now, or it stopped before it wrote one.
    #[error("the session at {} has no complete line 0 yet", .folder.display())]
    NotStarted {
        /// The session's folder.
        folder: PathBuf,
    },
    /// Another process holds the session.
    #[error("the session at {} is in use by another process", .folder.display())]
    InUse {
        /// The session's folder.
        folder: PathBuf,
    },
    /// The operating system refused a file operation.
    #[error("cannot {action} {}: {error}", .path.display())]
    Io {
        /// What was being done, such as "create".
        action: &'static str,
        /// The file or folder it was done to.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
    /// A line was refused before it was written, so the file is unchanged.
    #[error("line {seq} of {} was not written: {problem}", .path.display())]
    Unwritable {
        /// The record file.
        path: PathBuf,
        /// The position the line would have had.
        seq: u64,
        /// Why it was refused.
        problem: &'static str,
    },
    /// An earlier write failed, so the session has to stop and be resumed.
    #[error("an earlier write to {} failed, so nothing more is written", .path.display())]
    Stopped {
        /// The record file.
        path: PathBuf,
    },
    /// A complete line is not a valid record line, or the lines do not fit together.
    #[error("{} is damaged at line {line}: {problem}", .path.display())]
    Damaged {
        /// The record file.
        path: PathBuf,
        /// The position of the bad line, counted from 0.
        line: u64,
        /// What is wrong with it.
        problem: String,
    },
    /// A line holds a field this build does not know, perhaps written by a newer build of the
    /// same format.
    #[error("line {line} of {} holds the field {field:?}, which this build does not know", .path.display())]
    UnknownField {
        /// The record file.
        path: PathBuf,
        /// The position of the line, counted from 0.
        line: u64,
        /// The field's path in the line, such as `blocks[0].extra`.
        field: String,
    },
    /// The record was written in a format this build does not read. A newer one may hold lines
    /// this build would misread.
    #[error("{} uses record format {found}, and this build reads formats {OLDEST_SCHEMA_VERSION} to {SCHEMA_VERSION}", .path.display())]
    OtherFormat {
        /// The record file.
        path: PathBuf,
        /// The format version in line 0.
        found: u64,
    },
}

impl Record {
    /// Creates a new session's folder, takes its lock and writes the manifest as line 0.
    ///
    /// Returns the record and its line 0. When this returns, line 0 and the names of every
    /// folder and file it created are on disk. A manifest that cannot be written is refused
    /// before anything is created. A kill part way leaves a folder with no complete line 0,
    /// which `open` reports as damaged.
    ///
    /// When the manifest names skills, their copy is moved into the folder before line 0 is
    /// written, from where `copy_skills` left it at `waiting_copy`. With no copy there it fails.
    pub fn create(
        sessions_dir: &Path,
        ts: Timestamp,
        manifest: Manifest,
    ) -> Result<(Record, Line), RecordError> {
        let folder = session_folder(sessions_dir, &manifest.session_id)?;
        let path = folder.join(RECORD_FILE);
        let refuse = |problem| RecordError::Unwritable {
            path: path.clone(),
            seq: 0,
            problem,
        };
        if manifest.schema_version != SCHEMA_VERSION {
            return Err(refuse("line 0 must name this build's record format"));
        }
        let waiting_skills = waiting_copy(sessions_dir, &manifest.session_id);
        let line = Line {
            seq: 0,
            parent: None,
            ts: to_millisecond(ts),
            entry: Entry::SessionStarted(Box::new(manifest)),
        };
        let bytes = encode_line(&line).map_err(refuse)?;
        let has_skills = matches!(&line.entry, Entry::SessionStarted(manifest)
            if manifest.extensions.as_ref().is_some_and(|extensions| !extensions.skills.is_empty()));

        create_sessions_dir(sessions_dir)?;
        let new_folder = DirBuilder::new().mode(PRIVATE_FOLDER).create(&folder);
        new_folder.map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => RecordError::AlreadyExists {
                folder: folder.clone(),
            },
            _ => io_error("create", &folder)(error),
        })?;
        let lock = take_lock(&folder)?;
        if has_skills {
            // Before line 0, so no record names skills that the session does not have.
            let copy = folder.join(SKILLS_FOLDER);
            fs::rename(waiting_skills, &copy).map_err(io_error("move the skills to", &copy))?;
        }
        let file = OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(PRIVATE_FILE)
            .open(&path)
            .map_err(io_error("create", &path))?;
        let mut record = Record {
            file,
            path,
            next_seq: 0,
            schema_version: SCHEMA_VERSION,
            stopped: false,
            _lock: lock,
        };
        record.write_bytes(&bytes)?;
        // A new file's name is on disk only once the folder that holds it is flushed, and the
        // same goes for the new session folder inside the sessions folder.
        sync_folder(&folder)?;
        sync_folder(sessions_dir)?;
        Ok((record, line))
    }

    /// Opens an existing session's record, takes its lock and reads every line.
    ///
    /// Bytes after the last newline, and a last line that is not JSON at all, are what a write
    /// cut short leaves behind. They are cut off the file and counted in `bytes_cut`. Any other
    /// bad line, a field this build does not know, or a record in another format means the
    /// record is not opened.
    pub fn open(sessions_dir: &Path, session_id: &str) -> Result<Reopened, RecordError> {
        let folder = session_folder(sessions_dir, session_id)?;
        if !folder.is_dir() {
            return Err(RecordError::NotFound { folder });
        }
        let lock = take_lock(&folder)?;
        let path = folder.join(RECORD_FILE);
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .open(&path)
            .map_err(|error| match error.kind() {
                // A kill after the folder was made but before the file was can leave this.
                io::ErrorKind::NotFound => RecordError::Damaged {
                    path: path.clone(),
                    line: 0,
                    problem: NO_LINE_0.to_owned(),
                },
                _ => io_error("open", &path)(error),
            })?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(io_error("read", &path))?;

        check_format_version(&bytes, &path)?;
        let (lines, good_len) = parse_lines(&bytes, &path)?;
        let manifest = check_session_id(&lines, session_id, &path)?;
        let schema_version = manifest.schema_version;
        let bytes_cut = (bytes.len() - good_len) as u64;
        if bytes_cut > 0 {
            file.set_len(good_len as u64)
                .map_err(io_error("cut the last line of", &path))?;
            file.sync_all().map_err(io_error("flush", &path))?;
        }
        let next_seq = lines.len() as u64;
        let record = Record {
            file,
            path,
            next_seq,
            schema_version,
            stopped: false,
            _lock: lock,
        };
        Ok(Reopened {
            record,
            lines,
            bytes_cut,
        })
    }

    /// The session's folder, which holds the record.
    pub(crate) fn folder(&self) -> &Path {
        self.path
            .parent()
            .expect("the record file is always inside its session's folder")
    }

    /// The folder that holds every session's folder.
    pub(crate) fn sessions_dir(&self) -> &Path {
        self.folder()
            .parent()
            .expect("a session's folder is always inside the sessions folder")
    }

    /// Writes one line and flushes it to disk, then returns it as written.
    ///
    /// The line gets the next `seq`, and `ts` cut to the millisecond. Its `parent` is the
    /// previous line, or the target of a rewind that took the conversation back, so that what is
    /// written next carries on from there. When this returns, the line is on disk.
    ///
    /// These are refused and nothing is written: a `session_started` line, a line that would not
    /// read back the same, such as one holding a cost that is not a number, a rewind to a line
    /// that is not in the record, and, in a session an older build started, a line that holds
    /// anything the session's record format has no place for. After a failed write every later
    /// append is refused: the file may end in half a line, which the next `open` cuts off.
    pub fn append(&mut self, ts: Timestamp, entry: Entry) -> Result<Line, RecordError> {
        if matches!(entry, Entry::SessionStarted(_)) {
            return Err(self.unwritable("session_started is written only as line 0"));
        }
        if self.schema_version < oldest_version_with(&entry) {
            return Err(self.unwritable("the session's record format has no place for it"));
        }
        if rewind_target(&entry).is_some_and(|target| target >= self.next_seq) {
            return Err(self.unwritable("the line it rewinds to is not in the record"));
        }
        let parent = named_parent(&entry).or(self.next_seq.checked_sub(1));
        self.write_line(ts, parent, entry)
    }

    fn write_line(
        &mut self,
        ts: Timestamp,
        parent: Option<u64>,
        entry: Entry,
    ) -> Result<Line, RecordError> {
        if self.stopped {
            return Err(RecordError::Stopped {
                path: self.path.clone(),
            });
        }
        let line = Line {
            seq: self.next_seq,
            parent,
            ts: to_millisecond(ts),
            entry,
        };
        let bytes = encode_line(&line).map_err(|problem| self.unwritable(problem))?;
        self.write_bytes(&bytes)?;
        Ok(line)
    }

    /// Writes one encoded line and flushes it, or stops the record if either fails.
    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), RecordError> {
        #[cfg(feature = "crash-points")]
        crate::crash_point::before_line(self.next_seq);
        self.stopped = true;
        // The line is passed in one buffer, so a crash can cut off only the end of this line.
        self.file
            .write_all(bytes)
            .map_err(io_error("write", &self.path))?;
        self.file
            .sync_data()
            .map_err(io_error("flush", &self.path))?;
        self.stopped = false;
        #[cfg(feature = "crash-points")]
        crate::crash_point::after_line(self.next_seq);
        self.next_seq += 1;
        Ok(())
    }

    fn unwritable(&self, problem: &'static str) -> RecordError {
        RecordError::Unwritable {
            path: self.path.clone(),
            seq: self.next_seq,
            problem,
        }
    }
}

/// Reads a session's lines without opening it for writing, for a tool that only looks.
///
/// It takes no lock, so it works while the session runs, and it changes nothing on disk. Bytes
/// after the last newline, and a last line that is not JSON at all, are passed over as a write
/// in progress or cut short. A session that is still writing line 0 has a folder and no complete
/// line, which is `NotStarted` rather than damage. Any other bad line, a field this build does
/// not know, or a record in another format is an error, as for `Record::open`.
pub fn read_lines(sessions_dir: &Path, session_id: &str) -> Result<Vec<Line>, RecordError> {
    let folder = session_folder(sessions_dir, session_id)?;
    if !folder.is_dir() {
        return Err(RecordError::NotFound { folder });
    }
    let path = folder.join(RECORD_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) if bytes.contains(&b'\n') => bytes,
        // A new session makes its folder, then its file, then writes line 0.
        Ok(_) => return Err(RecordError::NotStarted { folder }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(RecordError::NotStarted { folder });
        }
        Err(error) => return Err(io_error("read", &path)(error)),
    };
    let lines = lines_in(&bytes, &path)?;
    check_session_id(&lines, session_id, &path)?;
    Ok(lines)
}

/// Reads the lines of a record that lies in a file by itself, such as a copy of one.
///
/// It takes and refuses the lines that `read_lines` does. A file with no complete line is damaged.
pub fn read_file(path: &Path) -> Result<Vec<Line>, RecordError> {
    let bytes = std::fs::read(path).map_err(io_error("read", path))?;
    lines_in(&bytes, path)
}

/// The lines of the record in `bytes`, which are those of the file at `path`.
fn lines_in(bytes: &[u8], path: &Path) -> Result<Vec<Line>, RecordError> {
    check_format_version(bytes, path)?;
    Ok(parse_lines(bytes, path)?.0)
}

/// Where the session's record is, whether or not there is one.
pub(crate) fn record_path(sessions_dir: &Path, session_id: &str) -> Result<PathBuf, RecordError> {
    Ok(session_folder(sessions_dir, session_id)?.join(RECORD_FILE))
}

/// Whether another process has the session open now. Fails when there is no such session, or its
/// lock can't be tried.
///
/// The answer comes from taking the session's lock and giving it back at once, so a process that
/// opens the session at that very moment is told that it is in use.
pub fn in_use(sessions_dir: &Path, session_id: &str) -> Result<bool, RecordError> {
    match lock_session(sessions_dir, session_id) {
        Ok(_) => Ok(false),
        Err(RecordError::InUse { .. }) => Ok(true),
        Err(error) => Err(error),
    }
}

/// Takes the session's lock, so no process opens the session until it is dropped. Fails when
/// there is no such session, when another process has it open, or when it can't be locked.
pub fn lock_session(sessions_dir: &Path, session_id: &str) -> Result<SessionLock, RecordError> {
    take_lock(&session_folder(sessions_dir, session_id)?)
}

/// The line a rewind goes back to, or none for any other entry.
fn rewind_target(entry: &Entry) -> Option<u64> {
    if let Entry::RewindStarted { target, .. } | Entry::Rewound { target, .. } = entry {
        Some(*target)
    } else {
        None
    }
}

/// The line `entry` follows when that is not the line just before it.
fn named_parent(entry: &Entry) -> Option<u64> {
    if let Entry::Rewound {
        target,
        kind: RewindKind::FilesAndConversation | RewindKind::Conversation,
        ..
    } = entry
    {
        Some(*target)
    } else {
        None
    }
}

/// The oldest record format that has a place for everything `entry` holds.
fn oldest_version_with(entry: &Entry) -> u32 {
    let needs_the_checkpoint_format = match entry {
        Entry::SessionStarted(manifest) => manifest.checkpoints.is_some(),
        Entry::ToolCallStarted {
            workspace_before, ..
        }
        | Entry::CheckStarted {
            workspace_before, ..
        }
        | Entry::JobStarted {
            workspace_before, ..
        }
        | Entry::HelperStarted {
            workspace_before, ..
        } => workspace_before.is_some(),
        Entry::ToolCallFinished {
            workspace_after,
            closed_late,
            ..
        } => workspace_after.is_some() || *closed_late,
        Entry::CheckFinished {
            workspace_after, ..
        }
        | Entry::JobEnded {
            workspace_after, ..
        }
        | Entry::Inspected {
            workspace_after, ..
        } => workspace_after.is_some(),
        Entry::SessionResumed { checkpoints, .. } => checkpoints.is_some(),
        // An older build would go on with the model of line 0.
        Entry::SessionChanged(change) => change.profile.is_some(),
        Entry::CheckpointFailed { .. } | Entry::RewindStarted { .. } | Entry::Rewound { .. } => {
            true
        }
        Entry::PromptStarted { .. }
        | Entry::UserMessage { .. }
        | Entry::GuardMessage { .. }
        | Entry::TurnStarted { .. }
        | Entry::ModelCallFailed { .. }
        | Entry::ModelCallStopped { .. }
        | Entry::AssistantMessage { .. }
        | Entry::ApprovalRequested { .. }
        | Entry::ApprovalReviewed { .. }
        | Entry::ApprovalDecided { .. }
        | Entry::HookFinished { .. }
        | Entry::GitChecked { .. }
        | Entry::ContextCleared { .. }
        | Entry::PicturesCleared { .. }
        | Entry::PicturesMissing { .. }
        | Entry::NotesWritten { .. }
        | Entry::PartTitled { .. }
        | Entry::Compacted { .. }
        | Entry::HelperEnded { .. }
        | Entry::PromptEnded { .. } => false,
    };
    if needs_the_checkpoint_format {
        FIRST_VERSION_WITH_CHECKPOINTS
    } else {
        OLDEST_SCHEMA_VERSION
    }
}

/// Turns a line into its bytes, newline included, once it is known to read back the same.
fn encode_line(line: &Line) -> Result<Vec<u8>, &'static str> {
    // Serializing fails only for a map whose keys are not strings, and the record's types
    // hold none, so that error gets the same refusal as a line that would change.
    let Ok(mut bytes) = serde_json::to_vec(line) else {
        return Err("it cannot be written as JSON");
    };
    // JSON has no NaN or infinity, so serde_json writes them as null, and a line holding one
    // would read back changed, or not at all.
    if serde_json::from_slice::<Line>(&bytes).ok().as_ref() != Some(line) {
        return Err("it would not read back the same");
    }
    bytes.push(b'\n');
    Ok(bytes)
}

/// The folder of a session, once its id is known to be a plain name.
fn session_folder(sessions_dir: &Path, session_id: &str) -> Result<PathBuf, RecordError> {
    // An id such as "../x" would reach outside the sessions folder. Capitals are refused too,
    // because macOS folder names ignore case, so "A" and "a" would be the same session there.
    let is_plain = !session_id.is_empty()
        && session_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !is_plain {
        return Err(RecordError::BadSessionId(session_id.to_owned()));
    }
    Ok(sessions_dir.join(session_id))
}

/// Creates the sessions folder and any missing folder above it, private to their owner, and
/// flushes each new name.
fn create_sessions_dir(sessions_dir: &Path) -> Result<(), RecordError> {
    let missing: Vec<&Path> = sessions_dir
        .ancestors()
        .take_while(|folder| !folder.as_os_str().is_empty() && !folder.exists())
        .collect();
    DirBuilder::new()
        .recursive(true)
        .mode(PRIVATE_FOLDER)
        .create(sessions_dir)
        .map_err(io_error("create", sessions_dir))?;
    for folder in missing {
        // A relative path's top folder has an empty parent, which means the current folder.
        let parent = folder
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        sync_folder(parent.unwrap_or(Path::new(".")))?;
    }
    Ok(())
}

/// Takes the session's lock, or reports that another process holds it.
fn take_lock(folder: &Path) -> Result<SessionLock, RecordError> {
    let path = folder.join(LOCK_FILE);
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(PRIVATE_FILE)
        .open(&path)
        .map_err(io_error("open", &path))?;
    match lock.try_lock() {
        Ok(()) => Ok(SessionLock(lock)),
        Err(TryLockError::WouldBlock) => Err(RecordError::InUse {
            folder: folder.to_owned(),
        }),
        Err(TryLockError::Error(error)) => Err(io_error("lock", &path)(error)),
    }
}

/// Refuses a record whose line 0 names a format this build does not read, before any line is
/// read by this build's rules.
fn check_format_version(bytes: &[u8], path: &Path) -> Result<(), RecordError> {
    let first_line = bytes
        .split(|&byte| byte == b'\n')
        .next()
        .unwrap_or_default();
    // A line 0 that does not parse is left to `parse_lines`, which reports it.
    let Ok(first) = serde_json::from_slice::<serde_json::Value>(first_line) else {
        return Ok(());
    };
    let readable = u64::from(OLDEST_SCHEMA_VERSION)..=u64::from(SCHEMA_VERSION);
    match first["schema_version"].as_u64() {
        Some(found) if !readable.contains(&found) => Err(RecordError::OtherFormat {
            path: path.to_owned(),
            found,
        }),
        _ => Ok(()),
    }
}

/// Reads every line that ends in a newline, and returns them with the length they fill.
///
/// A write puts its newline last, so bytes after the last newline are a line cut short. A crash
/// can also leave the end of the last write on disk without its start, so a last line that is
/// not JSON at all is cut short too. A line that is JSON but not a record line, or that holds a
/// field this build does not know, was written whole, and the record is refused.
fn parse_lines(bytes: &[u8], path: &Path) -> Result<(Vec<Line>, usize), RecordError> {
    let damaged = |line: usize, problem: String| RecordError::Damaged {
        path: path.to_owned(),
        line: line as u64,
        problem,
    };
    let mut lines = Vec::new();
    let mut good_len = 0;
    while let Some(newline) = bytes[good_len..].iter().position(|&byte| byte == b'\n') {
        let text = &bytes[good_len..good_len + newline];
        let is_last = !bytes[good_len + newline + 1..].contains(&b'\n');
        let line: Line = match serde_json::from_slice(text) {
            Ok(line) => line,
            Err(error) if is_last && is_garbled(&error) => break,
            Err(error) => return Err(damaged(lines.len(), parse_problem(&error))),
        };
        if let Some(problem) = misplaced(&line, lines.len() as u64) {
            return Err(damaged(lines.len(), problem));
        }
        // A field this build does not know would be lost from the history a resume rebuilds,
        // so the record is refused instead.
        if let Some(field) = unknown_field(text, &line) {
            return Err(RecordError::UnknownField {
                path: path.to_owned(),
                line: lines.len() as u64,
                field,
            });
        }
        lines.push(line);
        good_len += newline + 1;
    }
    if lines.is_empty() {
        return Err(damaged(0, NO_LINE_0.to_owned()));
    }
    Ok((lines, good_len))
}

/// The path of the first field in a line's text that this build's types have no place for.
fn unknown_field(text: &[u8], line: &Line) -> Option<String> {
    // Both conversions succeed for a line that has just parsed: its text is JSON, and the
    // record's types hold no map with keys that are not strings.
    let (Ok(given), Ok(known)) = (
        serde_json::from_slice::<serde_json::Value>(text),
        serde_json::to_value(line),
    ) else {
        return None;
    };
    first_unknown_key(&given, &known)
}

/// Whether a line failed to parse because it is not JSON at all, as a torn write leaves it.
fn is_garbled(error: &serde_json::Error) -> bool {
    match error.classify() {
        serde_json::error::Category::Syntax | serde_json::error::Category::Eof => true,
        serde_json::error::Category::Data | serde_json::error::Category::Io => false,
    }
}

/// Says what is wrong with where a line stands, if anything.
fn misplaced(line: &Line, position: u64) -> Option<String> {
    let is_start = matches!(line.entry, Entry::SessionStarted(_));
    if line.seq != position {
        Some(format!("its seq is {}", line.seq))
    } else if is_start != (position == 0) {
        Some("session_started must be line 0, and only line 0".to_owned())
    } else if line
        .parent
        .map_or(position != 0, |parent| parent >= position)
    {
        Some("its parent is not an earlier line".to_owned())
    } else {
        None
    }
}

/// Describes why a line does not parse, without quoting the line, which may hold a secret
/// that a command printed.
fn parse_problem(error: &serde_json::Error) -> String {
    format!(
        "not a valid record line ({:?} error at column {})",
        error.classify(),
        error.column()
    )
}

/// The manifest in line 0, once it names the same session as the record's folder does.
fn check_session_id<'a>(
    lines: &'a [Line],
    session_id: &str,
    path: &Path,
) -> Result<&'a Manifest, RecordError> {
    match lines.first().map(|line| &line.entry) {
        Some(Entry::SessionStarted(manifest)) if manifest.session_id == session_id => Ok(manifest),
        _ => Err(RecordError::Damaged {
            path: path.to_owned(),
            line: 0,
            problem: "it names a different session than its folder".to_owned(),
        }),
    }
}

/// Flushes a folder, so the names of the files in it are on disk.
fn sync_folder(folder: &Path) -> Result<(), RecordError> {
    File::open(folder)
        .and_then(|handle| handle.sync_all())
        .map_err(io_error("flush", folder))
}

/// Cuts a time to whole milliseconds, which is all a record line keeps.
fn to_millisecond(ts: Timestamp) -> Timestamp {
    // Cutting moves the time toward 1970, so it stays inside jiff's range.
    Timestamp::from_millisecond(ts.as_millisecond())
        .expect("a valid time cut to the millisecond is still a valid time")
}

/// Builds the error for a failed file operation.
fn io_error(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> RecordError {
    let path = path.to_owned();
    move |error| RecordError::Io {
        action,
        path,
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_dropped_lock_is_free_even_while_a_copy_of_its_file_is_open() {
        let folder = std::env::temp_dir().join(format!("halter-lock-{}", std::process::id()));
        // Left over only if an earlier run of this test was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let lock = take_lock(&folder).unwrap();
        // A copy of the same open file, as a forked process holds until its command starts.
        let copy = lock.0.try_clone().unwrap();

        drop(lock);
        let again = take_lock(&folder);

        drop(copy);
        fs::remove_dir_all(&folder).unwrap();
        assert!(again.is_ok(), "{again:?}");
    }

    // A record's own file is opened for appending, so to make a write fail this builds a record
    // around a file opened only for reading. Every write to it fails at once.
    #[test]
    fn after_a_failed_write_nothing_more_is_written() {
        let folder = std::env::temp_dir().join(format!("halter-stopped-{}", std::process::id()));
        // Left over only if an earlier run of this test was killed; a missing folder is fine.
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join(RECORD_FILE);
        fs::write(&path, b"").unwrap();
        let mut record = Record {
            file: File::open(&path).unwrap(),
            path: path.clone(),
            next_seq: 5,
            schema_version: SCHEMA_VERSION,
            stopped: false,
            _lock: take_lock(&folder).unwrap(),
        };
        let entry = || Entry::PromptStarted {
            prompt: 1,
            text: "made-up".to_owned(),
            attached: Vec::new(),
            pasted: Vec::new(),
        };

        let first = record.append(Timestamp::UNIX_EPOCH, entry()).unwrap_err();
        assert!(
            matches!(
                first,
                RecordError::Io {
                    action: "write",
                    ..
                }
            ),
            "got {first}"
        );
        let second = record.append(Timestamp::UNIX_EPOCH, entry()).unwrap_err();
        assert!(
            matches!(second, RecordError::Stopped { .. }),
            "got {second}"
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_dir_all(&folder).unwrap();
    }
}
