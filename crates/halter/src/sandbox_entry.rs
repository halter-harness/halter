//! The hidden mode bubblewrap starts inside a Linux sandbox: it runs one command with bash,
//! stops everything in the sandbox when asked, and reports how bash ended.
//!
//! Halter gives it two pipes besides the command's output. The stop pipe: Halter closes its
//! end to ask for a stop, and the kernel closes it when Halter dies. The status pipe: this mode
//! writes a line before bash starts and one more when bash has ended. bubblewrap's
//! own first process inside closes both, and this process cannot be looked into, so no
//! command can read, write or hold either of them.
//!
//! When the session has a proxy, this mode also listens on a loopback port inside and passes
//! each connection to the proxy's socket, before bash starts.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use crate::inherited_files::close_inherited;
use crate::proxy_bridge::start_bridge;
use halter_core::sandbox::bubblewrap::PROXY_SOCKET_INSIDE;
use halter_core::sandbox::entry_status::{EntryReport, EntryStatus, STARTED_LINE};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getppid};

/// The process id of bubblewrap's first process inside a sandbox, which starts this mode.
const FIRST_IN_SANDBOX: i32 = 1;

/// The file numbers of the pipes Halter passed, as bubblewrap's arguments name them.
#[derive(Clone, Copy)]
pub(crate) struct PipeNumbers {
    /// Where how bash ended is written.
    pub(crate) status: i32,
    /// What Halter closes to ask for a stop.
    pub(crate) stop: i32,
}

/// Runs `command` with bash and writes how it ended on the status pipe. A stop asked for
/// through the stop pipe sends SIGTERM and SIGCONT to every other process in the sandbox, and
/// SIGKILL `grace` later. A problem before bash starts goes to standard error, which is
/// bubblewrap's. With a `bridge_port`, connections to that loopback port go on to the proxy.
pub(crate) fn sandbox_entry(
    command: &str,
    grace: Duration,
    bridge_port: Option<u16>,
    pipes: PipeNumbers,
) -> ExitCode {
    let (mut status, stop) = match prepare(pipes) {
        Ok(pipes) => pipes,
        Err(problem) => {
            // Nothing is left to tell if Halter has gone.
            let _ = writeln!(io::stderr(), "halter inside the sandbox: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let line = match run(command, grace, bridge_port, &mut status, stop) {
        Ok(ended) => ended.line(),
        Err(problem) => EntryReport::failed_line(&problem),
    };
    // Nothing is left to tell if Halter has gone, and its side then reads no status.
    let _ = status.write_all(line.as_bytes());
    ExitCode::SUCCESS
}

/// Makes this process safe to run commands under, and takes the status and stop pipes.
fn prepare(pipes: PipeNumbers) -> Result<(File, File), String> {
    // A signal to every process is only safe inside a sandbox's own list of processes. Run by
    // hand outside one, this mode would stop all of the user's processes.
    if getppid() != Pid::from_raw(FIRST_IN_SANDBOX) {
        return Err("this mode runs only when bubblewrap starts it in a sandbox".to_owned());
    }
    // The commands run as the same user, and could otherwise open this process's pipes
    // through /proc.
    nix::sys::prctl::set_dumpable(false)
        .map_err(|error| format!("cannot hide the pipes: {error}"))?;
    let status = open_pipe(pipes.status, OpenOptions::new().write(true))?;
    let stop = open_pipe(pipes.stop, OpenOptions::new().read(true))?;
    // bubblewrap passes on every file it was given open, and bash must get none of them.
    close_inherited(&[status.as_raw_fd(), stop.as_raw_fd()])?;
    Ok((status, stop))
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
    bridge_port: Option<u16>,
    status: &mut File,
    stop: File,
) -> Result<EntryStatus, String> {
    if let Some(port) = bridge_port {
        start_bridge(port, PathBuf::from(PROXY_SOCKET_INSIDE))
            .map_err(|error| format!("cannot listen on port {port} for the proxy: {error}"))?;
    }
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
