//! Starts the process that opens a stranger's file, so that a file made to break a decoder breaks
//! one that can reach nothing.
//!
//! Each request gets a process of its own, which ends with its answer. The bytes go in on its
//! standard input, so it needs no file, no network and no other process.

#[cfg(target_os = "macos")]
mod memory_use;
pub mod request;

use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io, net};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::clock::Clock;
use crate::file_reader::request::{Attempts, PictureFormat, ReaderReply, ReaderRequest};
use crate::sandbox::reader_sandbox::{in_bubblewrap, under_seatbelt};
use crate::sandbox::session_sandbox::SandboxProgram;
use crate::tool::shell::entry_process::EntryProcess;

/// The halter binary's hidden mode that reads one file.
pub const READER_MODE: &str = "reader-entry";

/// The most memory a reader may use, in bytes.
pub const MOST_MEMORY: u64 = 1024 * 1024 * 1024;

/// The exit status of a reader that ran out of memory and could still say so.
pub const OUT_OF_MEMORY_STATUS: u8 = 12;

/// How long a reader may take.
const TIME_LIMIT: Duration = Duration::from_secs(20);

/// How long the last words of a reader that has ended are waited for. A process that got out of
/// its group can hold them open.
const LAST_WORDS_LIMIT: Duration = Duration::from_secs(2);

/// The most bytes a reader may answer with.
const MOST_ANSWER: u64 = 16 * 1024 * 1024;

/// How Rust's own library begins the last words of a program that got no more memory.
const NO_MEMORY_WORDS: &str = "memory allocation of ";

/// Reads files, each in a process of its own.
#[derive(Debug, Clone)]
pub struct FileReader {
    launcher: Launcher,
    /// The most bytes of memory a reader may use where Halter watches it.
    most_memory: u64,
}

#[derive(Debug, Clone)]
enum Launcher {
    /// In the operating system's sandbox.
    Sandboxed(SandboxProgram),
    /// With no sandbox but the one Halter itself is in, by the halter binary at this path.
    Outside(PathBuf),
}

/// What a reader answered.
///
/// A file made to break a decoder can have taken the reader over. Then all of this is that file's
/// word: the text of a problem, the sizes and the bytes, of which only the first are checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// What it found.
    pub reply: ReaderReply,
    /// The bytes of the picture it wrote or the text of the PDF, and nothing for any other reply.
    pub contents: Vec<u8>,
}

/// Why a file was not read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadFailure {
    /// It took too long.
    #[error("Reading this file took more than {} seconds", TIME_LIMIT.as_secs())]
    TimedOut,
    /// It took too much memory.
    #[error("Reading this file took more than 1 GiB of memory")]
    OutOfMemory,
    /// Halter could not see how much memory it took, so it was stopped.
    #[error("Halter could not see how much memory reading this file took, and stopped it")]
    MemoryNotSeen,
    /// What was read is too long to pass on.
    #[error("What this file holds is over {} MiB", MOST_ANSWER / 1024 / 1024)]
    TooLong,
    /// The reader could not start.
    #[error("The process that reads files could not start: {0}")]
    NotStarted(String),
    /// The reader ended with no answer, as when a decoder fails. The words are the reader's own,
    /// so they may hold anything the file led it to write.
    #[error("The process that reads files gave no answer: {0}")]
    NoAnswer(String),
}

/// Why no file may be read in this session.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReaderCheckError {
    /// Halter could not get ready for the check.
    #[error("the check of the process that reads files could not start: {0}")]
    NotReady(String),
    /// The reader did not answer.
    #[error(transparent)]
    Failed(#[from] ReadFailure),
    /// The reader could do what its sandbox must stop.
    #[error("the sandbox of the process that reads files doesn't hold: it could {0}")]
    DoesNotHold(String),
}

impl FileReader {
    /// A reader in a sandbox that `program` builds, and that shows it no file but the halter
    /// binary and the system's libraries. It gets no network and can start no other process.
    pub fn sandboxed(mut program: SandboxProgram) -> FileReader {
        let (SandboxProgram::Bubblewrap { entry, .. } | SandboxProgram::Seatbelt { entry }) =
            &mut program;
        // macOS knows a file by its real path. One that cannot be followed cannot be started
        // either, and the start says so.
        if let Ok(real) = entry.canonicalize() {
            *entry = real;
        }
        FileReader {
            launcher: Launcher::Sandboxed(program),
            most_memory: MOST_MEMORY,
        }
    }

    /// A reader for the `outside` setting, where a container is the boundary, started from the
    /// halter binary `entry`. The limits hold there too, but a file that breaks a decoder reaches
    /// what the container holds.
    pub fn outside(entry: PathBuf) -> FileReader {
        FileReader {
            launcher: Launcher::Outside(entry),
            most_memory: MOST_MEMORY,
        }
    }

    /// Asks a new reader process to do `request` with the bytes `file`.
    ///
    /// The process gets an empty environment, and is ended once it took 20 seconds, more than
    /// 1 GiB of memory or more than 16 MiB to answer. When this returns it has ended, with
    /// everything in its process group. Dropping the future kills them. On Linux the kernel holds
    /// it to the memory. On macOS Halter looks ten times a second, so it can use a little more for
    /// a moment.
    pub async fn read(
        &self,
        request: &ReaderRequest,
        file: &[u8],
        clock: &impl Clock,
    ) -> Result<Answer, ReadFailure> {
        let mut reader = self.start().map_err(ReadFailure::NotStarted)?;
        let process = reader.child.id();
        let answered = tokio::select! {
            // Biased, so an answer that came at the same moment as a limit counts.
            biased;
            answered = answer(&mut reader, request, file) => answered,
            () = clock.sleep(TIME_LIMIT) => Err(NoAnswer::Because(ReadFailure::TimedOut)),
            failure = memory_trouble(process, self.most_memory, clock) => Err(NoAnswer::Because(failure)),
        };
        match answered {
            Ok(answer) => {
                reader.end_what_is_left().await;
                Ok(answer)
            }
            Err(NoAnswer::Because(failure)) => {
                // It gives nothing worth waiting for, so it gets no time to end by itself.
                reader.end_now(Duration::ZERO, clock).await;
                Err(failure)
            }
            Err(NoAnswer::Ended(status)) => {
                reader.end_what_is_left().await;
                let last_words = tokio::select! {
                    words = reader.why_it_ended() => words,
                    () = clock.sleep(LAST_WORDS_LIMIT) => "it did not say why".to_owned(),
                };
                let is_out_of_memory = status == Some(i32::from(OUT_OF_MEMORY_STATUS))
                    || last_words.starts_with(NO_MEMORY_WORDS);
                Err(if is_out_of_memory {
                    ReadFailure::OutOfMemory
                } else {
                    ReadFailure::NoAnswer(last_words)
                })
            }
        }
    }

    /// Reads the text of the PDF `file`, with its unseen words marked.
    ///
    /// When that fails, as on a page that is too much to draw, a second reader gets the text with
    /// no word marked, and the reply says that no page was checked. Each of the two has the limits of
    /// `read`.
    pub async fn read_pdf_text(
        &self,
        file: &[u8],
        clock: &impl Clock,
    ) -> Result<Answer, ReadFailure> {
        match self.read(&ReaderRequest::PdfText, file, clock).await {
            Err(
                ReadFailure::TimedOut
                | ReadFailure::OutOfMemory
                | ReadFailure::MemoryNotSeen
                | ReadFailure::NoAnswer(_),
            ) => {
                self.read(&ReaderRequest::PdfTextUnchecked, file, clock)
                    .await
            }
            read @ (Ok(_) | Err(ReadFailure::TooLong | ReadFailure::NotStarted(_))) => read,
        }
    }

    /// Lets a reader try to look into `folder`, make a file there, connect to a port and start a
    /// process. Fails when any of that works, and no file may be read then.
    ///
    /// Call it once for a session, and only for a reader in a sandbox: nothing else stops these.
    /// `folder` is one that is there and that Halter itself may write, since a missing one stops
    /// every reader. Nothing in it is changed.
    pub async fn check(&self, folder: &Path, clock: &impl Clock) -> Result<(), ReaderCheckError> {
        let not_ready = |error: io::Error| ReaderCheckError::NotReady(error.to_string());
        fs::read_dir(folder).map_err(not_ready)?;
        let listener = net::TcpListener::bind(("127.0.0.1", 0)).map_err(not_ready)?;
        let port = listener.local_addr().map_err(not_ready)?.port();
        let attempts = Attempts {
            folder: folder.as_os_str().as_bytes().to_owned(),
            port,
        };
        let request = ReaderRequest::TryToGetOut(attempts);
        match self.read(&request, &[], clock).await?.reply {
            ReaderReply::GotOut { ways } if ways.is_empty() => Ok(()),
            ReaderReply::GotOut { ways } => {
                let ways: Vec<String> = ways.iter().map(ToString::to_string).collect();
                Err(ReaderCheckError::DoesNotHold(ways.join(", ")))
            }
            ReaderReply::Identified { .. }
            | ReaderReply::Picture { .. }
            | ReaderReply::PdfText { .. }
            | ReaderReply::Unreadable { .. } => {
                let problem = "it answered another question".to_owned();
                Err(ReadFailure::NoAnswer(problem).into())
            }
        }
    }

    fn start(&self) -> Result<EntryProcess, String> {
        let mut command = match &self.launcher {
            Launcher::Sandboxed(SandboxProgram::Bubblewrap { program, entry, .. }) => {
                in_bubblewrap(program, entry)
                    .map_err(|error| format!("cannot start the sandbox: {error}"))?
            }
            Launcher::Sandboxed(SandboxProgram::Seatbelt { entry }) => under_seatbelt(entry),
            Launcher::Outside(entry) => {
                let mut command = Command::new(entry);
                command.arg(READER_MODE);
                command
            }
        };
        EntryProcess::start(&mut command)
    }
}

/// Why a reader gave no answer.
enum NoAnswer {
    /// Halter ends it for this reason.
    Because(ReadFailure),
    /// It ended by itself, with this exit status when it had one.
    Ended(Option<i32>),
}

/// Sends the request and the file, and waits for the whole answer and the reader's end.
async fn answer(
    reader: &mut EntryProcess,
    request: &ReaderRequest,
    file: &[u8],
) -> Result<Answer, NoAnswer> {
    let pipes = reader.child.stdin.take().zip(reader.child.stdout.take());
    let (mut input, output) = pipes.expect("the reader was started with both on pipes");
    let mut line = serde_json::to_vec(request).expect("a request is plain data");
    line.push(b'\n');
    let send = async move {
        // A reader that has seen enough closes its input, and its answer counts all the same.
        if input.write_all(&line).await.is_ok() {
            let _ = input.write_all(file).await;
        }
    };
    let mut written = Vec::new();
    // A failed read shows as an answer that cannot be read.
    let mut output = output.take(MOST_ANSWER + 1);
    let _ = tokio::join!(send, output.read_to_end(&mut written));
    if written.len() as u64 > MOST_ANSWER {
        return Err(NoAnswer::Because(ReadFailure::TooLong));
    }
    // The wait fails only for a process that has been waited for already.
    let status = reader.child.wait().await.ok();
    match split_answer(&written) {
        Some(answer) if status.is_some_and(|status| status.success()) => Ok(answer),
        _ => Err(NoAnswer::Ended(status.and_then(|status| status.code()))),
    }
}

/// The reply and the bytes that a reader wrote. None when bytes follow a reply that has none, or
/// do not start as the picture they are said to be. A file can have taken the reader over, so the
/// rest of a picture, and the sizes given for it, can still be wrong.
fn split_answer(written: &[u8]) -> Option<Answer> {
    let end = written.iter().position(|&byte| byte == b'\n')?;
    let reply = serde_json::from_slice(&written[..end]).ok()?;
    let contents = &written[end + 1..];
    let is_sound = match &reply {
        ReaderReply::Picture { picture } => {
            matches!(picture.format, PictureFormat::Png | PictureFormat::Jpeg)
                && picture.format.starts(contents)
        }
        ReaderReply::PdfText { .. } => str::from_utf8(contents).is_ok(),
        ReaderReply::Identified { .. }
        | ReaderReply::Unreadable { .. }
        | ReaderReply::GotOut { .. } => contents.is_empty(),
    };
    is_sound.then(|| Answer {
        reply,
        contents: contents.to_owned(),
    })
}

/// Waits until the reader uses more memory than it may, or Halter cannot see how much it uses.
#[cfg(target_os = "macos")]
async fn memory_trouble(process: Option<u32>, most: u64, clock: &impl Clock) -> ReadFailure {
    memory_use::trouble(process, most, clock).await
}

/// The kernel holds the reader to its memory here, so there is nothing to look at.
#[cfg(not(target_os = "macos"))]
async fn memory_trouble(_process: Option<u32>, _most: u64, _clock: &impl Clock) -> ReadFailure {
    std::future::pending().await
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    #[test]
    fn every_reader_may_use_1_gib() {
        let entry = PathBuf::from("/usr/bin/halter");
        let program = SandboxProgram::Seatbelt {
            entry: entry.clone(),
        };
        for reader in [FileReader::outside(entry), FileReader::sandboxed(program)] {
            assert_eq!(reader.most_memory, 1 << 30);
        }
    }

    #[tokio::test]
    async fn a_reader_that_uses_more_memory_than_it_may_is_stopped() {
        let folder = std::env::temp_dir().join(format!("halter-memory-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join("reader");
        // Another process writes it, so that none started meanwhile holds it open for writing.
        let made = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                r#"printf '#!/bin/sh\nexec /bin/sleep 60\n' > "$0"; chmod 700 "$0""#,
            ])
            .arg(&program)
            .status();
        assert!(made.unwrap().success());
        // More than that program's memory in KiB and less than it in bytes, so the unit counts.
        let reader = FileReader {
            most_memory: 100_000,
            ..FileReader::outside(program)
        };
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        // A look that shows nothing is followed by another. No limit in real time, since a busy Mac
        // can take seconds to start `ps`. Without any look the program ends by itself, unstopped.
        let looks = async {
            loop {
                clock
                    .advance_through_sleep(Duration::from_millis(100))
                    .await;
            }
        };

        let read = tokio::select! {
            read = reader.read(&ReaderRequest::Identify, b"", &clock) => read,
            () = looks => unreachable!("the looks go on for as long as the reader runs"),
        };

        assert_eq!(read, Err(ReadFailure::OutOfMemory));
        fs::remove_dir_all(folder).unwrap();
    }
}
