//! Saves the whole output of a long command to a file in the session folder, so the model can
//! read the part the shell tool cut from the middle.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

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
#[derive(Debug)]
pub struct OutputFolder {
    folder: PathBuf,
    limits: OutputLimits,
    used: u64,
}

impl OutputFolder {
    /// The outputs folder of the session in `session_folder`, which is created only when the
    /// first file is saved.
    ///
    /// The files already in it count against the session's limit, so a resumed session cannot
    /// save more than a new one. A folder that cannot be listed counts as full, for the same
    /// reason.
    pub fn new(session_folder: &Path, limits: OutputLimits) -> OutputFolder {
        let folder = session_folder.join(OUTPUTS_FOLDER);
        let used = bytes_in(&folder).unwrap_or(limits.per_session);
        OutputFolder {
            folder,
            limits,
            used,
        }
    }

    /// The folder's path, which commands get in `HALTER_OUTPUTS`.
    pub fn path(&self) -> &Path {
        &self.folder
    }

    /// A saver for the output of the command whose `tool_call_started` line has record number
    /// `seq`.
    pub(crate) fn saver(&self, seq: u64) -> OutputSaver {
        let room = self
            .limits
            .per_call
            .min(self.limits.per_session.saturating_sub(self.used));
        OutputSaver {
            folder: self.folder.clone(),
            seq,
            keep_in_memory: 0,
            room,
            total: 0,
            pending: Vec::new(),
            file: None,
            created: false,
            saved: 0,
            failure: None,
        }
    }

    /// Counts what a saver wrote against the session's limit.
    pub(crate) fn count(&mut self, saved: &Saved) {
        self.used = self.used.saturating_add(saved.bytes_on_disk());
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
/// Writes go to the operating system's cache with no flush: the record, not this file, is the
/// truth about the session.
#[derive(Debug)]
pub(crate) struct OutputSaver {
    folder: PathBuf,
    seq: u64,
    /// How many bytes the model is shown whole. An output no longer than this gets no file.
    keep_in_memory: usize,
    /// How many bytes this file may take, by both limits.
    room: u64,
    /// How many bytes of output came, saved or not.
    total: u64,
    /// The output so far, until it is long enough to need a file.
    pending: Vec<u8>,
    file: Option<File>,
    /// True once this saver made the file, so only a file it made is ever removed.
    created: bool,
    saved: u64,
    failure: Option<NotSaved>,
}

impl OutputSaver {
    /// Sets how many bytes the model is shown whole, so a shorter output makes no file.
    pub(crate) fn shown_whole_up_to(mut self, bytes: usize) -> OutputSaver {
        self.keep_in_memory = bytes;
        self
    }

    /// Takes the next bytes of the output.
    pub(crate) fn push(&mut self, bytes: &[u8]) {
        self.total += bytes.len() as u64;
        if self.failure.is_some() {
            return;
        }
        if self.file.is_none() {
            self.pending.extend_from_slice(bytes);
            if self.pending.len() <= self.keep_in_memory {
                return;
            }
            let pending = std::mem::take(&mut self.pending);
            match self.open() {
                Ok(file) => {
                    self.file = Some(file);
                    self.created = true;
                }
                Err(failure) => {
                    self.failure = Some(failure);
                    return;
                }
            }
            self.write(&pending);
        } else {
            self.write(bytes);
        }
    }

    /// Writes what fits in the room left, and remembers a failed write.
    fn write(&mut self, bytes: &[u8]) {
        let room = usize::try_from(self.room - self.saved).unwrap_or(usize::MAX);
        let fits = &bytes[..bytes.len().min(room)];
        let Some(file) = self.file.as_mut() else {
            return;
        };
        match file.write_all(fits) {
            Ok(()) => self.saved += fits.len() as u64,
            Err(error) => {
                self.failure = Some(NotSaved::WriteFailed(error.to_string()));
                self.file = None;
            }
        }
    }

    /// Creates the folder if needed and the file, which must not exist yet.
    fn open(&self) -> Result<File, NotSaved> {
        if self.room == 0 {
            return Err(NotSaved::SessionLimitReached);
        }
        let failed = |error: io::Error| NotSaved::WriteFailed(error.to_string());
        match DirBuilder::new().mode(PRIVATE_FOLDER).create(&self.folder) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(failed(error)),
        }
        // A new file only: an existing name, or a link a command left there, is not written
        // through.
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(PRIVATE_FILE)
            .open(self.folder.join(file_name(self.seq)))
            .map_err(failed)
    }

    /// Closes the file and says what was saved.
    pub(crate) fn finish(self) -> Saved {
        if let Some(failure) = self.failure {
            // A file that failed part way would read as the whole output, so it goes. If it
            // cannot be removed, the line still tells the model not to trust it. A name that
            // was already taken is left alone: this saver did not make it.
            if self.created {
                let _ = fs::remove_file(self.folder.join(file_name(self.seq)));
            }
            return Saved::Not(failure);
        }
        if self.file.is_none() {
            return Saved::NoNeed;
        }
        Saved::File {
            name: file_name(self.seq),
            bytes: self.saved,
            whole: self.saved == self.total,
        }
    }
}

/// The file name for the command whose `tool_call_started` line has record number `seq`. A
/// call id comes from the model, so it never goes into a path.
fn file_name(seq: u64) -> String {
    format!("{seq}.txt")
}

/// Why a long output was not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotSaved {
    /// The session's files already hold its limit.
    SessionLimitReached,
    /// The folder or the file could not be made or written, for this reason.
    WriteFailed(String),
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

impl Saved {
    fn bytes_on_disk(&self) -> u64 {
        match self {
            Saved::File { bytes, .. } => *bytes,
            Saved::NoNeed | Saved::Not(_) => 0,
        }
    }
}
