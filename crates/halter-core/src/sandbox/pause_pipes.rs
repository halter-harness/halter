//! The two pipes over which Halter has everything in a job's sandbox paused.
//!
//! Halter writes a request on one, and the program inside answers on the other. As with its status
//! pipe, no command holds either end or can look into the program.

use std::ffi::OsString;
use std::io::{self, PipeReader, PipeWriter, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;

/// The flag that gives the program inside the file number of the pipe with Halter's requests.
const REQUESTS_FD_FLAG: &str = "--pause-requests-fd";

/// The flag that gives it the file number of the pipe for its answers.
const ANSWERS_FD_FLAG: &str = "--pause-answers-fd";

/// How long the program inside tries to stop everything.
pub const PAUSE_LIMIT: Duration = Duration::from_secs(2);

/// Asks to stop every other process in the sandbox. One [`PauseAnswer`] follows.
pub const PAUSE: u8 = b'p';

/// Asks to let those processes go on that a pause stopped. Nothing follows.
pub const GO_ON: u8 = b'g';

/// What the program inside answers to [`PAUSE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseAnswer {
    /// Every other process in the sandbox is stopped.
    Paused,
    /// One of them did not stop in time, and all of them go on.
    NotPaused,
    /// The system lets nobody hold one of them still, and all of them go on.
    CannotBeHeld,
}

impl PauseAnswer {
    /// The byte that stands for this answer.
    pub fn byte(self) -> u8 {
        match self {
            PauseAnswer::Paused => b'y',
            PauseAnswer::NotPaused => b'n',
            PauseAnswer::CannotBeHeld => b'h',
        }
    }

    /// The answer that `byte` stands for, or none when it stands for none.
    fn read(byte: u8) -> Option<PauseAnswer> {
        [
            PauseAnswer::Paused,
            PauseAnswer::NotPaused,
            PauseAnswer::CannotBeHeld,
        ]
        .into_iter()
        .find(|answer| answer.byte() == byte)
    }
}

/// The numbers of the two ends that the program inside is given, as Halter has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PauseNumbers {
    requests: RawFd,
    answers: RawFd,
}

impl PauseNumbers {
    /// The arguments that name the pipes to the program inside.
    pub(crate) fn arguments(self) -> [OsString; 2] {
        [
            format!("{REQUESTS_FD_FLAG}={}", self.requests).into(),
            format!("{ANSWERS_FD_FLAG}={}", self.answers).into(),
        ]
    }
}

/// Halter's ends. Dropping them lets a paused job go on.
#[derive(Debug)]
pub(crate) struct PauseLine {
    requests: PipeWriter,
    answers: Receiver,
    /// How many answers have not been read yet.
    owed: u32,
}

/// The ends for the program inside.
#[derive(Debug)]
pub(crate) struct PausePipes {
    requests: PipeReader,
    answers: PipeWriter,
}

/// Makes the pipes for one job. The caller holds the lock on starting processes.
pub(crate) fn pause_pipes() -> io::Result<(PauseLine, PausePipes)> {
    let (requests_inside, requests) = io::pipe()?;
    let (answers, answers_inside) = io::pipe()?;
    let line = PauseLine {
        requests,
        answers: Receiver::from_owned_fd(answers.into())?,
        owed: 0,
    };
    let pipes = PausePipes {
        requests: requests_inside,
        answers: answers_inside,
    };
    Ok((line, pipes))
}

impl PauseLine {
    /// Asks for a pause. Fails when nobody inside reads any more.
    pub(crate) fn pause(&mut self) -> io::Result<()> {
        // A pipe takes tens of thousands of bytes before a write would wait, and each request is
        // one byte that the program inside reads at once.
        self.requests.write_all(&[PAUSE])?;
        self.owed += 1;
        Ok(())
    }

    /// Ends a pause. Fails when nobody inside reads any more.
    pub(crate) fn go_on(&mut self) -> io::Result<()> {
        self.requests.write_all(&[GO_ON])
    }

    /// Waits for the answer to the last request for a pause, or gives none when the program inside
    /// has ended. An answer that nobody waited for before is passed over.
    ///
    /// Dropping the future loses no answer.
    pub(crate) async fn answer(&mut self) -> Option<PauseAnswer> {
        let mut last = None;
        while self.owed > 0 {
            last = PauseAnswer::read(self.answers.read_u8().await.ok()?);
            self.owed -= 1;
        }
        last
    }
}

impl PausePipes {
    /// The numbers they have here.
    pub(crate) fn numbers(&self) -> PauseNumbers {
        PauseNumbers {
            requests: self.requests.as_raw_fd(),
            answers: self.answers.as_raw_fd(),
        }
    }

    /// The files to pass on at the numbers they have here.
    pub(crate) fn into_files(self) -> [OwnedFd; 2] {
        [self.requests.into(), self.answers.into()]
    }
}
