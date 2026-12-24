//! Stops and restarts everything in a job's sandbox from inside, when Halter asks.
//!
//! Halter does this around a command that nothing may change a file under. A process counts as
//! stopped only once each of its threads is, and only if nothing it arranged before can wake it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::thread;
use std::time::{Duration, Instant};

use clap::Args;
use halter_core::sandbox::pause_pipes::{GO_ON, PAUSE, PAUSE_LIMIT, PauseAnswer};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use crate::inherited_files::take_pipe;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
use linux::{Holds, others, stop_all};
#[cfg(target_os = "macos")]
use macos::{Holds, others, stop_all};

/// How long to wait between two looks at processes that have not stopped yet.
const BETWEEN_LOOKS: Duration = Duration::from_millis(1);

/// How long the first try to stop everything may take. Each later one gets twice as long.
const FIRST_TRY: Duration = Duration::from_millis(50);

/// The pipes for pauses, for a sandbox that may be paused.
#[derive(Clone, Copy, Args)]
pub(crate) struct PauseNumbers {
    /// The file number of the pipe with Halter's requests to pause everything.
    #[arg(long, value_name = "FD", requires = "pause_answers_fd")]
    pause_requests_fd: Option<RawFd>,
    /// The file number of the pipe for the answers to them.
    #[arg(long, value_name = "FD", requires = "pause_requests_fd")]
    pause_answers_fd: Option<RawFd>,
}

/// The pipes, open in this process alone.
pub(crate) struct PausePipes {
    requests: File,
    answers: File,
}

impl PauseNumbers {
    /// Opens the pipes as files that no started program inherits, or gives none when Halter named
    /// none.
    pub(crate) fn take(self) -> Result<Option<PausePipes>, String> {
        let (Some(requests), Some(answers)) = (self.pause_requests_fd, self.pause_answers_fd)
        else {
            return Ok(None);
        };
        Ok(Some(PausePipes {
            requests: take_pipe(requests, OpenOptions::new().read(true))?,
            answers: take_pipe(answers, OpenOptions::new().write(true))?,
        }))
    }
}

impl PausePipes {
    /// The numbers of the open files.
    pub(crate) fn numbers(&self) -> [RawFd; 2] {
        [self.requests.as_raw_fd(), self.answers.as_raw_fd()]
    }

    /// Does what Halter asks for over the pipes until it closes them. Then everything goes on.
    pub(crate) fn serve(mut self) {
        let mut pause: Option<Pause> = None;
        let mut request = [0];
        while self.requests.read_exact(&mut request).is_ok() {
            match request[0] {
                PAUSE => {
                    pause.take().into_iter().for_each(Pause::end);
                    pause = Pause::begin();
                    let answer = match pause {
                        Some(_) => PauseAnswer::Paused,
                        None => PauseAnswer::NotPaused,
                    };
                    if self.answers.write_all(&[answer.byte()]).is_err() {
                        break;
                    }
                }
                GO_ON => pause.take().into_iter().for_each(Pause::end),
                _ => {}
            }
        }
        pause.take().into_iter().for_each(Pause::end);
    }
}

/// A time in which every other process in the sandbox is stopped.
struct Pause {
    /// The processes that had stopped before it.
    stopped_before: Vec<Pid>,
    holds: Holds,
}

impl Pause {
    /// Stops every other process, or gives none when one did not stop in time. Then all go on.
    fn begin() -> Option<Pause> {
        // This runs in its own process, outside the clock Halter passes around.
        let end = Instant::now() + PAUSE_LIMIT;
        let stopped = others()
            .into_iter()
            .filter(|other| other.state == State::Stopped);
        let stopped_before: Vec<Pid> = stopped.map(|other| other.pid).collect();
        let mut time = FIRST_TRY;
        while Instant::now() < end {
            let mut pause = Pause {
                stopped_before: stopped_before.clone(),
                holds: Holds::default(),
            };
            if pause.stops_everything(end.min(Instant::now() + time)) {
                return Some(pause);
            }
            // A process that starts another with `vfork` stops only once that one runs its program,
            // which it never does when it was stopped first. So they go on before the next try.
            pause.end();
            time *= 2;
        }
        None
    }

    /// Stops every other process, and returns whether they all did before `end`.
    fn stops_everything(&mut self, end: Instant) -> bool {
        let mut seen_still = None;
        while Instant::now() < end {
            let now = others();
            let is_still = if now.iter().any(|other| other.state == State::Running) {
                stop_all(&now);
                false
            } else {
                self.holds.keep_stopped(&now)
            };
            if !is_still {
                seen_still = None;
                thread::sleep(BETWEEN_LOOKS);
            // A process that one of them was starting may have been passed over, so a second look
            // has to see the same ones.
            } else if seen_still.replace(now.clone()) == Some(now) {
                return true;
            }
        }
        false
    }

    /// Lets every other process go on but those that had stopped before.
    fn end(self) {
        self.holds.end();
        for other in others() {
            if !self.stopped_before.contains(&other.pid) {
                signal(other.pid, Signal::SIGCONT);
            }
        }
    }
}

/// Another process in the sandbox that has not ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Other {
    pid: Pid,
    state: State,
}

/// What the threads of a process do. When they differ, the later one here counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    /// It is stopped for another process, such as a debugger, and only that one lets it run.
    #[cfg(target_os = "linux")]
    Held,
    /// A signal stopped it, and `SIGCONT` lets it run.
    Stopped,
    /// It can run.
    Running,
}

/// Sends `signal` to `pid`, which is another process of this sandbox or all of them.
fn signal(pid: Pid, signal: Signal) {
    // The one error is ESRCH: the process has ended.
    let _ = kill(pid, signal);
}
