//! The processes of a Linux sandbox, read from its own `/proc`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;
use std::thread;

use nix::errno::Errno;
use nix::sys::ptrace;
use nix::sys::signal::Signal;
use nix::unistd::Pid;

use super::{BETWEEN_LOOKS, EVERY_PROCESS, Kept, Other, State, signal};

/// bubblewrap's first process inside a sandbox. It runs nothing of the command's, and no signal from
/// inside stops it.
const FIRST_IN_SANDBOX: i32 = 1;

/// Every process in the sandbox that has not ended, but this one and bubblewrap's first. Fails when
/// the list can't be read, as when a program in the sandbox has used up what this process can open.
pub(super) fn others() -> io::Result<Vec<Other>> {
    let me = Pid::this();
    let mut others = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let number = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok());
        let Some(pid) = number.map(Pid::from_raw) else {
            continue;
        };
        if pid == me || pid.as_raw() == FIRST_IN_SANDBOX {
            continue;
        }
        if let Some(state) = state_of(&entry.path().join("task")) {
            others.push(Other { pid, state });
        }
    }
    Ok(others)
}

/// Stops all of them with one signal, which the kernel sends to every process at once. So one that
/// starts others without end can't outrun it.
pub(super) fn stop_all(_seen: &[Other]) {
    signal(EVERY_PROCESS, Signal::SIGSTOP);
}

/// The threads that this one holds as a debugger does.
///
/// A signal alone doesn't stop a program that wants to run on: it can have the kernel send it
/// `SIGCONT` later, on a timer or when a file changes. No signal but `SIGKILL` wakes a held thread.
#[derive(Default)]
pub(super) struct Holds(BTreeSet<i32>);

impl Holds {
    /// Holds each thread of `stopped` that nothing holds yet. They are all kept when there was none.
    ///
    /// The system refuses it for a program that hides from debuggers, and on some machines for every
    /// program.
    pub(super) fn keep_stopped(&mut self, stopped: &[Other]) -> Kept {
        let mut kept = Kept::All;
        for other in stopped.iter().filter(|other| other.state != State::Held) {
            if matches!(kept, Kept::All) {
                kept = Kept::NotYet;
            }
            let tasks = fs::read_dir(format!("/proc/{}/task", other.pid));
            for task in tasks.into_iter().flatten().flatten() {
                let number = task.file_name().to_str().and_then(|name| name.parse().ok());
                let Some(thread) = number else {
                    continue;
                };
                match ptrace::seize(Pid::from_raw(thread), ptrace::Options::empty()) {
                    Ok(()) => {
                        self.0.insert(thread);
                    }
                    // It is held already when a thread beside it was not.
                    Err(Errno::EPERM) if self.0.contains(&thread) => {}
                    Err(Errno::ENOSYS) => kept = Kept::Refused,
                    Err(Errno::EPERM) if is_free(thread) => kept = Kept::Refused,
                    // It has ended, or another process holds it.
                    Err(_) => {}
                }
            }
        }
        kept
    }

    /// Lets go of the threads that are stopped. Each is then as the signals since have left it.
    pub(super) fn let_go(&mut self) {
        self.0.retain(|&thread| {
            let thread = Pid::from_raw(thread);
            // One that was woken just before it was held runs, and only a stopped one can be let go
            // of. Asked for a stop, it makes one soon. If that fails too, it has ended.
            ptrace::detach(thread, None).is_err() && ptrace::interrupt(thread).is_ok()
        });
    }

    /// Lets go of the others, once each has stopped or ended. A thread that is held by nobody's wish
    /// would stand still for good at its next signal.
    pub(super) fn let_go_of_the_rest(mut self) {
        while !self.0.is_empty() {
            self.0.retain(|&thread| {
                ptrace::detach(Pid::from_raw(thread), None).is_err() && !thread_has_ended(thread)
            });
            thread::sleep(BETWEEN_LOOKS);
        }
    }
}

/// Whether the thread with this number runs on and nobody holds it, as far as anybody can tell.
fn is_free(thread: i32) -> bool {
    match fs::read_to_string(format!("/proc/{thread}/status")) {
        Ok(status) => {
            status.lines().any(|line| line == "TracerPid:\t0") && !thread_has_ended(thread)
        }
        Err(error) => !has_ended(&error),
    }
}

/// Whether the thread with this number has ended, as far as anybody can tell.
fn thread_has_ended(thread: i32) -> bool {
    match fs::read_to_string(format!("/proc/{thread}/stat")) {
        Ok(stat) => thread_state(&stat).is_none(),
        Err(error) => has_ended(&error),
    }
}

/// What the threads in the folder `tasks` do, or none when the last of them has ended.
fn state_of(tasks: &Path) -> Option<State> {
    let threads = match fs::read_dir(tasks) {
        Ok(threads) => threads,
        Err(error) => return (!has_ended(&error)).then_some(State::Running),
    };
    let states = threads.filter_map(|thread| {
        let stat = thread.and_then(|thread| fs::read_to_string(thread.path().join("stat")));
        match stat {
            Ok(stat) => thread_state(&stat),
            Err(error) if has_ended(&error) => None,
            Err(_) => Some(State::Running),
        }
    });
    states.max()
}

/// Whether reading of a process failed because it has ended.
fn has_ended(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(Errno::ESRCH as i32)
}

/// What a thread does by its `stat` file, or none when it has ended.
fn thread_state(stat: &str) -> Option<State> {
    // The program's name comes before the state, in parentheses, and can hold any character.
    let after_name = stat.rsplit_once(')').map(|(_, rest)| rest.trim_start());
    match after_name.and_then(|rest| rest.chars().next()) {
        Some('T') => Some(State::Stopped),
        Some('t') => Some(State::Held),
        Some('Z' | 'X' | 'x') => None,
        _ => Some(State::Running),
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    /// Whether another process holds `pid` as a debugger does.
    fn is_held(pid: Pid) -> bool {
        let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        !status.lines().any(|line| line == "TracerPid:\t0")
    }

    #[test]
    fn a_process_that_runs_while_it_is_held_is_let_go_of_too() {
        let mut child = Command::new("sleep").arg("1000").spawn().unwrap();
        let pid = Pid::from_raw(i32::try_from(child.id()).unwrap());
        // It looked stopped and was woken before it was held.
        let state = State::Stopped;
        let mut holds = Holds::default();
        let kept = holds.keep_stopped(&[Other { pid, state }]);
        let was_held = is_held(pid);
        holds.let_go();
        holds.let_go_of_the_rest();
        let is_held_still = is_held(pid);
        child.kill().unwrap();
        child.wait().unwrap();

        assert!(matches!(kept, Kept::NotYet));
        assert!(was_held);
        assert!(!is_held_still);
    }

    #[test]
    fn a_process_that_ended_or_that_another_one_holds_is_not_refused() {
        let state = State::Stopped;
        let mut ended = Command::new("true").spawn().unwrap();
        let ended_pid = Pid::from_raw(i32::try_from(ended.id()).unwrap());
        while !thread_has_ended(ended_pid.as_raw()) {
            thread::yield_now();
        }
        let mut held = Command::new("sleep").arg("1000").spawn().unwrap();
        let held_pid = Pid::from_raw(i32::try_from(held.id()).unwrap());
        let mut other = Holds::default();
        other.keep_stopped(&[Other {
            pid: held_pid,
            state,
        }]);

        // Each thread holds for itself, so this one finds the other's process held.
        let kept = thread::spawn(move || {
            [ended_pid, held_pid].map(|pid| Holds::default().keep_stopped(&[Other { pid, state }]))
        })
        .join()
        .unwrap();
        held.kill().unwrap();
        held.wait().unwrap();
        ended.wait().unwrap();

        assert!(kept.iter().all(|kept| matches!(kept, Kept::NotYet)));
    }

    #[test]
    fn a_thread_is_judged_by_the_letter_after_its_programs_name() {
        for (stat, state) in [
            ("12 (bash) T 1 12 12 0", Some(State::Stopped)),
            ("12 (a) T (b) S 1 12", Some(State::Running)),
            ("12 (bash) t 1 12", Some(State::Held)),
            ("12 (bash) R 1 12", Some(State::Running)),
            ("12 (bash) D 1 12", Some(State::Running)),
            ("12 (bash) Z 1 12", None),
            ("12 (bash) X 1 12", None),
            ("", Some(State::Running)),
        ] {
            assert_eq!(thread_state(stat), state, "{stat}");
        }
    }
}
