//! Stops and restarts everything in a job's sandbox from inside, when Halter asks.
//!
//! Halter does this around a command that nothing may change a file under. A process counts as
//! stopped only once each of its threads is, and only if nothing it arranged before can wake it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::{AsFd, RawFd};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use clap::Args;
use halter_core::sandbox::pause_pipes::{GO_ON, PAUSE, PAUSE_LIMIT, PauseAnswer};
use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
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

/// What stands for every process a signal can reach.
const EVERY_PROCESS: Pid = Pid::from_raw(-1);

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
    requests: Arc<Requests>,
    answers: File,
}

/// What Halter asks for, and how far it is done.
pub(crate) struct Requests {
    pipe: File,
    // Held from the reading of a request until what it changes shows here. So whoever holds it sees
    // each request either in the pipe or in this.
    phase: Mutex<Phase>,
}

/// Where the pauses stand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Everything runs.
    Off,
    /// A pause begins or ends.
    Changing,
    /// Everything else in the sandbox is stopped.
    On,
}

impl Requests {
    /// Waits for the next request, or gives none once Halter has closed the pipe.
    fn next(&self) -> Option<u8> {
        while self.wait(PollTimeout::NONE) == Err(Errno::EINTR) {}
        let mut phase = self.phase();
        let mut request = [0];
        (&self.pipe).read_exact(&mut request).ok()?;
        if matches!(request[0], PAUSE | GO_ON) {
            *phase = Phase::Changing;
        }
        Some(request[0])
    }

    /// Whether Halter has asked for something that nobody has read, or has closed the pipe.
    fn is_waiting(&self) -> bool {
        self.wait(PollTimeout::ZERO) == Ok(true)
    }

    /// Waits for a request or the end of the pipe, for at most `time`, and says whether one is there.
    fn wait(&self, time: PollTimeout) -> Result<bool, Errno> {
        let mut pipe = [PollFd::new(self.pipe.as_fd(), PollFlags::POLLIN)];
        Ok(poll(&mut pipe, time)? > 0)
    }

    fn phase(&self) -> MutexGuard<'_, Phase> {
        // The phase is one value, so one a panicking thread left poisoned is still sound.
        self.phase.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether everything is paused and Halter has not asked for the end of that. A pause that is
    /// beginning or ending gets `limit` to do so first.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn keep_everything_paused(&self, limit: Duration) -> bool {
        // This runs in its own process, outside the clock Halter passes around.
        let end = Instant::now() + limit;
        loop {
            let phase = self.phase();
            match *phase {
                Phase::Off => return false,
                Phase::On if !self.is_waiting() => return true,
                Phase::On | Phase::Changing => {}
            }
            drop(phase);
            if Instant::now() >= end {
                return false;
            }
            thread::sleep(BETWEEN_LOOKS);
        }
    }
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
            requests: Arc::new(Requests {
                pipe: take_pipe(requests, OpenOptions::new().read(true))?,
                phase: Mutex::new(Phase::Off),
            }),
            answers: take_pipe(answers, OpenOptions::new().write(true))?,
        }))
    }
}

impl PausePipes {
    /// The numbers of the open files.
    #[cfg(target_os = "linux")]
    pub(crate) fn numbers(&self) -> [RawFd; 2] {
        [self.requests.pipe.as_raw_fd(), self.answers.as_raw_fd()]
    }

    /// Where to see how far the pauses are.
    #[cfg(target_os = "macos")]
    pub(crate) fn requests(&self) -> Arc<Requests> {
        Arc::clone(&self.requests)
    }

    /// Does what Halter asks for over the pipes until it closes them. Then everything goes on.
    pub(crate) fn serve(mut self) {
        let mut pause: Option<Pause> = None;
        while let Some(request) = self.requests.next() {
            match request {
                PAUSE => {
                    pause.take().into_iter().for_each(Pause::end);
                    let answer = match Pause::begin(&self.requests) {
                        Ok(begun) => {
                            pause = Some(begun);
                            *self.requests.phase() = Phase::On;
                            PauseAnswer::Paused
                        }
                        Err(why_not) => {
                            *self.requests.phase() = Phase::Off;
                            why_not
                        }
                    };
                    if self.answers.write_all(&[answer.byte()]).is_err() {
                        break;
                    }
                }
                GO_ON => {
                    pause.take().into_iter().for_each(Pause::end);
                    *self.requests.phase() = Phase::Off;
                }
                _ => {}
            }
        }
        pause.take().into_iter().for_each(Pause::end);
        *self.requests.phase() = Phase::Off;
    }
}

/// A time in which every other process in the sandbox is stopped.
struct Pause {
    /// The processes that had stopped before it.
    stopped_before: Vec<Pid>,
    holds: Holds,
}

impl Pause {
    /// Stops every other process, or fails with the answer for Halter when one did not stop in time
    /// or can't be held, and when another of the `requests` waits. Then all go on.
    fn begin(requests: &Requests) -> Result<Pause, PauseAnswer> {
        // This runs in its own process, outside the clock Halter passes around.
        let end = Instant::now() + PAUSE_LIMIT;
        let seen = others().map_err(|_| PauseAnswer::NotPaused)?;
        let stopped = seen
            .into_iter()
            .filter(|other| other.state == State::Stopped);
        let stopped_before: Vec<Pid> = stopped.map(|other| other.pid).collect();
        let mut time = FIRST_TRY;
        while Instant::now() < end && !requests.is_waiting() {
            let mut pause = Pause {
                stopped_before: stopped_before.clone(),
                holds: Holds::default(),
            };
            let stopped = pause.stop_everything(end.min(Instant::now() + time), requests);
            if stopped == PauseAnswer::Paused {
                return Ok(pause);
            }
            pause.end();
            if stopped == PauseAnswer::CannotBeHeld {
                return Err(stopped);
            }
            // A process that starts another with `vfork` stops only once that one runs its program,
            // which it never does when it was stopped first. So they get time to go on before the
            // next try, and more each time.
            thread::sleep(time / 4);
            time *= 2;
        }
        Err(PauseAnswer::NotPaused)
    }

    /// Stops every other process, and gives the answer for Halter: whether they all did before
    /// `end` and before another of the `requests` came, or why not.
    fn stop_everything(&mut self, end: Instant, requests: &Requests) -> PauseAnswer {
        let mut seen_still = None;
        let mut answer = PauseAnswer::NotPaused;
        while Instant::now() < end && !requests.is_waiting() {
            // One that can't be seen may run.
            let kept = others().map(|now| {
                if now.iter().any(|other| other.state == State::Running) {
                    stop_all(&now);
                    (Kept::NotYet, now)
                } else {
                    (self.holds.keep_stopped(&now), now)
                }
            });
            answer = PauseAnswer::NotPaused;
            match kept {
                // A process that one of them was starting may have been passed over, so a second
                // look has to see the same ones.
                Ok((Kept::All, now)) => {
                    if seen_still.replace(now.clone()) == Some(now) {
                        return PauseAnswer::Paused;
                    }
                    continue;
                }
                #[cfg(target_os = "linux")]
                Ok((Kept::Refused, _)) => answer = PauseAnswer::CannotBeHeld,
                Ok((Kept::NotYet, _)) | Err(_) => {}
            }
            seen_still = None;
            thread::sleep(BETWEEN_LOOKS);
        }
        answer
    }

    /// Lets every other process go on but those that had stopped before.
    fn end(mut self) {
        self.holds.let_go();
        if let Ok(others) = others() {
            for other in others {
                if !self.stopped_before.contains(&other.pid) {
                    signal(other.pid, Signal::SIGCONT);
                }
            }
        } else {
            signal(EVERY_PROCESS, Signal::SIGCONT);
            for &pid in &self.stopped_before {
                signal(pid, Signal::SIGSTOP);
            }
        }
        self.holds.let_go_of_the_rest();
    }
}

/// Whether nothing can wake the stopped processes.
enum Kept {
    /// Nothing can.
    All,
    /// Something may still, so they need another look.
    NotYet,
    /// The system does not let this process make sure of it.
    #[cfg(target_os = "linux")]
    Refused,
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

#[cfg(test)]
mod tests {
    use std::io;
    use std::os::fd::OwnedFd;

    use super::*;

    /// Long enough that a test which waits for all of it is seen to hang.
    const LONG: Duration = Duration::from_secs(1000);

    /// Requests in this phase, and the end of the pipe that Halter has.
    fn requests(phase: Phase) -> (Requests, File) {
        let (pipe, halter) = io::pipe().unwrap();
        let requests = Requests {
            pipe: File::from(OwnedFd::from(pipe)),
            phase: Mutex::new(phase),
        };
        (requests, File::from(OwnedFd::from(halter)))
    }

    #[test]
    fn a_pause_that_halter_did_not_end_is_kept() {
        let (requests, _halter) = requests(Phase::On);

        assert!(requests.keep_everything_paused(LONG));
    }

    #[test]
    fn a_pause_that_halter_asked_to_end_is_not_kept_though_nobody_has_read_that_yet() {
        let (requests, mut halter) = requests(Phase::On);
        halter.write_all(&[GO_ON]).unwrap();

        assert!(!requests.keep_everything_paused(Duration::ZERO));
        thread::scope(|threads| {
            let kept = threads.spawn(|| requests.keep_everything_paused(LONG));
            assert_eq!(requests.next(), Some(GO_ON));
            *requests.phase() = Phase::Off;
            assert!(!kept.join().unwrap());
        });
    }

    #[test]
    fn a_pause_that_begins_or_ends_is_waited_for_up_to_the_limit() {
        let (requests, _halter) = requests(Phase::Changing);

        assert!(!requests.keep_everything_paused(Duration::ZERO));
        thread::scope(|threads| {
            let kept = threads.spawn(|| requests.keep_everything_paused(LONG));
            *requests.phase() = Phase::On;
            assert!(kept.join().unwrap());
        });
    }

    #[test]
    fn a_request_changes_the_phase_as_it_is_read() {
        let (requests, mut halter) = requests(Phase::On);
        halter.write_all(&[GO_ON]).unwrap();
        assert!(requests.is_waiting());

        assert_eq!(requests.next(), Some(GO_ON));

        assert!(*requests.phase() == Phase::Changing);
        assert!(!requests.is_waiting());
        drop(halter);
        assert!(requests.is_waiting());
        assert_eq!(requests.next(), None);
    }
}
