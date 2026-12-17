//! The hidden mode bubblewrap starts inside a Linux sandbox: it runs one command with bash,
//! stops everything in the sandbox when asked, and reports how bash ended.
//!
//! Halter gives it two pipes besides the command's output. The stop pipe: Halter closes its
//! end to ask for a stop, and the kernel closes it when Halter dies. The status pipe: this mode
//! writes a line before bash starts and one more when bash has ended. bubblewrap's
//! own first process inside closes both, and this process cannot be looked into, so no
//! command can read, write or hold either of them.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use halter_core::sandbox::entry_status::{
    EntryReport, EntryStatus, STARTED_LINE, STATUS_PIPE, STOP_PIPE,
};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getppid};

/// The process id of bubblewrap's first process inside a sandbox, which starts this mode.
const FIRST_IN_SANDBOX: i32 = 1;

/// Runs `command` with bash and writes how it ended on the status pipe. A stop asked for
/// through the stop pipe sends SIGTERM and SIGCONT to every other process in the sandbox, and
/// SIGKILL `grace` later. A problem before bash starts goes to standard error, which is
/// bubblewrap's.
pub(crate) fn sandbox_entry(command: &str, grace: Duration) -> ExitCode {
    let (mut status, stop) = match prepare() {
        Ok(pipes) => pipes,
        Err(problem) => {
            // Nothing is left to tell if Halter has gone.
            let _ = writeln!(io::stderr(), "halter inside the sandbox: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let line = match run(command, grace, &mut status, stop) {
        Ok(ended) => ended.line(),
        Err(problem) => EntryReport::failed_line(&problem),
    };
    // Nothing is left to tell if Halter has gone, and its side then reads no status.
    let _ = status.write_all(line.as_bytes());
    ExitCode::SUCCESS
}

/// Makes this process safe to run commands under, and takes the status and stop pipes.
fn prepare() -> Result<(File, File), String> {
    // A signal to every process is only safe inside a sandbox's own list of processes. Run by
    // hand outside one, this mode would stop all of the user's processes.
    if getppid() != Pid::from_raw(FIRST_IN_SANDBOX) {
        return Err("this mode runs only when bubblewrap starts it in a sandbox".to_owned());
    }
    // The commands run as the same user, and could otherwise open this process's pipes
    // through /proc.
    nix::sys::prctl::set_dumpable(false)
        .map_err(|error| format!("cannot hide the pipes: {error}"))?;
    let status = open_pipe(STATUS_PIPE, OpenOptions::new().write(true))?;
    let stop = open_pipe(STOP_PIPE, OpenOptions::new().read(true))?;
    close_inherited(&[status.as_raw_fd(), stop.as_raw_fd()])?;
    Ok((status, stop))
}

/// Closes every file this process inherited beyond the standard three, but `keep`, so bash
/// and the command get none of them. Whatever started Halter may have left files open
/// without marking them to close, and bubblewrap passes them all on.
fn close_inherited(keep: &[RawFd]) -> Result<(), String> {
    let listed = fs::read_dir("/proc/self/fd")
        .map_err(|error| format!("cannot list the open files: {error}"))?;
    let numbers: Vec<RawFd> = listed
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    for number in numbers {
        if number > 2 && !keep.contains(&number) {
            // The listing's own file is closed already, and EBADF says so.
            match nix::unistd::close(number) {
                Ok(()) | Err(Errno::EBADF) => {}
                Err(error) => return Err(format!("cannot close file {number}: {error}")),
            }
        }
    }
    Ok(())
}

/// Opens the pipe at file number `number` again, as a file that bash does not inherit, and
/// closes the inherited one, which bash would.
fn open_pipe(number: i32, options: &OpenOptions) -> Result<File, String> {
    let file = options
        .open(format!("/proc/self/fd/{number}"))
        .map_err(|error| format!("cannot open pipe {number}: {error}"))?;
    nix::unistd::close(number).map_err(|error| format!("cannot close pipe {number}: {error}"))?;
    Ok(file)
}

fn run(
    command: &str,
    grace: Duration,
    status: &mut File,
    stop: File,
) -> Result<EntryStatus, String> {
    // Written before bash starts, so a command that kills this process cannot make the
    // sandbox look as though it never ran.
    status
        .write_all(STARTED_LINE.as_bytes())
        .map_err(|error| format!("cannot write the status: {error}"))?;
    let mut bash = start_bash(command)?;
    thread::spawn(move || stop_when_asked(stop, grace));
    let ended = bash
        .wait()
        .map_err(|error| format!("waiting for bash failed: {error}"))?;
    match (ended.code(), ended.signal()) {
        (Some(code), _) => Ok(EntryStatus::Exited(code)),
        (None, Some(signal)) => Ok(EntryStatus::Signalled(signal)),
        (None, None) => Err("bash ended with neither an exit code nor a signal".to_owned()),
    }
}

fn start_bash(command: &str) -> Result<Child, String> {
    let output = io::stdout().as_fd().try_clone_to_owned();
    let output = output.map_err(|error| format!("cannot share the output pipe: {error}"))?;
    Command::new("bash")
        .args(["-c", "--", command, "bash"])
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::from(output))
        .spawn()
        .map_err(|error| format!("cannot start bash: {error}"))
}

/// Waits for the stop pipe to close, then stops every process in the sandbox.
///
/// This process exits as soon as bash has ended, which ends this thread with it.
/// So the stop only goes out while the command still runs.
fn stop_when_asked(mut stop: File, grace: Duration) {
    let mut byte = [0];
    // Halter never writes to the pipe, so any return means its end has closed. A read error
    // means the same: the pipe is no longer there to wait on.
    let _ = stop.read(&mut byte);
    signal_everything(Signal::SIGTERM);
    // A paused process cannot act on SIGTERM until it is woken.
    signal_everything(Signal::SIGCONT);
    // This runs in its own process, outside the clock Halter passes around, and Halter sends
    // its own kill to bubblewrap after the same grace. This sleep covers the case where
    // Halter has died and nobody else is left to send it.
    thread::sleep(grace);
    signal_everything(Signal::SIGKILL);
}

/// Sends `signal` to every process in the sandbox but this one and bubblewrap's first.
fn signal_everything(signal: Signal) {
    // The one error is ESRCH, no process left to signal, which is what the signal was for.
    let _: Result<(), Errno> = kill(Pid::from_raw(-1), signal);
}
