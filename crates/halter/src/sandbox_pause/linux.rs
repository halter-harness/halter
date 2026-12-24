//! The processes of a Linux sandbox, read from its own `/proc`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use nix::errno::Errno;
use nix::sys::ptrace;
use nix::sys::signal::Signal;
use nix::unistd::Pid;

use super::{Other, State, signal};

/// bubblewrap's first process inside a sandbox. It runs nothing of the command's, and no signal from
/// inside stops it.
const FIRST_IN_SANDBOX: i32 = 1;

/// Every process in the sandbox that has not ended, but this one and bubblewrap's first.
pub(super) fn others() -> Vec<Other> {
    let me = Pid::this();
    let entries = fs::read_dir("/proc").into_iter().flatten().flatten();
    entries
        .filter_map(|entry| {
            let pid = Pid::from_raw(entry.file_name().to_str()?.parse().ok()?);
            if pid == me || pid.as_raw() == FIRST_IN_SANDBOX {
                return None;
            }
            let state = state_of(&entry.path().join("task"))?;
            Some(Other { pid, state })
        })
        .collect()
}

/// Stops all of them with one signal, which the kernel sends to every process at once. So one that
/// starts others without end can't outrun it.
pub(super) fn stop_all(_seen: &[Other]) {
    signal(Pid::from_raw(-1), Signal::SIGSTOP);
}

/// The threads that this one holds as a debugger does.
///
/// A signal alone doesn't stop a program that wants to run on: it can have the kernel send it
/// `SIGCONT` later, on a timer or when a file changes. No signal but `SIGKILL` wakes a held thread.
#[derive(Default)]
pub(super) struct Holds(BTreeSet<i32>);

impl Holds {
    /// Holds each thread of `stopped` that nothing holds yet. Returns true when there was none.
    ///
    /// A program that hides from debuggers can't be held, so this never returns true for it.
    pub(super) fn keep_stopped(&mut self, stopped: &[Other]) -> bool {
        let mut all_were_held = true;
        for other in stopped.iter().filter(|other| other.state != State::Held) {
            all_were_held = false;
            let tasks = fs::read_dir(format!("/proc/{}/task", other.pid));
            for task in tasks.into_iter().flatten().flatten() {
                let number = task.file_name().to_str().and_then(|name| name.parse().ok());
                // It fails for a thread that a debugger in the sandbox holds, or that has ended.
                if let Some(thread) = number
                    && ptrace::seize(Pid::from_raw(thread), ptrace::Options::empty()).is_ok()
                {
                    self.0.insert(thread);
                }
            }
        }
        all_were_held
    }

    /// Lets go of the threads. Each is then as the signals since have left it.
    pub(super) fn end(self) {
        for thread in self.0 {
            // It fails only for a thread that was killed meanwhile.
            let _ = ptrace::detach(Pid::from_raw(thread), None);
        }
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
    use super::*;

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
