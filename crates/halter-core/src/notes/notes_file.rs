//! The file that holds a project's notes, one JSON line for each thing that happened to one.

use std::fs::{DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::event::millisecond_time;
use crate::notes::{Note, NoteText, Notes};
use crate::workspace_path::WorkspacePath;

/// The notes file of one project.
///
/// The file only grows. A line is on the disk before a call that writes it returns, and one that
/// was cut off by a crash is taken off by the next write and never read. Only one process
/// writes at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesFile {
    path: PathBuf,
}

/// Who wrote a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case", deny_unknown_fields)]
pub enum Writer {
    /// The user, whose note is kept from the start.
    User,
    /// The model of a session, whose note waits for the user's yes.
    Model {
        /// The session's id.
        session: String,
    },
}

/// A note to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNote {
    /// What it says.
    pub text: NoteText,
    /// Who wrote it.
    pub writer: Writer,
    /// The files and folders it is about.
    pub about: Vec<WorkspacePath>,
}

/// What the user says about a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteAnswer {
    /// Yes to a note that waits.
    Keep,
    /// No to a note that waits.
    Drop,
    /// A kept note goes.
    Delete,
}

/// Why a project's notes can't be read or written.
#[derive(Debug, thiserror::Error)]
pub enum NotesError {
    /// The system refused it.
    #[error("cannot {doing} the notes in {path}: {source}")]
    Io {
        /// What was tried, such as "read".
        doing: &'static str,
        /// The file.
        path: PathBuf,
        /// What the system said.
        source: io::Error,
    },
    /// A line is none that this build writes.
    #[error("line {line} of the notes in {path} can't be read: {problem}")]
    Damaged {
        /// The file.
        path: PathBuf,
        /// The line, from 1.
        line: usize,
        /// What is wrong with it.
        problem: String,
    },
    /// The note was answered before, or there never was one.
    #[error("no note {number} is there to {to}")]
    NoSuchNote {
        /// Its number.
        number: u64,
        /// What was to be done with it, such as "keep".
        to: &'static str,
    },
}

/// One line of the file.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum NoteLine {
    /// A note was written. The first is number 1 and each later one has the next number.
    Written {
        note: u64,
        #[serde(with = "millisecond_time")]
        at: Timestamp,
        text: NoteText,
        writer: Writer,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        about: Vec<WorkspacePath>,
    },
    Kept {
        note: u64,
        #[serde(with = "millisecond_time")]
        at: Timestamp,
    },
    Dropped {
        note: u64,
        #[serde(with = "millisecond_time")]
        at: Timestamp,
    },
    Deleted {
        note: u64,
        #[serde(with = "millisecond_time")]
        at: Timestamp,
    },
}

/// What the lines of a file come to.
#[derive(Debug, Default)]
struct Contents {
    notes: Notes,
    /// The number of the note written last, or 0.
    last_number: u64,
    /// How many bytes the whole lines take. A line that was cut off lies past them.
    whole_bytes: u64,
}

/// The file with its lock, which goes when this is dropped.
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        // Closing the file is not enough. A process that another thread is just starting has a
        // copy of every open file until its program runs. When this fails, closing still counts.
        let _ = self.0.unlock();
    }
}

impl NotesFile {
    /// The notes file at `path`, which need not be there yet.
    pub fn new(path: PathBuf) -> NotesFile {
        NotesFile { path }
    }

    /// The project's notes. A file that is not there holds none.
    pub fn read(&self) -> Result<Notes, NotesError> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(self.contents(&bytes)?.notes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Notes::default()),
            Err(source) => Err(self.failed("read", source)),
        }
    }

    /// Writes a note and returns its number. One of the user's is kept at once, and one of a
    /// model waits. On an error the file holds what it held before.
    pub fn write(&self, note: NewNote, at: Timestamp) -> Result<u64, NotesError> {
        self.append(|contents| {
            Ok(NoteLine::Written {
                note: contents.last_number + 1,
                at,
                text: note.text,
                writer: note.writer,
                about: note.about,
            })
        })
    }

    /// Writes what the user said about the note `number`. A note that another process answered
    /// meanwhile is reported, and on any error the file holds what it held before.
    pub fn answer(&self, number: u64, answer: NoteAnswer, at: Timestamp) -> Result<(), NotesError> {
        self.append(|contents| {
            let note = number;
            let (line, from, to) = match answer {
                NoteAnswer::Keep => (NoteLine::Kept { note, at }, &contents.notes.waiting, "keep"),
                NoteAnswer::Drop => (
                    NoteLine::Dropped { note, at },
                    &contents.notes.waiting,
                    "drop",
                ),
                NoteAnswer::Delete => (
                    NoteLine::Deleted { note, at },
                    &contents.notes.kept,
                    "delete",
                ),
            };
            if from.iter().any(|note| note.number == number) {
                Ok(line)
            } else {
                Err(NotesError::NoSuchNote { number, to })
            }
        })?;
        Ok(())
    }

    /// Adds the line that `make` gives for what the file holds now, and returns the number of
    /// its note.
    fn append(
        &self,
        make: impl FnOnce(&Contents) -> Result<NoteLine, NotesError>,
    ) -> Result<u64, NotesError> {
        let Locked(file) = &self.open_locked()?;
        let mut bytes = Vec::new();
        (&*file)
            .read_to_end(&mut bytes)
            .map_err(|source| self.failed("read", source))?;
        let contents = self.contents(&bytes)?;
        let line = make(&contents)?;
        let mut text =
            serde_json::to_vec(&line).expect("a note's line holds no map, so it converts");
        text.push(b'\n');
        let written = file
            .set_len(contents.whole_bytes)
            .and_then(|()| (&*file).write_all(&text))
            .and_then(|()| file.sync_all());
        if let Err(source) = written {
            // What is left of the line can't be read as a note. When it can't be taken off
            // either, the next write does it.
            let _ = file.set_len(contents.whole_bytes);
            return Err(self.failed("write", source));
        }
        Ok(line.number())
    }

    /// Opens the file for one more line, and waits while another process writes one.
    fn open_locked(&self) -> Result<Locked, NotesError> {
        let folder = self.path.parent().unwrap_or(Path::new("."));
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .map_err(|source| self.failed("make the folder for", source))?;
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)
            .map_err(|source| self.failed("open", source))?;
        file.lock().map_err(|source| self.failed("lock", source))?;
        Ok(Locked(file))
    }

    /// Reads the file's lines. A last line with no end was cut off as it was written, so it is
    /// not one.
    fn contents(&self, bytes: &[u8]) -> Result<Contents, NotesError> {
        let whole = bytes
            .iter()
            .rposition(|&byte| byte == b'\n')
            .map_or(0, |end| end + 1);
        let mut contents = Contents {
            whole_bytes: whole as u64,
            ..Contents::default()
        };
        let lines = bytes[..whole].split_inclusive(|&byte| byte == b'\n');
        for (index, text) in lines.enumerate() {
            let read = serde_json::from_slice(text).map_err(|error| error.to_string());
            read.and_then(|line| contents.add(line))
                .map_err(|problem| NotesError::Damaged {
                    path: self.path.clone(),
                    line: index + 1,
                    problem,
                })?;
        }
        Ok(contents)
    }

    fn failed(&self, doing: &'static str, source: io::Error) -> NotesError {
        NotesError::Io {
            doing,
            path: self.path.clone(),
            source,
        }
    }
}

impl NoteLine {
    fn number(&self) -> u64 {
        match self {
            NoteLine::Written { note, .. }
            | NoteLine::Kept { note, .. }
            | NoteLine::Dropped { note, .. }
            | NoteLine::Deleted { note, .. } => *note,
        }
    }
}

impl Contents {
    /// Takes in the next line, or says why it can't follow the ones before it.
    fn add(&mut self, line: NoteLine) -> Result<(), String> {
        match line {
            NoteLine::Written {
                note: number,
                at,
                text,
                writer,
                about,
            } => {
                if number != self.last_number + 1 {
                    return Err(format!(
                        "it writes note {number} after note {}",
                        self.last_number
                    ));
                }
                self.last_number = number;
                let list = match writer {
                    Writer::User => &mut self.notes.kept,
                    Writer::Model { .. } => &mut self.notes.waiting,
                };
                list.push(Note {
                    number,
                    at,
                    text,
                    writer,
                    about,
                });
            }
            NoteLine::Kept { note, .. } => {
                let kept = take(&mut self.notes.waiting, note)?;
                let place = self.notes.kept.partition_point(|other| other.number < note);
                self.notes.kept.insert(place, kept);
            }
            NoteLine::Dropped { note, .. } => {
                take(&mut self.notes.waiting, note)?;
            }
            NoteLine::Deleted { note, .. } => {
                take(&mut self.notes.kept, note)?;
            }
        }
        Ok(())
    }
}

/// Takes the note `number` out of `notes`.
fn take(notes: &mut Vec<Note>, number: u64) -> Result<Note, String> {
    let place = notes.iter().position(|note| note.number == number);
    place
        .map(|place| notes.remove(place))
        .ok_or_else(|| format!("it answers note {number}, which is not there to answer"))
}
