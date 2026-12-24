//! The processes of a macOS sandbox, found by asking for each number a process can have.

use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use proc_pidinfo::{ProcBSDShortInfo, proc_pidinfo};

use super::{Other, State, signal};

/// The highest number macOS gives a process.
const LAST_PID: i32 = 99_999;

/// What macOS calls a process that a signal or a debugger stopped, `SSTOP` in its own headers.
const STOPPED: u32 = 4;

/// Every process in the sandbox that has not ended, but this one.
///
/// The sandbox lets this process signal only those in the same one, so a process that takes a signal
/// is one of them. The system's list of all processes stays closed to it.
pub(super) fn others() -> Vec<Other> {
    let me = Pid::this();
    (1..=LAST_PID)
        .map(Pid::from_raw)
        .filter(|&pid| pid != me && kill(pid, None).is_ok())
        .filter_map(|pid| {
            Some(Other {
                pid,
                state: state_of(pid)?,
            })
        })
        .collect()
}

/// Stops each of `seen` that runs. One signal to all of them would stop this process too.
pub(super) fn stop_all(seen: &[Other]) {
    for other in seen.iter().filter(|other| other.state == State::Running) {
        signal(other.pid, Signal::SIGSTOP);
    }
}

/// Nothing has to be held on macOS. It has no timer that sends a signal of a program's choice, so a
/// stopped process stays stopped while everything else in the sandbox is.
#[derive(Default)]
pub(super) struct Holds;

impl Holds {
    /// Returns true, as every process stays stopped without this.
    #[expect(
        clippy::unused_self,
        reason = "on Linux it notes what it holds, and both have one caller"
    )]
    pub(super) fn keep_stopped(&mut self, _stopped: &[Other]) -> bool {
        true
    }

    /// Does nothing.
    pub(super) fn end(self) {}
}

/// What the process `pid` does, or none when it has ended and nobody has asked how.
fn state_of(pid: Pid) -> Option<State> {
    let number = proc_pidinfo::Pid(pid.as_raw().unsigned_abs());
    match proc_pidinfo::<ProcBSDShortInfo>(number) {
        Ok(Some(info)) if info.pbsi_status == STOPPED => Some(State::Stopped),
        Ok(Some(_)) | Err(_) => Some(State::Running),
        // The library leaves the reason in the thread's last error.
        Ok(None) if Errno::last() == Errno::ESRCH => None,
        Ok(None) => Some(State::Running),
    }
}
