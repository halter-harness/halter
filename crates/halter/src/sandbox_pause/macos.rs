//! The processes of a macOS sandbox, found among all of the computer's, which Halter lists.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::mem;
use std::os::fd::{AsFd, RawFd};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::thread;
use std::time::{Duration, Instant};

use clap::Args;
use halter_core::sandbox::process_lists::{ProcessList, read_list};
use nix::errno::Errno;
use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use proc_pidinfo::{ProcBSDShortInfo, ProcTaskInfo, proc_pidinfo};

use super::{Kept, Line, Other, State, signal};
use crate::inherited_files::take_pipe;

/// The highest number macOS gives a process. After it the lowest free ones come again.
const LAST_PID: u32 = 99_999;

/// More processes than a Mac starts in a millisecond. One with 18 cores that had other work too
/// started 12. It is less than what is asked for in a millisecond while many jobs pause at once, since
/// the search would otherwise go through all numbers.
const STARTS_IN_A_MS: u128 = 40;

/// How many milliseconds to wait between two looks at processes that should stay stopped.
const BETWEEN_WATCHES: u8 = 10;

/// How long to wait for killed processes when none goes and none comes, before all are searched for
/// again.
const NOTHING_CHANGES: Duration = Duration::from_millis(10);

/// How long to wait between two tries to get the pipes for the lists.
const BETWEEN_TRIES: Duration = Duration::from_millis(1);

/// What macOS calls a process that a signal or a debugger stopped, `SSTOP` in its own headers.
const STOPPED: u32 = 4;

/// The pipes over which Halter gives the numbers of all processes on this computer.
#[derive(Clone, Copy, Args)]
pub(crate) struct ListNumbers {
    /// The file number of the pipe on which to ask for them.
    #[arg(long, value_name = "FD", requires = "process_lists_fd")]
    process_asks_fd: Option<RawFd>,
    /// The file number of the pipe that they come on.
    #[arg(long, value_name = "FD", requires = "process_asks_fd")]
    process_lists_fd: Option<RawFd>,
}

/// Finds and stops the other processes in the sandbox.
///
/// The sandbox lets this process signal only those in the same one, so a process that takes a signal
/// is one of them. The system's list of all processes stays closed to it, so Halter reads that list.
pub(crate) struct Processes {
    lists: Arc<Mutex<ListPipes>>,
    /// The process that read the last list in this pause, and when that was asked for.
    last_reader: Option<(u32, Instant)>,
    /// Those that were sent `SIGSTOP` since the last pause ended.
    stopped: Vec<Pid>,
}

/// The open pipes for the lists.
struct ListPipes {
    asks: File,
    lists: File,
    /// The last ask. A list says which one it is for, so one that nobody waited for is told from the
    /// next.
    ask: u8,
}

impl ListNumbers {
    /// Opens the pipes as files that no started program inherits, or gives none when Halter named
    /// none.
    pub(crate) fn take(self) -> Result<Option<Processes>, String> {
        let (Some(asks), Some(lists)) = (self.process_asks_fd, self.process_lists_fd) else {
            return Ok(None);
        };
        Ok(Some(Processes::over(ListPipes {
            asks: take_pipe(asks, OpenOptions::new().write(true))?,
            lists: take_pipe(lists, OpenOptions::new().read(true))?,
            ask: 0,
        })))
    }
}

impl Processes {
    fn over(pipes: ListPipes) -> Processes {
        Processes {
            lists: Arc::new(Mutex::new(pipes)),
            last_reader: None,
            stopped: Vec::new(),
        }
    }

    /// The same, for another part of this process.
    pub(crate) fn for_another_part(&self) -> Processes {
        Processes {
            lists: Arc::clone(&self.lists),
            last_reader: None,
            stopped: Vec::new(),
        }
    }

    /// Every process in the sandbox that has not ended, but this one. Fails when Halter asks for
    /// something else over `line` first, or when the list or the look at each process takes until `end`.
    pub(super) fn others(&mut self, line: &Line, end: Instant) -> io::Result<Vec<Other>> {
        self.others_unless_asked(Some(line), end)
    }

    /// The same, but without a `line` nothing that Halter asks for ends it.
    fn others_unless_asked(&mut self, line: Option<&Line>, end: Instant) -> io::Result<Vec<Other>> {
        // This runs in its own process, outside the clock Halter passes around.
        let asked = Instant::now();
        let ProcessList { reader, numbers } = self.lists_before(end)?.every_process(line, end)?;
        let me = Pid::this().as_raw().cast_unsigned();
        if !numbers.contains(&me) {
            return Err(ErrorKind::InvalidData.into());
        }
        // 0 and the numbers above stand for groups of processes, or for none.
        let numbers = numbers
            .into_iter()
            .filter(|number| (1..=LAST_PID).contains(number));
        let pids = numbers.map(|number| Pid::from_raw(number.cast_signed()));
        let mut others: Vec<Other> = pids.filter_map(look_inside).collect();
        // A list leaves out a process that is still being made, though it has its number already. So
        // this goes back to the list before, and a pause takes two looks.
        let last_reader = self.last_reader.replace((reader, asked));
        let last_reader = last_reader.unwrap_or((reader, asked));
        for other in started_since(last_reader, end) {
            if !others.iter().any(|seen| seen.pid == other.pid) {
                others.push(other);
            }
        }
        if Instant::now() >= end {
            return Err(ErrorKind::TimedOut.into());
        }
        others.sort_unstable_by_key(|other| other.pid);
        Ok(others)
    }

    /// The pipes, once no other part of this process waits for a list. Fails when one still does at
    /// `end`.
    fn lists_before(&self, end: Instant) -> io::Result<MutexGuard<'_, ListPipes>> {
        loop {
            match self.lists.try_lock() {
                Ok(lists) => return Ok(lists),
                // The number in it only tells the lists apart, so one from a thread that panicked is
                // sound.
                Err(TryLockError::Poisoned(lists)) => return Ok(lists.into_inner()),
                // This runs in its own process, outside the clock Halter passes around.
                Err(TryLockError::WouldBlock) if Instant::now() >= end => {
                    return Err(ErrorKind::TimedOut.into());
                }
                Err(TryLockError::WouldBlock) => thread::sleep(BETWEEN_TRIES),
            }
        }
    }

    /// Stops each of `seen` that runs. One signal to all of them would stop this process too.
    pub(super) fn stop_all(&mut self, seen: &[Other]) {
        for other in seen.iter().filter(|other| other.state == State::Running) {
            self.stopped.push(other.pid);
            signal(other.pid, Signal::SIGSTOP);
        }
    }

    /// Kills every other process in the sandbox until two searches in a row find none, or until `end`.
    /// The caller has made sure that this process's signals can't leave the sandbox. Halter still gives
    /// lists while it waits for the end of a job. Without them, this takes until `end`.
    ///
    /// One signal to all of them would end this process too, and it misses a process that is just being
    /// made. A program that starts its successor and ends, again and again, could so outlive it.
    pub(crate) fn kill_all(mut self, end: Instant) {
        let mut found_none = false;
        loop {
            // This runs in its own process, outside the clock Halter passes around.
            let began = Instant::now();
            if began >= end {
                return;
            }
            // Half of the time is left for a search without a list.
            let Ok(all) = self.others_unless_asked(None, began + (end - began) / 2) else {
                return kill_without_a_list(end);
            };
            let mut left = kill_each(&all);
            // A search can miss a process that is still being made.
            if left.is_empty() && found_none {
                return;
            }
            found_none = left.is_empty();
            // What starts from now on gets the numbers after the reader's.
            if let Some(reader) = self.last_reader.filter(|_| !found_none) {
                follow_the_killed(&mut left, reader, end);
            }
        }
    }

    /// The processes that this one has stopped since the last pause ended.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "on Linux the list can fail to be read, and both have one caller"
    )]
    pub(super) fn stopped_now(&mut self) -> io::Result<Vec<Pid>> {
        self.last_reader = None;
        Ok(mem::take(&mut self.stopped))
    }
}

impl ListPipes {
    /// The processes of this computer, read after this was called. Fails when none came until `end`, or
    /// when Halter asks for something over `line` first.
    fn every_process(&mut self, line: Option<&Line>, end: Instant) -> io::Result<ProcessList> {
        self.ask = self.ask.wrapping_add(1);
        self.asks.write_all(&[self.ask])?;
        loop {
            // This runs in its own process, outside the clock Halter passes around.
            let left = end.saturating_duration_since(Instant::now());
            let left = PollTimeout::try_from(left).unwrap_or(PollTimeout::MAX);
            let list = PollFd::new(self.lists.as_fd(), PollFlags::POLLIN);
            let mut waits = vec![list];
            waits.extend(line.map(Line::request_to_poll));
            match poll(&mut waits, left) {
                Ok(0) => return Err(ErrorKind::TimedOut.into()),
                Err(Errno::EINTR) => continue,
                Err(error) => return Err(error.into()),
                Ok(_) => {}
            }
            if waits[1..].iter().any(|line| line.any() != Some(false)) {
                return Err(ErrorKind::Interrupted.into());
            }
            // Halter writes a list without a break once it has begun.
            let (ask, processes) = read_list(&self.lists)?;
            if ask == self.ask {
                return Ok(processes);
            }
        }
    }
}

/// The newest process that is known of, whose successors have the numbers after its own.
#[derive(Clone, Copy)]
struct Newest {
    number: u32,
    /// A moment at which it was there.
    then: Instant,
}

impl Newest {
    fn known((number, then): (u32, Instant)) -> Newest {
        Newest { number, then }
    }

    /// Whether macOS can have given out `count` numbers since this one was there.
    fn has_up_to(self, count: u128) -> bool {
        count <= given_out_since(self.then)
    }

    /// Kills each process that started since this one, and gives them back. The last of them is the
    /// newest after that. It looks for none after `end`.
    ///
    /// A killed process first finishes the system call that it is in. So one that was starting another
    /// dies only once the other runs, which can do the same again. That one has to be killed before it
    /// gets to it, so each is killed as soon as it is found. This goes on after it, and asks for all
    /// numbers that were due before too, since many can lie between two processes of the sandbox.
    fn kill_successors(&mut self, end: Instant) -> Vec<Pid> {
        let first = *self;
        let mut killed = Vec::new();
        let mut before_this = 0;
        for (number, count) in numbers_after(first.number).zip(1..) {
            let is_due = first.has_up_to(count) || self.has_up_to(count - before_this);
            // This runs in its own process, outside the clock Halter passes around.
            if !is_due || Instant::now() >= end {
                break;
            }
            if let Some(other) = look_inside(Pid::from_raw(number.cast_signed())) {
                signal(other.pid, Signal::SIGKILL);
                killed.push(other.pid);
                *self = Newest::known((number, Instant::now()));
                before_this = count;
            }
        }
        killed
    }
}

/// Sends each of `seen` SIGKILL, and gives their numbers. All get it at one moment, since a stopped one
/// can run again when another ends, and one that can't end yet may wait for another.
fn kill_each(seen: &[Other]) -> Vec<Pid> {
    for other in seen {
        signal(other.pid, Signal::SIGKILL);
    }
    seen.iter().map(|other| other.pid).collect()
}

/// Kills what the killed processes in `left` were starting, until nothing has changed for a while or
/// until `end`. What starts from now on has a number after that of `newest`.
fn follow_the_killed(left: &mut Vec<Pid>, newest: (u32, Instant), end: Instant) {
    let mut newest = Newest::known(newest);
    // This runs in its own process, outside the clock Halter passes around.
    let mut last_change = Instant::now();
    while Instant::now() < end {
        // A busy computer can keep this process waiting for longer than that between two looks. So only
        // a look that began after it shows that nothing changed.
        let is_last_look = last_change.elapsed() >= NOTHING_CHANGES;
        let before = left.len();
        // What one that is gone was starting is there by now, so this comes first.
        left.retain(|pid| look_inside(*pid).is_some());
        let is_one_gone = left.len() < before;
        let successors = newest.kill_successors(end);
        if is_one_gone || !successors.is_empty() {
            last_change = Instant::now();
        } else if is_last_look {
            return;
        } else {
            thread::yield_now();
        }
        left.extend(successors);
    }
}

/// Kills every other process in the sandbox that asking for each number finds until `end`.
///
/// The first time, which takes half of the time at most, they all get it at one moment. After that, each
/// new one is killed as soon as it is found and followed from there. A program that always starts its
/// successor would be gone from its number once all the others were asked for.
fn kill_without_a_list(end: Instant) {
    // This runs in its own process, outside the clock Halter passes around.
    let now = Instant::now();
    let halfway = now + end.saturating_duration_since(now) / 2;
    let killed = kill_each(&look_for_every_other(halfway).collect::<Vec<_>>());
    while Instant::now() < end {
        // One that got the signal before may still be ending. What it was starting has its own number.
        for new in look_for_every_other(end).filter(|other| !killed.contains(&other.pid)) {
            signal(new.pid, Signal::SIGKILL);
            let newest = (new.pid.as_raw().unsigned_abs(), Instant::now());
            follow_the_killed(&mut vec![new.pid], newest, end);
        }
    }
}

/// Every other process in the sandbox, found by asking for each number there is until `end`.
///
/// Each new process gets the next free number, and this goes through them faster than programs can
/// start others. A process shows before the one that made it can end. So this overtakes a row of
/// programs that start one another, and finds one of them.
fn look_for_every_other(end: Instant) -> impl Iterator<Item = Other> {
    numbers_after(Pid::this().as_raw().unsigned_abs())
        // This runs in its own process, outside the clock Halter passes around.
        .take_while(move |_| Instant::now() < end)
        .filter_map(|number| look_inside(Pid::from_raw(number.cast_signed())))
}

/// All numbers that a process can have, in the order in which macOS gives them after `number`.
fn numbers_after(number: u32) -> impl Iterator<Item = u32> {
    (number + 1..=LAST_PID).chain(1..=number.min(LAST_PID))
}

/// What the process `pid` does when it is in the sandbox, has not ended and is not this one.
fn look_inside(pid: Pid) -> Option<Other> {
    if pid == Pid::this() || kill(pid, None).is_err() {
        return None;
    }
    let (seen, on_a_core) = look_at(pid)?;
    // It counts as stopped from the moment of the signal. A system call that it was in goes on until
    // it is done, and may still write a file or make a process.
    let state = if on_a_core {
        State::Running
    } else {
        seen.state
    };
    Some(Other { state, ..seen })
}

/// Those in the sandbox that started since the process `known` did, which was there at `then`. It asks
/// for none after `end`.
///
/// A program that starts its successor and ends, again and again, has a new number each time this
/// process can look. But each successor gets the next free one, so to ask for the numbers after
/// `known` one by one overtakes it. This asks for more of them than can have been given out by the time
/// it ends.
fn started_since((known, then): (u32, Instant), end: Instant) -> impl Iterator<Item = Other> {
    numbers_after(known)
        .zip(1..)
        // This runs in its own process, outside the clock Halter passes around.
        .take_while(move |&(_, count)| count <= given_out_since(then) && Instant::now() < end)
        .filter_map(|(number, _)| look_inside(Pid::from_raw(number.cast_signed())))
}

/// How many numbers macOS can have given out since `then`.
fn given_out_since(then: Instant) -> u128 {
    (then.elapsed().as_millis() + 1) * STARTS_IN_A_MS
}

/// Nothing can be held on macOS. A stopped process stays stopped there while nothing else in the
/// sandbox moves, unless it arranged for a signal before. [`Watch`] tells of that.
#[derive(Default)]
pub(super) struct Holds {}

impl Holds {
    /// They are all kept, as every process stays stopped without this.
    #[expect(
        clippy::unused_self,
        reason = "on Linux it notes what it holds, and both have one caller"
    )]
    pub(super) fn keep_stopped(&mut self, _stopped: &[Other]) -> Kept {
        Kept::All
    }

    /// Does nothing.
    #[expect(
        clippy::unused_self,
        reason = "on Linux it lets go of what it holds, and both have one caller"
    )]
    pub(super) fn let_go(&mut self) {}

    /// Does nothing.
    #[expect(
        clippy::unused_self,
        reason = "on Linux it lets go of what still ran before, and both have one caller"
    )]
    pub(super) fn let_go_of_the_rest(self) {}
}

/// Tells when a stopped process runs or ends.
pub(super) struct Watch(Vec<Other>);

impl Watch {
    /// Watches these processes, which are all stopped.
    #[expect(
        clippy::unnecessary_wraps,
        reason = "on Linux it can fail, and both have one caller"
    )]
    pub(super) fn new(others: &[Other]) -> io::Result<Watch> {
        Ok(Watch(others.to_vec()))
    }

    /// Waits until Halter asks for something over `line`, and returns true when one of the processes
    /// moved before that.
    pub(super) fn waits(&self, line: &Line) -> bool {
        while line.wait_for_request(BETWEEN_WATCHES.into()) != Ok(true) {
            if self.has_moved() {
                return true;
            }
        }
        false
    }

    /// Whether one of the processes is not stopped any more, or was not for a while. One whose
    /// system call ended meanwhile has not moved: it stops before it does anything else.
    pub(super) fn has_moved(&self) -> bool {
        self.0
            .iter()
            .any(|other| look_at(other.pid).is_none_or(|(now, _)| now != *other))
    }
}

/// What the process `pid` does, and whether one of its threads is on a core or waits for one. None
/// when it has ended and nobody has asked how.
fn look_at(pid: Pid) -> Option<(Other, bool)> {
    let number = proc_pidinfo::Pid(pid.as_raw().unsigned_abs());
    let state = match proc_pidinfo::<ProcBSDShortInfo>(number) {
        Ok(Some(info)) if info.pbsi_status == STOPPED => State::Stopped,
        // The library leaves the reason in the thread's last error.
        Ok(None) if Errno::last() == Errno::ESRCH => return None,
        // One that can't be seen may run.
        Ok(_) | Err(_) => State::Running,
    };
    let (state, system_calls, on_a_core) = match proc_pidinfo::<ProcTaskInfo>(number) {
        Ok(Some(info)) => (state, info.pti_syscalls_unix, info.pti_numrunning > 0),
        Ok(None) | Err(_) => (State::Running, 0, true),
    };
    let other = Other {
        pid,
        state,
        system_calls,
    };
    Some((other, on_a_core))
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::os::fd::OwnedFd;
    use std::process::Command;

    use nix::sys::wait::{WaitPidFlag, waitpid};

    use super::super::{Phase, first_look, tests::line};
    use super::*;

    /// The bytes of a list that Halter gives for `ask`, which the process `reader` read.
    fn list(ask: u8, reader: u32, numbers: &[u32]) -> Vec<u8> {
        let count = u32::try_from(numbers.len()).unwrap();
        let numbers = [reader, count].into_iter().chain(numbers.iter().copied());
        let bytes = numbers.flat_map(u32::to_ne_bytes);
        [ask].into_iter().chain(bytes).collect()
    }

    /// What finds the processes, and Halter's ends of those.
    fn processes() -> (Processes, io::PipeReader, io::PipeWriter) {
        let (halter_reads, asks) = io::pipe().unwrap();
        let (lists, halter_writes) = io::pipe().unwrap();
        let processes = Processes::over(ListPipes {
            asks: File::from(OwnedFd::from(asks)),
            lists: File::from(OwnedFd::from(lists)),
            ask: 0,
        });
        (processes, halter_reads, halter_writes)
    }

    #[test]
    fn a_look_is_taken_again_until_there_is_a_list_for_it() {
        let (line, _halter, _answers) = line(Phase::Changing);
        let (mut processes, mut asks, mut lists) = processes();
        let mut child = Command::new("sleep").arg("1000").spawn().unwrap();
        let (me, sleeps) = (std::process::id(), child.id());
        let halter = thread::spawn(move || {
            let mut asked = [0];
            asks.read_exact(&mut asked).unwrap();
            let first = asked[0];
            lists.write_all(&list(first, 0, &[])).unwrap();
            asks.read_exact(&mut asked).unwrap();
            // What was meant for the look before says nothing about this one.
            lists.write_all(&list(first, me, &[me])).unwrap();
            lists
                .write_all(&list(asked[0], sleeps, &[me, sleeps]))
                .unwrap();
            asks
        });

        let end = Instant::now() + Duration::from_secs(1000);
        let seen = first_look(&line, &mut processes, end);
        child.kill().unwrap();
        child.wait().unwrap();
        halter.join().unwrap();

        // Other tests start processes too.
        let seen: Vec<_> = seen.unwrap().iter().map(|other| other.pid).collect();
        assert!(seen.contains(&Pid::from_raw(sleeps.cast_signed())));
    }

    #[test]
    fn a_process_that_started_after_the_list_is_found() {
        let (line, _halter, _answers) = line(Phase::Changing);
        let (mut processes, mut asks, mut lists) = processes();
        let mut child = Command::new("sleep").arg("1000").spawn().unwrap();
        let sleeps = child.id();
        let halter = thread::spawn(move || {
            let mut asked = [0];
            asks.read_exact(&mut asked).unwrap();
            let me = std::process::id();
            // The first list was read just before the child started, and the second one after it.
            for reader in [sleeps - 1, sleeps + 1] {
                lists.write_all(&list(asked[0], reader, &[me])).unwrap();
                asks.read_exact(&mut asked).ok();
            }
        });

        let end = Instant::now() + Duration::from_secs(1000);
        let first = processes.others(&line, end);
        let second = processes.others(&line, end);
        drop(processes);
        child.kill().unwrap();
        child.wait().unwrap();
        halter.join().unwrap();

        let started = Pid::from_raw(sleeps.cast_signed());
        for seen in [first, second] {
            assert!(seen.unwrap().iter().any(|other| other.pid == started));
        }
    }

    #[test]
    fn a_process_that_ran_and_stopped_again_has_moved() {
        let script = "kill -STOP $$; kill -STOP $$";
        let mut child = Command::new("sh").args(["-c", script]).spawn().unwrap();
        let pid = Pid::from_raw(child.id().cast_signed());
        let has_stopped = || waitpid(pid, Some(WaitPidFlag::WUNTRACED)).unwrap();

        has_stopped();
        let (before, _) = look_at(pid).unwrap();
        let watch = Watch::new(&[before]).unwrap();
        let moved_at_first = watch.has_moved();
        kill(pid, Signal::SIGCONT).unwrap();
        has_stopped();
        let (after, _) = look_at(pid).unwrap();
        let moved = watch.has_moved();
        child.kill().unwrap();
        child.wait().unwrap();

        assert_eq!(
            (before.state, after.state),
            (State::Stopped, State::Stopped)
        );
        assert!(!moved_at_first);
        assert!(moved);
    }

    #[test]
    fn the_lowest_numbers_come_after_the_highest_and_each_comes_once() {
        let next: Vec<_> = numbers_after(LAST_PID - 1).take(3).collect();
        assert_eq!(next, [LAST_PID, 1, 2]);

        let mut all: Vec<_> = numbers_after(500).collect();
        all.sort_unstable();
        assert!(all.into_iter().eq(1..=LAST_PID));
    }

    #[test]
    fn a_search_without_a_list_finds_a_process_until_its_time_is_up() {
        let mut child = Command::new("sleep").arg("1000").spawn().unwrap();
        let long = Instant::now() + Duration::from_secs(1000);
        // This looks at the processes and signals none.
        let found: Vec<_> = look_for_every_other(long).map(|other| other.pid).collect();
        let too_late = look_for_every_other(Instant::now()).count();
        child.kill().unwrap();
        child.wait().unwrap();

        assert!(found.contains(&Pid::from_raw(child.id().cast_signed())));
        assert!(!found.contains(&Pid::this()));
        assert_eq!(too_late, 0);
    }

    #[test]
    fn a_wait_for_the_pipes_ends_at_its_time() {
        let (line, _halter, _answers) = line(Phase::Changing);
        let (mut processes, _asks, _lists) = processes();
        let other_part = processes.for_another_part();
        let _waits = other_part.lists.lock().unwrap();

        let looked = processes.others(&line, Instant::now());
        assert!(looked.is_err_and(|error| error.kind() == ErrorKind::TimedOut));
    }

    #[test]
    fn a_request_ends_the_wait_for_a_list() {
        let (line, mut halter, _answers) = line(Phase::Changing);
        let (mut processes, _asks, _lists) = processes();
        halter.write_all(b"g").unwrap();

        let end = Instant::now() + Duration::from_secs(1000);
        assert!(processes.others(&line, end).is_err());
    }

    #[test]
    fn a_search_at_the_end_of_a_job_gets_its_list_whatever_halter_asked_for() {
        let (mut processes, _asks, mut lists) = processes();
        let me = std::process::id();
        lists.write_all(&list(1, me, &[me])).unwrap();

        // Halter has often closed the line by then, after a pause that it got no answer to.
        let end = Instant::now() + Duration::from_secs(1000);
        assert!(processes.others_unless_asked(None, end).is_ok());
    }
}
