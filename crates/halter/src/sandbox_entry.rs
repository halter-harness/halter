//! The hidden mode bubblewrap starts inside a Linux sandbox: it runs one command with bash,
//! stops everything in the sandbox when asked, and reports how bash ended.
//!
//! Halter gives it pipes besides the command's output. The stop pipe: Halter closes its
//! end to ask for a stop, and the kernel closes it when Halter dies. The status pipe: this mode
//! writes a line before bash starts and one more when bash has ended. bubblewrap's
//! own first process inside closes both, and this process cannot be looked into, so no
//! command can read, write or hold either of them.
//!
//! For a job that serves ports, its standard input is a socket. The listeners for them wait in it, and
//! this mode says there which of the ports answer. The command never gets it.
//!
//! When the session has a proxy, this mode also listens on a loopback port inside and passes
//! each connection to the proxy's socket, before bash starts. It does the same for the ports that
//! the session's background jobs serve.

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::inherited_files::{close_inherited, take_pipe, take_status_pipe};
use crate::pass_on::WayOut;
use crate::proxy_bridge::start_bridge;
use crate::sandbox_pause::{Line, PauseNumbers, PausePipes, Processes};
use crate::served_ports::ServedPorts;
use crate::shown_ports::ShownPorts;
use halter_core::sandbox::bubblewrap::PROXY_SOCKET_INSIDE;
use halter_core::sandbox::entry_status::{EntryReport, EntryStatus, STARTED_LINE};
use nix::errno::Errno;
use nix::sys::resource::{Resource, getrlimit, setrlimit};
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getppid};
use rustix::process::WaitOptions;

/// How long what the command sent last may take to leave the sandbox once the command has ended.
const LAST_BYTES: Duration = Duration::from_millis(500);

/// The process id of bubblewrap's first process inside a sandbox, which starts this mode.
const FIRST_IN_SANDBOX: i32 = 1;

/// The file numbers of the pipes Halter passed, as bubblewrap's arguments name them.
#[derive(Clone, Copy)]
pub(crate) struct PipeNumbers {
    /// Where how bash ended is written.
    pub(crate) status: i32,
    /// What Halter closes to ask for a stop.
    pub(crate) stop: i32,
    /// Over which Halter has everything paused.
    pub(crate) pause: PauseNumbers,
}

/// What this mode leads in and out of the sandbox.
#[derive(Clone, Copy)]
pub(crate) struct WaysThrough {
    /// The loopback port that leads to the proxy, when there is one.
    pub(crate) bridge_port: Option<u16>,
    /// Whether standard input holds the listeners for the ports that the command serves.
    pub(crate) serves_ports: bool,
    /// Whether the command reaches the ports of background jobs.
    pub(crate) job_ports: bool,
}

/// The same pipes, open in this process alone.
struct OpenPipes {
    status: File,
    stop: File,
    pause: Option<PausePipes>,
}

/// Runs `command` with bash and writes how it ended on the status pipe. A stop asked for
/// through the stop pipe sends SIGTERM and SIGCONT to every other process in the sandbox, and
/// SIGKILL `grace` later. A problem before bash starts goes to standard error, which is
/// bubblewrap's.
pub(crate) fn sandbox_entry(
    command: &str,
    grace: Duration,
    ways: WaysThrough,
    pipes: PipeNumbers,
) -> ExitCode {
    let OpenPipes {
        mut status,
        stop,
        pause,
    } = match prepare(pipes) {
        Ok(pipes) => pipes,
        Err(problem) => {
            // Nothing is left to tell if Halter has gone.
            let _ = writeln!(io::stderr(), "halter inside the sandbox: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let way_out = WayOut::default();
    let line = match run(command, grace, ways, &way_out, &mut status, stop, pause) {
        Ok(ended) => ended.line(),
        Err(problem) => EntryReport::failed_line(&problem),
    };
    // Nothing is left to tell if Halter has gone, and its side then reads no status.
    let _ = status.write_all(line.as_bytes());
    if !way_out.is_clear() {
        // The rest ends with this process. When it ends now, its connections do too, and then no
        // more can come.
        signal_everything(Signal::SIGKILL);
        way_out.wait_until_clear(LAST_BYTES);
    }
    ExitCode::SUCCESS
}

/// Makes this process safe to run commands under, and takes the pipes.
fn prepare(pipes: PipeNumbers) -> Result<OpenPipes, String> {
    // A signal to every process is only safe inside a sandbox's own list of processes. Run by
    // hand outside one, this mode would stop all of the user's processes.
    if getppid() != Pid::from_raw(FIRST_IN_SANDBOX) {
        return Err("this mode runs only when bubblewrap starts it in a sandbox".to_owned());
    }
    // The commands run as the same user, and could otherwise open this process's pipes
    // through /proc.
    nix::sys::prctl::set_dumpable(false)
        .map_err(|error| format!("cannot hide the pipes: {error}"))?;
    let status = take_status_pipe(pipes.status)?;
    let stop = take_pipe(pipes.stop, OpenOptions::new().read(true))?;
    let pause = pipes.pause.take()?;
    // bubblewrap passes on every file it was given open, and bash must get none of them.
    let mut kept = vec![status.as_raw_fd(), stop.as_raw_fd()];
    kept.extend(pause.iter().flat_map(PausePipes::numbers));
    close_inherited(&kept)?;
    Ok(OpenPipes {
        status,
        stop,
        pause,
    })
}

fn run(
    command: &str,
    grace: Duration,
    ways: WaysThrough,
    way_out: &WayOut,
    status: &mut File,
    stop: File,
    pause: Option<PausePipes>,
) -> Result<EntryStatus, String> {
    let takes_connections = ways.job_ports;
    let line = pause.as_ref().map(PausePipes::line);
    ways.open(way_out, line.clone())?;
    // Written before bash starts, so a command that kills this process cannot make the
    // sandbox look as though it never ran.
    status
        .write_all(STARTED_LINE.as_bytes())
        .map_err(|error| format!("cannot write the status: {error}"))?;
    if pause.is_some() {
        // Many systems let a process hold only its own descendants. So one whose parent has ended
        // becomes a child of this process, and not of bubblewrap's first.
        nix::sys::prctl::set_child_subreaper(true)
            .map_err(|error| format!("cannot adopt the processes left behind: {error}"))?;
    }
    let bash = start_bash(command)?;
    thread::spawn(move || stop_when_asked(stop, grace));
    if pause.is_some() || takes_connections {
        open_more_files();
    }
    if let Some(pause) = pause {
        let bash = bash.id();
        thread::spawn(move || pause.serve(bash, Processes));
    }
    let ended = wait_for(&bash).map_err(|error| format!("waiting for bash failed: {error}"));
    if let Some(line) = line {
        line.close_since_bash_ended();
    }
    ended
}

impl WaysThrough {
    /// Opens them on threads that end with this process. The ports are taken before this returns, so
    /// a command started after it can connect at once and can't take the proxy's port first.
    fn open(self, way_out: &WayOut, line: Option<Arc<Line>>) -> Result<(), String> {
        if let Some(port) = self.bridge_port {
            start_bridge(port, PathBuf::from(PROXY_SOCKET_INSIDE), way_out.clone())
                .map_err(|error| format!("cannot listen on port {port} for the proxy: {error}"))?;
        }
        let mut own = BTreeSet::new();
        if self.serves_ports {
            let served = ServedPorts::take()
                .map_err(|error| format!("cannot take over the job's ports: {error}"))?;
            own = served.numbers();
            let way_out = way_out.clone();
            thread::spawn(move || served.serve(&way_out));
        }
        if self.job_ports {
            let shown = ShownPorts::new(own);
            let way_out = way_out.clone();
            thread::spawn(move || shown.serve(&way_out, line.as_deref()));
        }
        Ok(())
    }
}

/// Lets this process open as many files as the system allows, since a pause takes one for each
/// process of the job, and a connection to a job's port takes four. bash has started with the limit
/// as it was.
fn open_more_files() {
    if let Ok((_, highest)) = getrlimit(Resource::RLIMIT_NOFILE) {
        // Without it only a job of very many processes can't be paused, and only so many
        // connections are passed on at once.
        let _ = setrlimit(Resource::RLIMIT_NOFILE, highest, highest);
    }
}

/// Waits until `bash` has ended, and until then for every other child that ends, since a process
/// that nobody waits for stays in the list of processes.
fn wait_for(bash: &Child) -> io::Result<EntryStatus> {
    loop {
        let Some((pid, ended)) = rustix::process::wait(WaitOptions::empty())? else {
            continue;
        };
        if pid.as_raw_nonzero().get().unsigned_abs() != bash.id() {
            continue;
        }
        // A pause shows here too, as a status that is neither.
        if let Some(code) = ended.exit_status() {
            return Ok(EntryStatus::Exited(code));
        }
        if let Some(signal) = ended.terminating_signal() {
            return Ok(EntryStatus::Signalled(signal));
        }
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
