//! The hidden mode bubblewrap starts inside a Linux sandbox: it runs one command with bash,
//! stops everything in the sandbox when asked, and reports how bash ended.
//!
//! Halter gives it three pipes. Standard input is the stop pipe: Halter first writes one line
//! on it, the key the status line starts with, and later closes its end to ask for a stop. The
//! kernel closes it when Halter dies. Standard output is the command's output, which bash gets
//! for both of its streams. Standard error carries the one status line at the end, and before
//! that any message from bubblewrap.

use std::io::{self, BufRead, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use halter_core::sandbox::entry_status::EntryStatus;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getpid};

/// The process id this mode has inside a sandbox, where bubblewrap starts it right after its
/// own first process.
const PID_IN_SANDBOX: i32 = 2;

/// The longest key line read from the stop pipe. Halter's keys are 32 characters.
const LONGEST_KEY: u64 = 64;

/// Runs `command` with bash and writes how it ended on standard error. A stop asked for through
/// standard input sends SIGTERM and SIGCONT to every other process in the sandbox, and SIGKILL
/// `grace` later.
pub(crate) fn sandbox_entry(command: &str, grace: Duration) -> ExitCode {
    match run(command, grace) {
        Ok((status, key)) => report(&status.line(&key)),
        Err(problem) => report(&format!("halter inside the sandbox: {problem}\n")),
    }
}

fn run(command: &str, grace: Duration) -> Result<(EntryStatus, String), String> {
    // A signal to every process is only safe inside a sandbox's own list of processes. Run by
    // hand outside one, this mode would stop all of the user's processes.
    if getpid() != Pid::from_raw(PID_IN_SANDBOX) {
        return Err("this mode runs only as the first program in a sandbox".to_owned());
    }
    // The commands run as the same user, and could otherwise read the key from this process's
    // memory through /proc.
    nix::sys::prctl::set_dumpable(false)
        .map_err(|error| format!("cannot hide the status key: {error}"))?;
    let key = read_key()?;
    let output = io::stdout().as_fd().try_clone_to_owned();
    let output = output.map_err(|error| format!("cannot share the output pipe: {error}"))?;
    let mut bash = Command::new("bash")
        .args(["-c", "--", command, "bash"])
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::from(output))
        .spawn()
        .map_err(|error| format!("cannot start bash: {error}"))?;
    thread::spawn(move || stop_when_asked(grace));
    let status = bash
        .wait()
        .map_err(|error| format!("waiting for bash failed: {error}"))?;
    match (status.code(), status.signal()) {
        (Some(code), _) => Ok((EntryStatus::Exited(code), key)),
        (None, Some(signal)) => Ok((EntryStatus::Signalled(signal), key)),
        (None, None) => Err("bash ended with neither an exit code nor a signal".to_owned()),
    }
}

/// Reads the key line Halter wrote on the stop pipe, before any command can reach the pipe.
fn read_key() -> Result<String, String> {
    let mut line = String::new();
    io::stdin()
        .lock()
        .take(LONGEST_KEY + 1)
        .read_line(&mut line)
        .map_err(|error| format!("cannot read the status key: {error}"))?;
    match line.strip_suffix('\n') {
        Some(key) if !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            Ok(key.to_owned())
        }
        _ => Err("no status key came on the stop pipe".to_owned()),
    }
}

/// Waits for the stop pipe to close, then stops every process in the sandbox.
///
/// This process exits as soon as bash has ended, which ends this thread with it. So the stop
/// only goes out while bash still runs.
fn stop_when_asked(grace: Duration) {
    let mut byte = [0];
    // Halter writes nothing after the key, so any return means its end has closed. A read error
    // means the same: the pipe is no longer there to wait on.
    let _ = io::stdin().read(&mut byte);
    signal_everything(Signal::SIGTERM);
    // A paused process cannot act on SIGTERM until it is woken.
    signal_everything(Signal::SIGCONT);
    // This runs in its own process, outside the clock Halter passes around, and Halter sends
    // its own kill to bubblewrap after the same grace. This sleep covers the case where
    // Halter has died and nobody else is left to send it.
    thread::sleep(grace);
    signal_everything(Signal::SIGKILL);
}

/// Sends `signal` to every process in the sandbox but this one.
fn signal_everything(signal: Signal) {
    // The one error is ESRCH, no process left to signal, which is what the signal was for.
    let _ = kill(Pid::from_raw(-1), signal);
}

/// Writes the last line to standard error, which is the status pipe.
fn report(line: &str) -> ExitCode {
    // Nothing is left to tell if Halter has gone, and its side then reads no status.
    let _ = io::stderr().write_all(line.as_bytes());
    ExitCode::SUCCESS
}
