//! The two pipes over which Halter has everything in a job's sandbox paused.
//!
//! Halter writes a request on one, and the program inside answers on the other. As with its status
//! pipe, no command holds either end or can look into the program.

use std::ffi::OsString;
use std::future::pending;
use std::io::{self, ErrorKind, PipeReader, PipeWriter, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::sync::Arc;
use std::time::Duration;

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

/// Asks for one more look at whether something has moved in the pause that is on. [`LOOKED`] follows,
/// after [`MOVED`] if something has and Halter was not told yet.
pub const LOOK: u8 = b'l';

/// What the program inside says when something moved in a pause that Halter had not ended. It is no
/// answer to a request.
pub const MOVED: u8 = b'm';

/// What the program inside says when it has looked for [`LOOK`].
pub const LOOKED: u8 = b'd';

/// What the program inside answers to [`PAUSE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseAnswer {
    /// Every other process in the sandbox is stopped.
    Paused,
    /// One of them did not stop in time, and all of them go on.
    NotPaused,
    /// One of them can't be held still, and all of them go on.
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
    answers: Arc<Receiver>,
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
        answers: Arc::new(Receiver::from_owned_fd(answers.into())?),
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
            // One about a move or a look is from an earlier pause.
            let said = next_byte(&self.answers).await.ok()?;
            if !matches!(said, MOVED | LOOKED) {
                last = PauseAnswer::read(said);
                self.owed -= 1;
            }
        }
        last
    }

    /// Whether something has moved in the pause that is on, which nobody has read yet. The program
    /// inside looks once more for it. One that ends before it has looked counts as a move.
    pub(crate) async fn has_moved(&mut self) -> bool {
        // It fails when that program has ended. All that it had to say is in the pipe then.
        let is_asked = self.requests.write_all(&[LOOK]).is_ok();
        let mut has_moved = false;
        loop {
            match next_byte(&self.answers).await {
                Ok(MOVED) => has_moved = true,
                Ok(LOOKED) => return has_moved,
                Ok(_) => {}
                Err(_) => return has_moved || is_asked,
            }
        }
    }

    /// Waits until something moves in the pause that is on, which was answered with
    /// [`PauseAnswer::Paused`]. It never resolves when the program inside ends without a word. On
    /// Linux nothing is left to move then. On macOS a process that kills that program first goes
    /// unnoticed.
    pub(crate) fn moved(&self) -> impl Future<Output = ()> + Send + use<> {
        let answers = Arc::clone(&self.answers);
        async move {
            while let Ok(said) = next_byte(&answers).await {
                if said == MOVED {
                    return;
                }
            }
            pending::<()>().await;
        }
    }
}

/// Waits for the next byte in `pipe`. Fails once nobody can write to it.
async fn next_byte(pipe: &Receiver) -> io::Result<u8> {
    let mut byte = [0];
    loop {
        pipe.readable().await?;
        match pipe.try_read(&mut byte) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(_) => return Ok(byte[0]),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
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

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[tokio::test]
    async fn a_last_look_tells_of_a_move_that_nobody_has_read_yet() {
        for (said, has_moved) in [
            (&[LOOKED][..], false),
            (&[MOVED, LOOKED], true),
            // The program inside ends before it has looked.
            (&[], true),
        ] {
            let (mut line, mut inside) = pause_pipes().unwrap();
            inside.answers.write_all(said).unwrap();
            drop(inside.answers);

            assert_eq!(line.has_moved().await, has_moved);
            // Nothing of that look is left for the next.
            assert!(next_byte(&line.answers).await.is_err());

            let mut asked = [0];
            inside.requests.read_exact(&mut asked).unwrap();
            assert_eq!(asked, [LOOK]);
        }
    }

    #[tokio::test]
    async fn a_program_that_had_ended_without_a_word_tells_of_no_move() {
        for (said, has_moved) in [(&[][..], false), (&[MOVED], true)] {
            let (mut line, mut inside) = pause_pipes().unwrap();
            inside.answers.write_all(said).unwrap();
            drop(inside);

            assert_eq!(line.has_moved().await, has_moved);
        }
    }

    #[tokio::test]
    async fn what_was_said_of_an_earlier_pause_is_no_answer_to_the_next() {
        let (mut line, mut inside) = pause_pipes().unwrap();
        line.pause().unwrap();
        let paused = PauseAnswer::Paused.byte();
        inside.answers.write_all(&[MOVED, LOOKED, paused]).unwrap();

        assert_eq!(line.answer().await, Some(PauseAnswer::Paused));
    }
}
