//! Saves the whole output of a long command to a file in the session folder, so the model can
//! read the part the shell tool cut from the middle.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

use nix::sys::statvfs::statvfs;

use crate::sha256::sha256_hex;
use crate::unchanged_file::read_unchanged;

/// The session folder's subfolder that holds the saved outputs.
pub const OUTPUTS_FOLDER: &str = "outputs";

/// The variable every command gets, holding the path of the session's outputs folder. The model
/// is told file names through it, so it never sees the user's home folder in a path.
pub const OUTPUTS_VARIABLE: &str = "HALTER_OUTPUTS";

// Command output can hold secrets, so only the owner can read the folder and its files.
const PRIVATE_FOLDER: u32 = 0o700;
const PRIVATE_FILE: u32 = 0o600;

/// How much output may be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimits {
    /// The most bytes one command's file holds.
    pub per_call: u64,
    /// The most bytes all of a session's files hold together.
    pub per_session: u64,
}

impl OutputLimits {
    /// 16 MiB for one command and 256 MiB for a session.
    pub const DEFAULT: OutputLimits = OutputLimits {
        per_call: 16 * 1024 * 1024,
        per_session: 256 * 1024 * 1024,
    };
}

/// A session's outputs folder, with how much of the session's limit its files already use.
///
/// A clone counts against the same limit.
#[derive(Debug, Clone)]
pub struct OutputFolder {
    folder: PathBuf,
    limits: OutputLimits,
    used: Arc<AtomicU64>,
}

impl OutputFolder {
    /// The outputs folder of the session in `session_folder`, which is created only when the
    /// first file is saved.
    ///
    /// The files already in it count against the session's limit, so a resumed session cannot
    /// save more than a new one. A folder that cannot be listed counts as full, for the same
    /// reason.
    pub fn new(session_folder: &Path, limits: OutputLimits) -> OutputFolder {
        // Commands run in the workspace, so the path they are given must not depend on the
        // folder Halter was started in. A path that cannot be made absolute is already so.
        let session_folder =
            std::path::absolute(session_folder).unwrap_or_else(|_| session_folder.to_owned());
        let folder = session_folder.join(OUTPUTS_FOLDER);
        let used = bytes_in(&folder).unwrap_or(limits.per_session);
        OutputFolder {
            folder,
            limits,
            used: Arc::new(AtomicU64::new(used)),
        }
    }

    /// The folder's path, which commands get in `HALTER_OUTPUTS`.
    pub fn path(&self) -> &Path {
        &self.folder
    }

    /// A saver for the output of the command whose `tool_call_started` line has record number
    /// `seq`.
    pub(crate) fn saver(&self, seq: u64) -> OutputSaver {
        OutputSaver {
            outputs: self.clone(),
            seq,
            keep_in_memory: 0,
            room: self.limits.per_call,
            total: 0,
            sent: 0,
            pending: Vec::new(),
            writer: None,
            failure: None,
        }
    }

    /// Saves `bytes` whole as the new file `name`, or not at all when the session's limit or the
    /// disk has no room for them. It waits for the disk.
    pub(crate) fn save_file(&self, name: &str, bytes: &[u8]) -> Result<(), NotSaved> {
        let size = bytes.len() as u64;
        if !self.disk_takes(size).map_err(NotSaved::WriteFailed)? {
            return Err(NotSaved::DiskNearlyFull);
        }
        if !self.take_room(size) {
            return Err(NotSaved::SessionLimitReached);
        }
        let saved = self.write_whole(name, bytes);
        if saved.is_err() {
            self.give_back(size);
        }
        saved.map_err(|error| NotSaved::WriteFailed(error.to_string()))
    }

    /// Makes the new file `name` with all of `bytes`, or leaves none.
    fn write_whole(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        let path = self.folder.join(name);
        let mut file = open(&self.folder, &path)?;
        let written = file.write_all(bytes);
        if written.is_err() {
            // Part of a file would read as all of it.
            let _ = fs::remove_file(&path);
        }
        written
    }

    /// Saves `bytes` as `save_file` does, unless the file `name` holds them already. A file of that
    /// name which holds something else, such as one that was cut off, is replaced once the new one is
    /// whole, so it is still there when this fails.
    pub(crate) fn save_once(&self, name: &str, bytes: &[u8]) -> Result<(), NotSaved> {
        let (path, size) = (self.folder.join(name), bytes.len() as u64);
        if read_unchanged(&path, size, &sha256_hex(bytes)).is_some() {
            return Ok(());
        }
        let failed = |error: io::Error| NotSaved::WriteFailed(error.to_string());
        let old = match fs::symlink_metadata(&path) {
            Ok(old) => old,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return self.save_file(name, bytes);
            }
            Err(error) => return Err(failed(error)),
        };
        let new_name = format!("{name}.new");
        let new = self.folder.join(&new_name);
        // One that a stopped process left here.
        if let Err(error) = fs::remove_file(&new)
            && error.kind() != io::ErrorKind::NotFound
        {
            return Err(failed(error));
        }
        self.save_file(&new_name, bytes)?;
        let (gone, moved) = match fs::rename(&new, &path) {
            Ok(()) if old.is_file() => (old.len(), Ok(())),
            Ok(()) => (0, Ok(())),
            Err(error) => {
                // The next try removes it when this one can't.
                let _ = fs::remove_file(&new);
                (size, Err(failed(error)))
            }
        };
        self.used.fetch_sub(gone, Ordering::Relaxed);
        moved
    }

    /// Counts `bytes` against the session's limit, if it has room for them.
    pub(crate) fn take_room(&self, bytes: u64) -> bool {
        let most = self.limits.per_session;
        let taken = |used: u64| used.checked_add(bytes).filter(|used| *used <= most);
        self.used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, taken)
            .is_ok()
    }

    /// Counts as many of `bytes` against the session's limit as it has room for, and returns how
    /// many those are.
    fn take_room_up_to(&self, bytes: u64) -> u64 {
        let most = self.limits.per_session;
        let taken = |used: u64| Some(used.saturating_add(bytes).min(most.max(used)));
        let before = match self
            .used
            .try_update(Ordering::Relaxed, Ordering::Relaxed, taken)
        {
            Ok(before) | Err(before) => before,
        };
        bytes.min(most.saturating_sub(before))
    }

    /// Gives back the room of `bytes` that were not saved after all, or are gone.
    pub(crate) fn give_back(&self, bytes: u64) {
        self.used.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// The most bytes that one file holds.
    pub(crate) fn most_per_file(&self) -> u64 {
        self.limits.per_call
    }

    /// Makes the new file `name`, which must not exist yet, and the folder if it is missing.
    pub(crate) fn new_file(&self, name: &str) -> io::Result<File> {
        open(&self.folder, &self.folder.join(name))
    }

    /// Whether the disk takes `bytes` more and keeps enough space for the record.
    pub(crate) fn disk_takes(&self, bytes: u64) -> Result<bool, String> {
        let free = free_space(&self.folder)?;
        Ok(bytes <= free.saturating_sub(SPACE_KEPT_FREE))
    }

    /// Whether the session's limit takes no more bytes.
    fn is_full(&self) -> bool {
        self.used.load(Ordering::Relaxed) >= self.limits.per_session
    }
}

/// The bytes the regular files directly in `folder` hold, or 0 when there is no folder yet.
fn bytes_in(folder: &Path) -> io::Result<u64> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let mut total: u64 = 0;
    for entry in entries {
        let metadata = entry?.metadata()?;
        if metadata.is_file() {
            total = total.saturating_add(metadata.len());
        }
    }
    Ok(total)
}

/// Writes one command's output to `<seq>.txt` once it is longer than the part the model is
/// shown, and holds no more than that part in memory before then.
///
/// The file is written by a thread of its own, so a slow disk never holds up reading the
/// command's output, its time limit or a cancel. Writes go to the operating system's cache with
/// no flush: the record, not this file, is the truth about the session.
#[derive(Debug)]
pub(crate) struct OutputSaver {
    outputs: OutputFolder,
    seq: u64,
    /// How many bytes the model is shown whole. An output no longer than this gets no file.
    keep_in_memory: usize,
    /// How many bytes this file may take, by the limit of one call and the space on the disk.
    room: u64,
    /// How many bytes of output came, saved or not.
    total: u64,
    /// How many bytes went to the writer. They count against the session's limit.
    sent: u64,
    /// The output so far, until it is long enough to need a file.
    pending: Vec<u8>,
    writer: Option<Writer>,
    failure: Option<NotSaved>,
}

/// The thread that writes the file, and the queue that feeds it.
#[derive(Debug)]
struct Writer {
    queue: SyncSender<Vec<u8>>,
    thread: JoinHandle<Written>,
}

/// What the writer thread did.
#[derive(Debug)]
struct Written {
    /// True once it made the file, so only a file it made is ever removed.
    created: bool,
    bytes: u64,
    error: Option<String>,
}

/// How many pieces of output, of up to 8 KiB each, wait for the writer before the disk counts as
/// too slow. 2 MiB of output in memory at most.
const QUEUE_PIECES: usize = 256;

/// Free space kept on the disk after the file, so the record's next lines still fit.
const SPACE_KEPT_FREE: u64 = 64 * 1024 * 1024;

impl OutputSaver {
    /// Sets how many bytes the model is shown whole, so a shorter output makes no file.
    pub(crate) fn shown_whole_up_to(mut self, bytes: usize) -> OutputSaver {
        self.keep_in_memory = bytes;
        self
    }

    /// Takes the next bytes of the output. It never waits for the disk.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.total += bytes.len() as u64;
        if self.failure.is_some() {
            return;
        }
        if self.writer.is_none() {
            self.pending.extend_from_slice(bytes);
            if self.pending.len() <= self.keep_in_memory {
                return;
            }
            match self.start_writer() {
                Ok(writer) => self.writer = Some(writer),
                Err(failure) => {
                    self.failure = Some(failure);
                    return;
                }
            }
            let pending = std::mem::take(&mut self.pending);
            self.send(&pending);
        } else {
            self.send(bytes);
        }
    }

    /// Hands the writer what fits in the room left.
    fn send(&mut self, bytes: &[u8]) {
        let Some(writer) = self.writer.as_ref() else {
            return;
        };
        let wanted = (bytes.len() as u64).min(self.room - self.sent);
        let taken = self.outputs.take_room_up_to(wanted);
        // It is no more than `bytes.len()`.
        let fits = &bytes[..usize::try_from(taken).unwrap_or(bytes.len())];
        if fits.is_empty() {
            return;
        }
        match writer.queue.try_send(fits.to_vec()) {
            Ok(()) => {
                self.sent += taken;
                return;
            }
            Err(TrySendError::Full(_)) => self.failure = Some(NotSaved::DiskTooSlow),
            // The writer stopped on an error, which `finish` reads from it.
            Err(TrySendError::Disconnected(_)) => {}
        }
        self.outputs.give_back(taken);
    }

    /// Starts the writer thread, once the limits and the free space leave room for a file.
    fn start_writer(&mut self) -> Result<Writer, NotSaved> {
        if self.outputs.is_full() || self.room == 0 {
            return Err(NotSaved::SessionLimitReached);
        }
        let folder = self.outputs.folder.clone();
        let free = free_space(&folder).map_err(NotSaved::WriteFailed)?;
        self.room = self.room.min(free.saturating_sub(SPACE_KEPT_FREE));
        if self.room == 0 {
            return Err(NotSaved::DiskNearlyFull);
        }
        let (queue, pieces) = sync_channel(QUEUE_PIECES);
        let path = folder.join(file_name(self.seq));
        let thread = std::thread::Builder::new()
            .name("halter-output-file".to_owned())
            .spawn(move || write_file(&folder, &path, &pieces))
            .map_err(|error| NotSaved::WriteFailed(error.to_string()))?;
        Ok(Writer { queue, thread })
    }

    /// Waits for the writer to close the file and says what was saved.
    ///
    /// The command has ended by now, so a slow disk can delay only the result, never the
    /// command's time limit.
    pub(crate) fn finish(self) -> Saved {
        let Some(writer) = self.writer else {
            return match self.failure {
                Some(failure) => Saved::Not(failure),
                None => Saved::NoNeed,
            };
        };
        // Closing the queue tells the writer the output has ended.
        drop(writer.queue);
        let written = writer.thread.join().unwrap_or(Written {
            created: false,
            bytes: 0,
            error: Some("the writer stopped part way".to_owned()),
        });
        let failure = self.failure.or(written.error.map(NotSaved::WriteFailed));
        if let Some(failure) = failure {
            // A file that failed part way would read as the whole output, so it goes. If it
            // cannot be removed, the line still tells the model not to trust it. A name that
            // was already taken is left alone: this saver did not make it.
            if written.created {
                let _ = fs::remove_file(self.outputs.folder.join(file_name(self.seq)));
            }
            self.outputs.give_back(self.sent);
            return Saved::Not(failure);
        }
        self.outputs.give_back(self.sent - written.bytes);
        Saved::File {
            name: file_name(self.seq),
            bytes: written.bytes,
            whole: written.bytes == self.total,
        }
    }
}

/// How many bytes are free for this user on the disk that holds `folder`, or its session folder
/// when it does not exist yet.
fn free_space(folder: &Path) -> Result<u64, String> {
    let existing = if folder.exists() {
        folder
    } else {
        folder.parent().unwrap_or(folder)
    };
    let stats = statvfs(existing).map_err(|error| error.to_string())?;
    Ok(widened(stats.blocks_available()).saturating_mul(widened(stats.fragment_size())))
}

/// A count of a platform's own integer type as a u64. The types differ between Linux and macOS,
/// and a u64 holds each of them.
fn widened<T: Into<u64>>(count: T) -> u64 {
    count.into()
}

/// The writer thread: makes the file and writes each piece until the queue closes.
fn write_file(folder: &Path, path: &Path, pieces: &Receiver<Vec<u8>>) -> Written {
    let mut written = Written {
        created: false,
        bytes: 0,
        error: None,
    };
    let mut file = match open(folder, path) {
        Ok(file) => file,
        Err(error) => {
            written.error = Some(error.to_string());
            return written;
        }
    };
    written.created = true;
    for piece in pieces {
        if let Err(error) = file.write_all(&piece) {
            written.error = Some(error.to_string());
            return written;
        }
        written.bytes += piece.len() as u64;
    }
    written
}

/// Creates the folder if needed and the file, which must not exist yet.
fn open(folder: &Path, path: &Path) -> io::Result<File> {
    match DirBuilder::new().mode(PRIVATE_FOLDER).create(folder) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    // A new file only: an existing name, or a link a command left there, is not written
    // through.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_FILE)
        .open(path)
}

/// The file name for the command whose `tool_call_started` line has record number `seq`. A
/// call id comes from the model, so it never goes into a path.
pub(crate) fn file_name(seq: u64) -> String {
    format!("{seq}.txt")
}

/// Why a long output was not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotSaved {
    /// The session's files already hold its limit.
    SessionLimitReached,
    /// The disk has too little free space left to save output and still write the record.
    DiskNearlyFull,
    /// The disk could not keep up with the output.
    DiskTooSlow,
    /// The folder or the file could not be made or written, for this reason.
    WriteFailed(String),
}

impl NotSaved {
    /// The reason, as the model reads it.
    pub(crate) fn reason(&self) -> &str {
        match self {
            NotSaved::SessionLimitReached => "the session's limit for saved output is reached",
            NotSaved::DiskNearlyFull => "the disk is nearly full",
            NotSaved::DiskTooSlow => "the disk could not keep up with the output",
            NotSaved::WriteFailed(reason) => reason,
        }
    }
}

/// What a saver kept on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Saved {
    /// The output was short enough to be shown whole, so no file was made.
    NoNeed,
    /// The file and how many bytes it holds.
    File {
        /// The file's name in the outputs folder.
        name: String,
        /// How many bytes were written to it.
        bytes: u64,
        /// False when a limit stopped the writing before the output ended.
        whole: bool,
    },
    /// The output was long but no file holds it.
    Not(NotSaved),
}

#[cfg(test)]
mod tests {
    use super::*;

    // Commands run in the workspace, so a relative path would point them at the wrong place.
    #[test]
    fn a_relative_session_folder_gives_commands_an_absolute_path() {
        let folder = OutputFolder::new(Path::new("sessions/example"), OutputLimits::DEFAULT);

        assert!(folder.path().is_absolute(), "{}", folder.path().display());
        assert!(folder.path().ends_with("sessions/example/outputs"));
    }

    /// A session folder of its own for the test `name`, where 10 bytes can be saved.
    fn small_session(name: &str) -> (PathBuf, OutputFolder) {
        let session = std::env::temp_dir().join(format!("halter-{name}-{}", std::process::id()));
        fs::create_dir_all(&session).unwrap();
        let limits = OutputLimits {
            per_call: 8,
            per_session: 10,
        };
        let folder = OutputFolder::new(&session, limits);
        (session, folder)
    }

    #[test]
    fn what_a_running_command_saves_is_no_room_for_a_job() {
        let (session, folder) = small_session("shared-room");
        let mut first = folder.saver(1);
        first.push(b"12345678 is all that one call may save");

        assert!(!folder.take_room(3));
        assert!(folder.take_room(1));
        let first = first.finish();
        let mut second = folder.saver(2);
        second.push(b"ab");
        let second = second.finish();
        fs::remove_dir_all(session).unwrap();

        assert_eq!(
            first,
            Saved::File {
                name: "1.txt".to_owned(),
                bytes: 8,
                whole: false
            }
        );
        assert_eq!(
            second,
            Saved::File {
                name: "2.txt".to_owned(),
                bytes: 1,
                whole: false
            }
        );
        assert!(folder.is_full());
    }

    #[test]
    fn output_that_was_not_saved_gives_its_room_back() {
        let (session, folder) = small_session("room-back");
        fs::create_dir(session.join("outputs")).unwrap();
        fs::write(session.join("outputs/1.txt"), "").unwrap();
        let mut saver = folder.saver(1);
        saver.push(b"1234");
        assert!(matches!(saver.finish(), Saved::Not(_)));
        assert!(folder.save_file("1.txt", b"1234").is_err());
        let all_is_free = folder.take_room(10);
        fs::remove_dir_all(session).unwrap();

        assert!(all_is_free);
    }
}
