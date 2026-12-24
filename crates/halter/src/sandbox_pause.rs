//! Stops and restarts everything in a job's sandbox from inside, when Halter asks.
//!
//! Halter does this around a command that nothing may change a file under. A process counts as
//! stopped only once each of its threads is, and only if nothing it arranged before can wake it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::mem;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
use std::os::fd::{AsFd, RawFd};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use clap::Args;
use halter_core::sandbox::pause_pipes::{
    GO_ON, LOOK, LOOKED, MOVED, PAUSE, PAUSE_LIMIT, PauseAnswer,
};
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
pub(crate) use linux::Processes;
#[cfg(target_os = "linux")]
use linux::{Holds, Watch};
#[cfg(target_os = "macos")]
use macos::{Holds, Watch};
#[cfg(target_os = "macos")]
pub(crate) use macos::{ListNumbers, Processes};

/// What stands for every process a signal can reach.
const EVERY_PROCESS: Pid = Pid::from_raw(-1);

/// How long to wait between two looks at processes that have not stopped yet.
const BETWEEN_LOOKS: Duration = Duration::from_millis(1);

/// How long the first try to stop everything may take. Each later one gets twice as long.
const FIRST_TRY: Duration = Duration::from_millis(50);

/// How many looks each try takes at least, however long they last: one that finds what runs, one
/// that finds it stopped, one that finds the same again, and one more.
const LEAST_LOOKS: u32 = 4;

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
pub(crate) struct PausePipes(Arc<Line>);

/// What Halter asks for, how far that is done, and what it is told.
pub(crate) struct Line {
    requests: File,
    answers: File,
    // Held from the reading of a request until what it changes shows here. So whoever holds it sees
    // each request either in the pipe or in this. Whatever Halter is told is written under it too.
    phase: Mutex<Phase>,
}

/// Where the pauses stand.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Everything runs.
    Off,
    /// A pause begins or ends.
    Changing,
    /// Everything else in the sandbox is stopped.
    On {
        /// Whether bash was among it, and had not ended before.
        bash_was_held: bool,
        /// Whether Halter was told that something moved.
        move_is_told: bool,
    },
}

impl Line {
    /// Waits for the next request, or gives none once Halter has closed the pipe or a program in the
    /// sandbox has taken away what this process needs to wait for it.
    fn next(&self) -> Option<u8> {
        while let Err(error) = self.wait_for_request(PollTimeout::NONE) {
            if error != Errno::EINTR {
                return None;
            }
        }
        let mut phase = self.phase();
        let mut request = [0];
        (&self.requests).read_exact(&mut request).ok()?;
        if matches!(request[0], PAUSE | GO_ON) {
            *phase = Phase::Changing;
        }
        Some(request[0])
    }

    /// Whether Halter has asked for something that nobody has read, or has closed the pipe.
    fn has_request(&self) -> bool {
        self.wait_for_request(PollTimeout::ZERO) == Ok(true)
    }

    /// Waits for a request or the end of the pipe, for at most `time`, and says whether one is there.
    fn wait_for_request(&self, time: PollTimeout) -> Result<bool, Errno> {
        Ok(poll(&mut [self.request_to_poll()], time)? > 0)
    }

    /// Does `look` while everything runs, and gives nothing when it is paused or this process ends
    /// since bash did. No pause begins or ends before `look` is over. It never waits for one.
    #[cfg(target_os = "linux")]
    pub(crate) fn while_all_runs<T>(&self, look: impl FnOnce() -> T) -> Option<T> {
        // It is held for good while this process ends.
        let phase = self.phase.try_lock().ok()?;
        (*phase == Phase::Off).then(look)
    }

    fn request_to_poll(&self) -> PollFd<'_> {
        PollFd::new(self.requests.as_fd(), PollFlags::POLLIN)
    }

    fn phase(&self) -> MutexGuard<'_, Phase> {
        // The phase is one value, so one a panicking thread left poisoned is still sound.
        self.phase.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers a request for a pause, which leaves everything as `phase` says. Returns false when
    /// Halter reads no more.
    fn answer(&self, answer: PauseAnswer, phase: Phase) -> bool {
        let mut current = self.phase();
        *current = phase;
        (&self.answers).write_all(&[answer.byte()]).is_ok()
    }

    /// Tells Halter that something moved in a pause, once, and not when it has asked for something
    /// else meanwhile.
    fn tell_of_a_move(&self) {
        self.tell_of_a_move_in(&mut self.phase());
    }

    /// Tells Halter that the look it asked for is over. Returns false when Halter reads no more.
    fn tell_of_a_look(&self) -> bool {
        let _phase = self.phase();
        (&self.answers).write_all(&[LOOKED]).is_ok()
    }

    fn tell_of_a_move_in(&self, phase: &mut Phase) {
        if let Phase::On { move_is_told, .. } = phase
            && !*move_is_told
            && !self.has_request()
        {
            *move_is_told = true;
            // Nobody is left to tell when Halter has gone.
            let _ = (&self.answers).write_all(&[MOVED]);
        }
    }

    /// Ends all talk over the pipes, since this process ends because bash did. Halter hears of it
    /// when that was in a pause, unless bash had ended before it. Returns whether there is a pause.
    pub(crate) fn close_since_bash_ended(&self) -> bool {
        let mut phase = self.phase();
        let bash_was_held = match *phase {
            Phase::Off | Phase::Changing => None,
            Phase::On { bash_was_held, .. } => Some(bash_was_held),
        };
        if bash_was_held == Some(true) {
            self.tell_of_a_move_in(&mut phase);
        }
        // Kept, so that no pause counts as begun while this process ends.
        mem::forget(phase);
        bash_was_held.is_some()
    }

    /// Whether everything is paused and Halter has not asked for the end of that. Then all talk over
    /// the pipes ends, since what is stopped now moves for that reason. A pause that is beginning or
    /// ending gets `limit` to do so first.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn close_if_paused(&self, limit: Duration) -> bool {
        // This runs in its own process, outside the clock Halter passes around.
        let end = Instant::now() + limit;
        loop {
            let phase = self.phase();
            match *phase {
                Phase::Off => return false,
                Phase::On { .. } if !self.has_request() => {
                    mem::forget(phase);
                    return true;
                }
                Phase::On { .. } | Phase::Changing => {}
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
        Ok(Some(PausePipes(Arc::new(Line {
            requests: take_pipe(requests, OpenOptions::new().read(true))?,
            answers: take_pipe(answers, OpenOptions::new().write(true))?,
            phase: Mutex::new(Phase::Off),
        }))))
    }
}

impl PausePipes {
    /// The numbers of the open files.
    #[cfg(target_os = "linux")]
    pub(crate) fn numbers(&self) -> [RawFd; 2] {
        [self.0.requests.as_raw_fd(), self.0.answers.as_raw_fd()]
    }

    /// The same pipes, for the parts of this process that end the sandbox.
    pub(crate) fn line(&self) -> Arc<Line> {
        Arc::clone(&self.0)
    }

    /// Does what Halter asks for over the pipes until it closes them. Then everything goes on. Halter
    /// hears of it when something moves in a pause. The process with the number `bash` runs the
    /// command, and `processes` finds the others.
    pub(crate) fn serve(self, bash: u32, mut processes: Processes) {
        let bash = Pid::from_raw(bash.cast_signed());
        let line = &self.0;
        let mut pause: Option<Pause> = None;
        loop {
            if let Some(pause) = &pause
                && pause.moves_before_a_request(line)
            {
                line.tell_of_a_move();
            }
            let Some(request) = line.next() else {
                break;
            };
            match request {
                PAUSE => {
                    end(pause.take(), &mut processes);
                    let is_heard = match Pause::begin(line, &mut processes) {
                        Ok(begun) => {
                            let bash_was_held = begun.stopped.iter().any(|other| other.pid == bash);
                            pause = Some(begun);
                            let on = Phase::On {
                                bash_was_held,
                                move_is_told: false,
                            };
                            line.answer(PauseAnswer::Paused, on)
                        }
                        Err(why_not) => line.answer(why_not, Phase::Off),
                    };
                    if !is_heard {
                        break;
                    }
                }
                LOOK => {
                    if !look(line, pause.as_ref()) {
                        break;
                    }
                }
                GO_ON => {
                    end(pause.take(), &mut processes);
                    *line.phase() = Phase::Off;
                }
                _ => {}
            }
        }
        end(pause, &mut processes);
        *line.phase() = Phase::Off;
    }
}

/// Tells Halter whether something in `pause` has moved, and that this look is over. Returns false
/// when Halter reads no more.
fn look(line: &Line, pause: Option<&Pause>) -> bool {
    if pause.is_some_and(Pause::has_moved) {
        line.tell_of_a_move();
    }
    line.tell_of_a_look()
}

/// Ends `pause`, if there is one.
fn end(pause: Option<Pause>, processes: &mut Processes) {
    if let Some(pause) = pause {
        pause.end(processes);
    }
}

/// A time in which every other process in the sandbox is stopped.
struct Pause {
    /// The processes that had stopped before it.
    stopped_before: Vec<Pid>,
    /// All that are stopped now that it has begun.
    stopped: Vec<Other>,
    holds: Holds,
    /// Tells when one of them moves.
    watch: Option<Watch>,
}

impl Pause {
    /// Stops every other process, or fails with the answer for Halter when one did not stop in time
    /// or can't be held, and when another request comes over `line`. Then all go on.
    fn begin(line: &Line, processes: &mut Processes) -> Result<Pause, PauseAnswer> {
        // This runs in its own process, outside the clock Halter passes around.
        let end = Instant::now() + PAUSE_LIMIT;
        let seen = first_look(line, processes, end).ok_or(PauseAnswer::NotPaused)?;
        let stopped = seen
            .into_iter()
            .filter(|other| other.state == State::Stopped);
        let stopped_before: Vec<Pid> = stopped.map(|other| other.pid).collect();
        let mut time = FIRST_TRY;
        while Instant::now() < end && !line.has_request() {
            let mut pause = Pause {
                stopped_before: stopped_before.clone(),
                stopped: Vec::new(),
                holds: Holds::default(),
                watch: None,
            };
            let stopped = pause.stop_everything(line, processes, Instant::now() + time, end);
            if stopped == PauseAnswer::Paused {
                return Ok(pause);
            }
            pause.end(processes);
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

    /// Stops every other process, and gives the answer for Halter: whether they all did in this try
    /// and before another request came over `line`, or why not. The try lasts until `end_of_try` and
    /// for [`LEAST_LOOKS`], but never beyond `end`.
    fn stop_everything(
        &mut self,
        line: &Line,
        processes: &mut Processes,
        end_of_try: Instant,
        end: Instant,
    ) -> PauseAnswer {
        let mut seen_still = None;
        let mut answer = PauseAnswer::NotPaused;
        let mut looks = 0;
        while (Instant::now() < end_of_try || looks < LEAST_LOOKS)
            && Instant::now() < end
            && !line.has_request()
        {
            looks += 1;
            // One that can't be seen may run.
            let kept = processes.others(line, end).map(|now| {
                if now.iter().any(|other| other.state == State::Running) {
                    processes.stop_all(&now);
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
                    // Another process may have woken one while the rest were looked at.
                    if seen_still.as_ref() == Some(&now) && !self.has_moved() {
                        self.stopped = now;
                        return PauseAnswer::Paused;
                    }
                    // From here on none can end unseen.
                    self.watch = Watch::new(&now).ok();
                    if self.watch.is_some() {
                        seen_still = Some(now);
                        continue;
                    }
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

    /// Waits until Halter asks for something over `line`, and returns true when one of the stopped
    /// processes moved before that.
    fn moves_before_a_request(&self, line: &Line) -> bool {
        self.watch.as_ref().is_some_and(|watch| watch.waits(line))
    }

    /// Whether one of the stopped processes has moved.
    fn has_moved(&self) -> bool {
        self.watch.as_ref().is_some_and(Watch::has_moved)
    }

    /// Lets every other process go on but those that had stopped before.
    fn end(mut self, processes: &mut Processes) {
        self.holds.let_go();
        if let Ok(stopped) = processes.stopped_now() {
            for pid in stopped {
                if !self.stopped_before.contains(&pid) {
                    signal(pid, Signal::SIGCONT);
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

/// Every other process in the sandbox. A look that fails is taken again, and there is none at all
/// when `end` or another request over `line` comes first.
fn first_look(line: &Line, processes: &mut Processes, end: Instant) -> Option<Vec<Other>> {
    while Instant::now() < end && !line.has_request() {
        if let Ok(others) = processes.others(line, end) {
            return Some(others);
        }
        thread::sleep(BETWEEN_LOOKS);
    }
    None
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
    /// How many system calls it has made. One that ran and stopped again in between made more, since
    /// it takes one to start, wake or stop a process.
    #[cfg(target_os = "macos")]
    system_calls: i32,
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
pub(crate) mod tests {
    use std::io::{self, PipeReader, PipeWriter};
    use std::os::fd::OwnedFd;
    use std::process::Command;

    use super::*;

    /// Long enough that a test which waits for all of it is seen to hang.
    const LONG: Duration = Duration::from_secs(1000);

    /// A pause in which bash is stopped with the rest.
    pub(crate) const HELD: Phase = Phase::On {
        bash_was_held: true,
        move_is_told: false,
    };

    /// A line in this phase, and Halter's ends of its pipes.
    pub(crate) fn line(phase: Phase) -> (Line, PipeWriter, PipeReader) {
        let (requests, halter) = io::pipe().unwrap();
        let (answers, inside) = io::pipe().unwrap();
        let line = Line {
            requests: File::from(OwnedFd::from(requests)),
            answers: File::from(OwnedFd::from(inside)),
            phase: Mutex::new(phase),
        };
        (line, halter, answers)
    }

    /// All that Halter reads once `line` is closed.
    fn told(line: Line, mut answers: PipeReader) -> Vec<u8> {
        drop(line);
        let mut told = Vec::new();
        answers.read_to_end(&mut told).unwrap();
        told
    }

    #[test]
    fn a_look_tells_of_a_process_that_ended_before_it() {
        let (line, _halter, answers) = line(HELD);
        let mut child = Command::new("sleep").arg("1000").spawn().unwrap();
        let pid = Pid::from_raw(child.id().cast_signed());
        let watch = Watch::new(&[Other {
            pid,
            state: State::Stopped,
            #[cfg(target_os = "macos")]
            system_calls: 0,
        }]);
        child.kill().unwrap();
        child.wait().unwrap();
        let pause = Pause {
            stopped_before: Vec::new(),
            stopped: Vec::new(),
            holds: Holds::default(),
            watch: Some(watch.unwrap()),
        };

        assert!(look(&line, Some(&pause)));
        assert!(look(&line, None));
        assert_eq!(told(line, answers), [MOVED, LOOKED, LOOKED]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_look_while_all_runs_is_over_before_a_pause_begins() {
        let (runs, mut halter, _answers) = line(Phase::Off);
        halter.write_all(&[PAUSE]).unwrap();
        let has_begun = || runs.phase.try_lock().is_ok();

        assert_eq!(runs.while_all_runs(has_begun), Some(false));
        assert_eq!(runs.next(), Some(PAUSE));
        assert_eq!(runs.while_all_runs(has_begun), None);
        let (paused, _halter, _answers) = line(HELD);
        assert_eq!(paused.while_all_runs(|| ()), None);
    }

    #[test]
    fn a_pause_that_halter_did_not_end_is_kept() {
        let (line, _halter, _answers) = line(HELD);

        assert!(line.close_if_paused(LONG));
    }

    #[test]
    fn a_pause_that_halter_asked_to_end_is_not_kept_though_nobody_has_read_that_yet() {
        let (line, mut halter, _answers) = line(HELD);
        halter.write_all(&[GO_ON]).unwrap();

        assert!(!line.close_if_paused(Duration::ZERO));
        thread::scope(|threads| {
            let kept = threads.spawn(|| line.close_if_paused(LONG));
            assert_eq!(line.next(), Some(GO_ON));
            *line.phase() = Phase::Off;
            assert!(!kept.join().unwrap());
        });
    }

    #[test]
    fn a_pause_that_begins_or_ends_is_waited_for_up_to_the_limit() {
        let (line, _halter, _answers) = line(Phase::Changing);

        let short = Duration::from_millis(5);
        let began = Instant::now();
        assert!(!line.close_if_paused(short));
        assert!(began.elapsed() >= short);
        thread::scope(|threads| {
            let kept = threads.spawn(|| line.close_if_paused(LONG));
            *line.phase() = HELD;
            assert!(kept.join().unwrap());
        });
    }

    #[test]
    fn a_request_changes_the_phase_as_it_is_read() {
        let (line, mut halter, _answers) = line(HELD);
        halter.write_all(&[GO_ON]).unwrap();
        assert!(line.has_request());

        assert_eq!(line.next(), Some(GO_ON));

        assert!(*line.phase() == Phase::Changing);
        assert!(!line.has_request());
        drop(halter);
        assert_eq!(line.next(), None);
        assert!(line.has_request());
    }

    #[test]
    fn halter_hears_of_a_move_only_in_a_pause_that_it_has_not_asked_to_end() {
        for (phase, asked, told_of) in [
            (HELD, false, true),
            (HELD, true, false),
            (Phase::Changing, false, false),
            (Phase::Off, false, false),
        ] {
            let (line, mut halter, answers) = line(phase);
            if asked {
                halter.write_all(&[GO_ON]).unwrap();
            }
            line.tell_of_a_move();
            // It says so once, though everything ends after it.
            line.tell_of_a_move();
            line.close_since_bash_ended();
            assert_eq!(told(line, answers) == [MOVED], told_of);
        }
    }

    #[test]
    fn no_pause_counts_as_begun_once_bash_has_ended() {
        for (phase, was_paused, moved) in [
            (HELD, true, true),
            (
                Phase::On {
                    bash_was_held: false,
                    move_is_told: false,
                },
                true,
                false,
            ),
            (Phase::Changing, false, false),
            (Phase::Off, false, false),
        ] {
            let (line, _halter, answers) = line(phase);
            assert_eq!(line.close_since_bash_ended(), was_paused);
            assert!(line.phase.try_lock().is_err());
            assert_eq!(told(line, answers) == [MOVED], moved);
        }
    }
}
