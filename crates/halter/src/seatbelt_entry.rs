//! The hidden mode `sandbox-exec` starts on macOS: it runs one command with bash, and ends
//! every process the command left in the sandbox once bash has ended or Halter asks for a stop.
//!
//! The profile lets a process signal only the processes in its own sandbox, which are this
//! mode, bash and whatever the command started from it. So a signal sent to every process
//! from here reaches exactly the command's processes, a job that left bash's group with
//! `setsid` among them, as `kill -1` does inside a Linux sandbox's own list of processes.

use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Duration;

use nix::errno::Errno;
use nix::sys::signal::{SigSet, SigmaskHow, Signal, kill, pthread_sigmask};
use nix::unistd::{Pid, getppid};

/// The exit status when the command could not run. bash uses 126 and 127 for its own.
const COULD_NOT_RUN: u8 = 125;

/// How many rounds of kills end the processes left. A round kills every one there is, so a
/// second round finds only those forked while the first went on.
const MOST_ROUNDS: usize = 100;

/// Runs bash with `bash_arguments` and exits as bash did: with its status, or with 128 plus the
/// signal that ended it. A SIGTERM sent to this process asks for a stop: every process in the
/// sandbox gets SIGTERM and SIGCONT, and SIGKILL half of `grace` later, so all have ended
/// before Halter's own kill at `grace`.
pub(crate) fn seatbelt_entry(bash_arguments: &[OsString], grace: Duration) -> ExitCode {
    match run(bash_arguments, grace) {
        Ok(code) => ExitCode::from(code),
        Err(problem) => {
            // The message goes into the command's output. If that write fails too, there is
            // nowhere left to say it.
            let _ = writeln!(io::stderr(), "halter inside the sandbox: {problem}");
            ExitCode::from(COULD_NOT_RUN)
        }
    }
}

fn run(bash_arguments: &[OsString], grace: Duration) -> Result<u8, String> {
    check_signals_stay_inside()?;
    // Blocked here, before any thread starts, so the stop thread alone takes it. A program
    // started from here gets an empty signal mask, so bash is not affected.
    let stop = SigSet::from(Signal::SIGTERM);
    pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&stop), None)
        .map_err(|error| format!("cannot wait for a stop: {error}"))?;
    let mut bash = Command::new("bash")
        .args(bash_arguments)
        .spawn()
        .map_err(|error| format!("cannot start bash: {error}"))?;
    thread::spawn(move || stop_when_asked(&stop, grace));
    let ended = bash.wait();
    end_everything();
    let ended = ended.map_err(|error| format!("waiting for bash failed: {error}"))?;
    match (ended.code(), ended.signal()) {
        // A status is 0 to 255, so it always fits.
        (Some(code), _) => Ok(u8::try_from(code).unwrap_or(u8::MAX)),
        (None, Some(signal)) => Ok(u8::try_from(128 + signal).unwrap_or(u8::MAX)),
        (None, None) => Err("bash ended with neither an exit code nor a signal".to_owned()),
    }
}

/// Fails unless the profile keeps this process's signals inside the sandbox, shown by its
/// refusing a signal to Halter, which is outside. A signal to every process would otherwise
/// reach every process of the user's.
fn check_signals_stay_inside() -> Result<(), String> {
    match kill(getppid(), None) {
        Err(Errno::EPERM) => Ok(()),
        Ok(()) => Err(
            "the sandbox lets a command signal processes outside it, so the command is not run"
                .to_owned(),
        ),
        Err(error) => Err(format!(
            "cannot tell whether the sandbox keeps signals inside it: {error}"
        )),
    }
}

/// Waits for SIGTERM, then stops every process in the sandbox.
///
/// This process exits as soon as bash has ended, which ends this thread with it.
fn stop_when_asked(stop: &SigSet, grace: Duration) {
    if stop.wait().is_err() {
        return;
    }
    signal_everything(Signal::SIGTERM);
    // A paused process cannot act on SIGTERM until it is woken.
    signal_everything(Signal::SIGCONT);
    // This runs in its own process, outside the clock Halter passes around. Halter kills this
    // process's group after the whole grace, so the kill here comes first.
    thread::sleep(grace / 2);
    end_everything();
}

/// Kills every process in the sandbox but this one, round after round until none is left.
fn end_everything() {
    for _ in 0..MOST_ROUNDS {
        if !signal_everything(Signal::SIGKILL) {
            return;
        }
    }
}

/// Sends `signal` to every process in the sandbox but this one, and says whether any got it.
fn signal_everything(signal: Signal) -> bool {
    // The one error is ESRCH: no process was left to signal.
    kill(Pid::from_raw(-1), signal).is_ok()
}
