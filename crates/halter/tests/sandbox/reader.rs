//! The process that opens a stranger's file: what its sandbox stops, seen from inside the real
//! halter binary, and what becomes of a reader that breaks a limit or gives no answer.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;
use std::time::Duration;

use halter_core::file_reader::request::{
    FileKind, PictureFormat, PixelSize, ReaderReply, ReaderRequest, UnreadFormat, Unreadable,
    WrittenPicture,
};
use halter_core::file_reader::{Answer, FileReader, READER_MODE, ReadFailure, ReaderCheckError};
use halter_core::sandbox::session_sandbox::SandboxProgram;
use nix::fcntl::{FcntlArg, OFlag, fcntl};

use crate::support::{Scratch, clock, within_3_seconds, write_program};

const ANSWER: &str = r#"{"reply":"identified","kind":{"kind":"pdf"}}"#;

fn halter() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_halter"))
}

fn sandboxed() -> FileReader {
    sandboxed_from(halter())
}

#[cfg(target_os = "linux")]
fn sandboxed_from(entry: PathBuf) -> FileReader {
    FileReader::sandboxed(SandboxProgram::Bubblewrap {
        program: PathBuf::from("bwrap"),
        version: String::new(),
        entry,
    })
}

#[cfg(target_os = "macos")]
fn sandboxed_from(entry: PathBuf) -> FileReader {
    FileReader::sandboxed(SandboxProgram::Seatbelt { entry })
}

/// A reader that runs the shell script `script` in place of halter.
fn scripted(scratch: &Scratch, script: &str) -> FileReader {
    let program = scratch.path("outside/reader");
    write_program(&program, &format!("#!/bin/sh\n{script}\n"));
    FileReader::outside(program)
}

async fn identify(reader: &FileReader, file: &[u8]) -> Result<ReaderReply, ReadFailure> {
    let answer = within_3_seconds(reader.read(&ReaderRequest::Identify, file, &clock())).await;
    answer.map(|answer| answer.reply)
}

fn identified(kind: FileKind) -> ReaderReply {
    ReaderReply::Identified { kind }
}

#[tokio::test]
async fn a_reader_in_its_sandbox_can_open_connect_to_and_start_nothing() {
    let scratch = Scratch::new();
    // A name in an old encoding, which is no text.
    let folder = scratch.path("temp").join(OsStr::from_bytes(b"caf\xe9"));
    // macOS makes no file with such a name.
    let folder = match fs::create_dir(&folder) {
        Ok(()) => folder,
        Err(_) => scratch.path("temp"),
    };
    let checked = within_3_seconds(sandboxed().check(&folder, &clock())).await;
    assert_eq!(checked, Ok(()));

    // Each attempt works where nothing stops it, so the check above means something. Linux's limit
    // on processes holds everyone but root, and macOS has only the sandbox for that.
    let outside = FileReader::outside(halter());
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).unwrap();
    let checked = within_3_seconds(outside.check(&folder, &clock())).await;
    let mut ways = "look into a folder, write a file, connect to a port".to_owned();
    if cfg!(target_os = "macos") || nix::unistd::geteuid().is_root() {
        ways.push_str(", start a process");
    }
    assert_eq!(checked, Err(ReaderCheckError::DoesNotHold(ways)));
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
}

#[tokio::test]
async fn a_sandboxed_reader_works_when_halter_is_reached_by_a_link() {
    let scratch = Scratch::new();
    let link = scratch.path("outside/halter");
    std::os::unix::fs::symlink(halter(), &link).unwrap();
    let read = identify(&sandboxed_from(link), b"%PDF-1.7").await;
    assert_eq!(read, Ok(identified(FileKind::Pdf)));
}

#[tokio::test]
async fn nothing_a_reader_left_running_outlives_its_answer() {
    let scratch = Scratch::new();
    for (ending, answer) in [
        (format!("echo '{ANSWER}'"), Ok(identified(FileKind::Pdf))),
        (
            "echo broke >&2; exit 1".to_owned(),
            Err(ReadFailure::NoAnswer("broke".to_owned())),
        ),
    ] {
        let left = scratch.path("work/left");
        let made = std::process::Command::new("mkfifo").arg(&left).status();
        assert!(made.unwrap().success());
        // Opened before the reader starts, so that its end cannot come too early to be seen.
        let mut pipe = fs::OpenOptions::new()
            .read(true)
            .custom_flags(OFlag::O_NONBLOCK.bits())
            .open(&left)
            .unwrap();
        fcntl(&pipe, FcntlArg::F_SETFL(OFlag::empty())).unwrap();
        // It keeps the error output open, and the pipe at `left` too.
        let script = format!(
            "exec 4>'{}'; sleep 60 >/dev/null & {ending}",
            left.display()
        );
        let reader = scripted(&scratch, &script);
        assert_eq!(identify(&reader, b"").await, answer);
        // The pipe ends once nothing holds it any more.
        let end = tokio::task::spawn_blocking(move || pipe.read_to_end(&mut Vec::new()));
        within_3_seconds(end).await.unwrap().unwrap();
        fs::remove_file(left).unwrap();
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_reader_keeps_a_limit_on_memory_that_is_lower_already() {
    let scratch = Scratch::new();
    let script = format!("ulimit -v 900000; exec '{}' \"$@\"", halter().display());
    let read = identify(&scripted(&scratch, &script), b"%PDF-1.7").await;
    assert_eq!(read, Ok(identified(FileKind::Pdf)));
}

#[tokio::test]
async fn a_reader_says_what_a_file_is_in_a_sandbox_and_without_one() {
    let picture = b"\x89PNG\r\n\x1a\n and more".as_slice();
    for reader in [sandboxed(), FileReader::outside(halter())] {
        for (file, kind) in [
            (
                picture,
                FileKind::Picture {
                    format: PictureFormat::Png,
                },
            ),
            (
                b"PK\x03\x04",
                FileKind::Unread {
                    format: UnreadFormat::Zip,
                },
            ),
            (b"{\"request\":\"identify\"}\n", FileKind::Text),
            (b"\n\0", FileKind::Unknown),
        ] {
            assert_eq!(
                identify(&reader, file).await,
                Ok(identified(kind)),
                "{file:?}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_reader_that_needs_more_memory_than_it_may_use_is_said_to() {
    // A buffer grows by doubling, so the reader asks for 1 GiB once it holds half of that.
    let file = vec![0; 513 * 1024 * 1024];
    for reader in [sandboxed(), FileReader::outside(halter())] {
        assert_eq!(
            identify(&reader, &file).await,
            Err(ReadFailure::OutOfMemory)
        );
    }
}

#[tokio::test]
async fn a_reader_whose_last_words_are_rusts_on_memory_ran_out_of_it() {
    let scratch = Scratch::new();
    let words = "memory allocation of 4096 bytes failed";
    let reader = scripted(
        &scratch,
        &format!("cat > /dev/null; echo '{words}' >&2; exit 134"),
    );
    assert_eq!(identify(&reader, b"").await, Err(ReadFailure::OutOfMemory));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_reader_that_uses_more_memory_than_it_may_is_stopped() {
    use tokio::io::AsyncReadExt;
    use tokio::net::unix::pipe;

    let scratch = Scratch::new();
    let ready = scratch.path("work/ready");
    let made = std::process::Command::new("mkfifo").arg(&ready).status();
    assert!(made.unwrap().success());
    // With both ends open here, the pipe has no end that could come too early, and no wait on it
    // outlives the test.
    let mut pipe = pipe::OpenOptions::new().open_receiver(&ready).unwrap();
    let _open = pipe::OpenOptions::new().open_sender(&ready).unwrap();
    // It goes on using its memory, or a Mac that is short of it would pack it away.
    let script = format!(
        "exec perl -e 'vec($x, 1150000000, 8) = 1; open(F, \">{}\"); syswrite(F, \"\\n\"); \
         while (1) {{ for ($i = 0; $i < length($x); $i += 4096) {{ vec($x, $i, 8)++ }} }}'",
        ready.display()
    );
    let reader = scripted(&scratch, &script);
    let clock = clock();
    let pass_time = async {
        pipe.read_exact(&mut [0]).await.unwrap();
        // Halter looks more than once, and stops the reader at the first look that shows it.
        loop {
            clock
                .advance_through_sleep(Duration::from_millis(100))
                .await;
        }
    };
    let read = reader.read(&ReaderRequest::Identify, b"", &clock);
    let read = within_3_seconds(async {
        tokio::select! {
            read = read => read,
            () = pass_time => unreachable!("time goes on for as long as the reader runs"),
        }
    });
    assert_eq!(read.await, Err(ReadFailure::OutOfMemory));
}

#[tokio::test]
async fn a_reader_that_never_answers_is_stopped_after_20_seconds() {
    let scratch = Scratch::new();
    for script in [
        "while :; do :; done",
        // It closes its output with an answer and stays.
        &format!("echo '{ANSWER}'; exec >&-; while :; do :; done"),
    ] {
        let reader = scripted(&scratch, script);
        let clock = clock();
        let read = reader.read(&ReaderRequest::Identify, b"", &clock);
        let time = clock.advance_through_sleep(Duration::from_secs(20));
        let read = within_3_seconds(async { tokio::join!(read, time).0 }).await;
        assert_eq!(read, Err(ReadFailure::TimedOut), "{script}");
    }
}

#[tokio::test]
async fn an_answer_counts_when_the_reader_left_most_of_the_file_unread() {
    let scratch = Scratch::new();
    let reader = scripted(&scratch, &format!("echo '{ANSWER}'"));
    let file = vec![0; 1024 * 1024];
    assert_eq!(
        identify(&reader, &file).await,
        Ok(identified(FileKind::Pdf))
    );
}

#[tokio::test]
async fn an_answer_over_16_mebibytes_is_not_taken() {
    // The line's end counts too.
    const MOST_SPACES: usize = 16 * 1024 * 1024 - ANSWER.len() - 1;
    let scratch = Scratch::new();
    for (spaces, answer) in [
        (MOST_SPACES, Ok(identified(FileKind::Pdf))),
        (MOST_SPACES + 1, Err(ReadFailure::TooLong)),
    ] {
        let script = format!("printf '%s%{spaces}s\n' '{ANSWER}' ''");
        assert_eq!(identify(&scripted(&scratch, &script), b"").await, answer);
    }
}

#[tokio::test]
async fn a_reader_that_fails_gives_its_reason_and_no_answer_of_it_counts() {
    let scratch = Scratch::new();
    for (script, reason) in [
        (
            "echo 'the decoder broke' >&2; exit 1".to_owned(),
            "the decoder broke",
        ),
        (format!("echo '{ANSWER}'; echo broke >&2; exit 1"), "broke"),
        (
            "echo '{}'".to_owned(),
            "it ended with exit status: 0 and no reply",
        ),
    ] {
        let read = identify(&scripted(&scratch, &script), b"").await;
        assert_eq!(
            read,
            Err(ReadFailure::NoAnswer(reason.to_owned())),
            "{script}"
        );
    }
}

#[tokio::test]
async fn a_reader_starts_with_no_variable_of_halters() {
    let scratch = Scratch::new();
    let reader = scripted(&scratch, "/usr/bin/env >&2; exit 1");
    let Err(ReadFailure::NoAnswer(variables)) = identify(&reader, b"").await else {
        panic!("the script gives no answer");
    };
    // The shell sets a few of its own.
    assert!(
        !variables.contains("CARGO") && !variables.contains("HOME="),
        "{variables}"
    );
}

#[tokio::test]
async fn a_reader_that_cannot_start_says_so() {
    let reader = FileReader::outside(PathBuf::from("/nonexistent/halter"));
    let read = identify(&reader, b"").await;
    assert!(matches!(read, Err(ReadFailure::NotStarted(_))), "{read:?}");
}

#[test]
fn a_reader_that_is_asked_nonsense_does_not_blame_its_memory() {
    let input = std::process::Stdio::piped();
    let mut reader = std::process::Command::new(halter())
        .arg(READER_MODE)
        .stdin(input)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Dropped once written, so the reader sees the end of it.
    reader.stdin.take().unwrap().write_all(b"hello\n").unwrap();
    let ended = reader.wait_with_output().unwrap();
    assert_eq!(ended.status.code(), Some(1));
    let words = String::from_utf8(ended.stderr).unwrap();
    assert!(words.contains("expected value"), "{words}");
}

/// A picture of one red pixel.
const RED_PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\
    \x90wS\xde\0\0\0\x0cIDATx\x9cc\xf8\xcf\xc0\0\0\x03\x01\x01\0\xc9\xfe\x92\xef\0\0\0\0IEND\
    \xaeB`\x82";

#[tokio::test]
async fn a_picture_comes_back_written_again_or_with_the_reason_it_did_not() {
    let request = ReaderRequest::Picture { region: None };
    for reader in [sandboxed(), FileReader::outside(halter())] {
        let answer = within_3_seconds(reader.read(&request, RED_PIXEL, &clock())).await;
        let answer = answer.unwrap();
        let size = PixelSize {
            width: 1,
            height: 1,
        };
        let picture = WrittenPicture {
            format: PictureFormat::Png,
            size,
            original: size,
            is_flawed: false,
        };
        assert_eq!(answer.reply, ReaderReply::Picture { picture });
        assert!(PictureFormat::Png.starts(&answer.contents));

        let answer = within_3_seconds(reader.read(&request, b"words", &clock())).await;
        let kind = FileKind::Text;
        let reason = Unreadable::NotAPicture { kind };
        assert_eq!(
            answer,
            Ok(Answer {
                reply: ReaderReply::Unreadable { reason },
                contents: Vec::new()
            })
        );
    }
}

#[tokio::test]
async fn what_a_broken_reader_calls_a_picture_is_not_taken_for_one() {
    let scratch = Scratch::new();
    let size = r#"{"width":1,"height":1}"#;
    for (format, bytes, is_taken) in [
        ("png", r"\211PNG\r\n\032\n", true),
        ("jpeg", r"\377\330\377", true),
        ("png", r"\377\330\377", false),
        ("gif", "GIF89a", false),
        ("png", "", false),
    ] {
        let picture =
            format!(r#"{{"format":"{format}","size":{size},"original":{size},"is_flawed":false}}"#);
        let reply = format!(r#"{{"reply":"picture","picture":{picture}}}"#);
        let script = format!("echo '{reply}'; printf '{bytes}'");
        let read = identify(&scripted(&scratch, &script), b"").await;
        assert_eq!(read.is_ok(), is_taken, "{format} {bytes}: {read:?}");
    }
    let reader = scripted(&scratch, &format!("echo '{ANSWER}'; echo more"));
    let read = identify(&reader, b"").await;
    assert!(matches!(read, Err(ReadFailure::NoAnswer(_))), "{read:?}");
}
