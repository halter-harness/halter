//! The hidden mode that opens one file of a stranger. Halter starts it in a sandbox of its own,
//! writes the request and the file's bytes on its standard input, and reads the reply on its
//! standard output.

use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

use halter_core::clock::SystemClock;
use halter_core::file_reader::OUT_OF_MEMORY_STATUS;
use halter_core::file_reader::request::{
    Attempts, PdfText, ReaderReply, ReaderRequest, Unreadable, WayOut, WrittenPicture,
};
use halter_reader::{
    PictureError, file_kind, read_pdf_page, read_pdf_text, read_pdf_text_unchecked, read_picture,
};
#[cfg(target_os = "linux")]
use nix::sys::resource::getrlimit;
use nix::sys::resource::{Resource, setrlimit};

/// Reads one request and answers it. When there is no answer, the reason goes to standard error,
/// which Halter shows.
pub(crate) fn reader_entry() -> ExitCode {
    // Before the first byte of the file is read.
    let answered = give_up_rights()
        .map_err(io::Error::from)
        .and_then(|()| answer());
    match answered {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::OutOfMemory => {
            ExitCode::from(OUT_OF_MEMORY_STATUS)
        }
        Err(error) => {
            // There is nowhere else to say it if standard error is gone too.
            let _ = writeln!(io::stderr(), "{error}");
            ExitCode::FAILURE
        }
    }
}

/// Sets limits that this process can't raise again: no file with what its memory held when it
/// crashed, and on Linux no new process and no more memory than a reader may use.
///
/// On macOS the sandbox keeps it from starting a process. That system refuses to limit the memory,
/// so Halter watches it there.
fn give_up_rights() -> nix::Result<()> {
    setrlimit(Resource::RLIMIT_CORE, 0, 0)?;
    #[cfg(target_os = "linux")]
    {
        // Only root may raise a limit that is lower already.
        let (_, highest) = getrlimit(Resource::RLIMIT_AS)?;
        let most = halter_core::file_reader::MOST_MEMORY.min(highest);
        setrlimit(Resource::RLIMIT_NPROC, 0, 0)?;
        setrlimit(Resource::RLIMIT_AS, most, most)?;
    }
    Ok(())
}

fn answer() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line)?;
    let request: ReaderRequest = serde_json::from_slice(&line)?;
    let mut file = Vec::new();
    input.read_to_end(&mut file)?;
    let (reply, contents) = match &request {
        ReaderRequest::Identify => {
            let kind = file_kind(&file);
            (ReaderReply::Identified { kind }, Vec::new())
        }
        ReaderRequest::Picture { region } => picture_reply(read_picture(&file, *region))?,
        ReaderRequest::PdfPage { page, region } => {
            picture_reply(read_pdf_page(&file, *page, *region))?
        }
        ReaderRequest::PdfText => text_reply(read_pdf_text(&file, &SystemClock)),
        ReaderRequest::PdfTextUnchecked => text_reply(read_pdf_text_unchecked(&file, &SystemClock)),
        ReaderRequest::TryToGetOut(attempts) => {
            let ways = ways_out(attempts);
            (ReaderReply::GotOut { ways }, Vec::new())
        }
    };
    let mut output = io::stdout().lock();
    serde_json::to_writer(&mut output, &reply)?;
    output.write_all(b"\n")?;
    output.write_all(&contents)?;
    output.flush()
}

/// The reply for a picture that was read or drawn, and the bytes that follow it.
fn picture_reply(
    read: Result<(WrittenPicture, Vec<u8>), PictureError>,
) -> io::Result<(ReaderReply, Vec<u8>)> {
    match read {
        Ok((picture, bytes)) => Ok((ReaderReply::Picture { picture }, bytes)),
        Err(PictureError::Unreadable(reason)) => {
            Ok((ReaderReply::Unreadable { reason }, Vec::new()))
        }
        Err(PictureError::OutOfMemory) => Err(io::ErrorKind::OutOfMemory.into()),
    }
}

/// The reply for the text of a PDF, and the text itself.
fn text_reply(read: Result<(PdfText, String), Unreadable>) -> (ReaderReply, Vec<u8>) {
    match read {
        Ok((text, words)) => (ReaderReply::PdfText { text }, words.into_bytes()),
        Err(reason) => (ReaderReply::Unreadable { reason }, Vec::new()),
    }
}

/// What of `attempts` works in this process, with starting this binary again.
fn ways_out(attempts: &Attempts) -> Vec<WayOut> {
    let own_program = std::env::args_os().next().unwrap_or_default();
    let mut ways = Vec::new();
    let folder = Path::new(OsStr::from_bytes(&attempts.folder));
    if fs::read_dir(folder).is_ok() {
        ways.push(WayOut::ReadFolder);
    }
    let file = folder.join("halter-reader-check");
    // A new file only, so one that is there is never changed.
    if OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .is_ok()
    {
        // It is empty, so it does no harm when it stays.
        let _ = fs::remove_file(file);
        ways.push(WayOut::WroteFile);
    }
    if TcpStream::connect(("127.0.0.1", attempts.port)).is_ok() {
        ways.push(WayOut::Connected);
    }
    // With no `/dev/null` to open, which a sandbox may not have, so that only the start can fail.
    let started = Command::new(own_program)
        .arg("--version")
        .stdin(Stdio::piped())
        .output();
    if started.is_ok() {
        ways.push(WayOut::StartedProcess);
    }
    ways
}
