//! The hidden mode `sandbox-exec` starts on macOS: it runs one command with bash, and ends
//! every process the command left in the sandbox once bash has ended or Halter asks for a stop.
//!
//! The profile lets a process signal only the processes in its own sandbox, which are this
//! mode, bash and whatever the command started from it. So a signal sent to every process
//! from here reaches exactly the command's processes, a job that left bash's group with
//! `setsid` among them, as `kill -1` does inside a Linux sandbox's own list of processes. On
//! macOS such a signal reaches the sender too, so this mode writes how bash ended on a status
//! pipe before it sends one, and Halter reads the status there rather than from its exit.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use halter_core::sandbox::entry_status::{EntryReport, EntryStatus, STARTED_LINE};
use nix::errno::Errno;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getppid};
use tokio::signal::unix::{SignalKind, signal};

use crate::inherited_files::take_status_pipe;
use crate::sandbox_members::MemberNumbers;
use crate::sandbox_pause::{Line, ListNumbers, PauseNumbers, PausePipes, Processes};

/// The exit status when the command could not run. bash uses 126 and 127 for its own.
const COULD_NOT_RUN: u8 = 125;

/// How many rounds of kills end the processes left. A round kills every one there is, so a
/// second round finds only those forked while the first went on.
const MOST_ROUNDS: usize = 100;

/// How long a process in the middle of starting a program is given to finish, so the last
/// kill reaches it. Starting a program takes a few milliseconds.
const STARTING_PAUSE: Duration = Duration::from_millis(50);

/// Runs bash with `bash_arguments`, writes how it ended on the status pipe, then ends every
/// process left in the sandbox and exits as bash did, if the last kill has not ended this
/// process already. A SIGTERM sent to this process asks for a stop: every process in the
/// sandbox gets SIGTERM and SIGCONT, and SIGKILL half of `grace` later, so all have ended
/// before Halter's own kill at `grace`. The status pipe is the one Halter passed at file number
/// `status_fd`. Over the pipes of `pause` it is asked to stop everything for a while, for which it
/// gets the system's processes over those of `lists`. Over those of `members` it is asked whether a
/// process is in the sandbox.
pub(crate) fn seatbelt_entry(
    bash_arguments: &[OsString],
    grace: Duration,
    status_fd: i32,
    pause: PauseNumbers,
    lists: ListNumbers,
    members: MemberNumbers,
) -> ExitCode {
    let pipes = take_status_pipe(status_fd).and_then(|status| {
        let pause = pause.take()?.zip(lists.take()?);
        Ok((status, pause, members.take()?))
    });
    let (mut status, pause, members) = match pipes {
        Ok(pipes) => pipes,
        Err(problem) => return could_not_run(&problem),
    };
    // Nothing has started yet, so nothing is left to end. A signal to every process would
    // reach the user's other processes if the profile let it out of the sandbox.
    let stop = match listen_for_stop() {
        Ok(stop) => stop,
        Err(problem) => {
            // Halter falls back on this process's exit if the status never arrives.
            let _ = status.write_all(EntryReport::failed_line(&problem).as_bytes());
            return could_not_run(&problem);
        }
    };
    if let Some(members) = members {
        thread::spawn(move || members.serve());
    }
    let job = pause.as_ref().map(Job::of);
    let ended = run(bash_arguments, grace, stop, &mut status, pause);
    let line = match &ended {
        Ok(ended) => ended.line(),
        Err(problem) => EntryReport::failed_line(problem),
    };
    // Halter falls back on this process's exit if the status never arrives.
    let _ = status.write_all(line.as_bytes());
    drop(status);
    match job {
        Some(job) => {
            if !job.line.close_since_bash_ended() {
                ask_everything_to_end();
            }
            job.kill(grace);
        }
        None => end_everything(),
    }
    match ended {
        Ok(EntryStatus::Exited(code)) => ExitCode::from(u8::try_from(code).unwrap_or(u8::MAX)),
        Ok(EntryStatus::Signalled(signal)) => {
            ExitCode::from(u8::try_from(128 + signal).unwrap_or(u8::MAX))
        }
        Err(problem) => could_not_run(&problem),
    }
}

/// Says why the command could not run, and gives the status for it.
fn could_not_run(problem: &str) -> ExitCode {
    // The message goes into the command's output. If that write fails too, there is nowhere
    // left to say it.
    let _ = writeln!(io::stderr(), "halter inside the sandbox: {problem}");
    ExitCode::from(COULD_NOT_RUN)
}

/// Checks that this process's signals stay inside the sandbox, then starts listening for
/// SIGTERM, the signal that asks for a stop.
///
/// SIGTERM is caught rather than blocked: a blocked signal stays blocked in every program
/// started from here, so no command could be stopped politely, and a caught one is back to its
/// default in bash. Once caught, the last sweep's own SIGTERM does not end this process.
///
/// SIGHUP is caught too. The system sends it to this process's group when Halter is killed while
/// something in the group is stopped, as in a pause. This process has to outlive that, since nobody
/// else can end what has left the group.
pub(crate) fn listen_for_stop() -> Result<StopSignal, String> {
    check_signals_stay_inside()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .map_err(|error| format!("cannot wait for a stop: {error}"))?;
    let listen = |kind| {
        let _inside = runtime.enter();
        signal(kind).map_err(|error| format!("cannot wait for a stop: {error}"))
    };
    let signal = listen(SignalKind::terminate())?;
    // Nothing reads this one. To be caught is enough to outlive it.
    let _hang_up = listen(SignalKind::hangup())?;
    Ok(StopSignal { runtime, signal })
}

/// SIGTERM, caught, with the runtime that waits for it.
pub(crate) struct StopSignal {
    runtime: tokio::runtime::Runtime,
    signal: tokio::signal::unix::Signal,
}

impl StopSignal {
    /// Waits for SIGTERM. Returns false if it can no longer arrive.
    pub(crate) fn wait(mut self) -> bool {
        self.runtime.block_on(self.signal.recv()).is_some()
    }
}

fn run(
    bash_arguments: &[OsString],
    grace: Duration,
    stop: StopSignal,
    status: &mut File,
    pause: Option<(PausePipes, Processes)>,
) -> Result<EntryStatus, String> {
    // Written before bash starts, so a command that kills this process cannot make the
    // sandbox look as though it never ran.
    status
        .write_all(STARTED_LINE.as_bytes())
        .map_err(|error| format!("cannot write the status: {error}"))?;
    let mut bash = Command::new("bash")
        .args(bash_arguments)
        .spawn()
        .map_err(|error| format!("cannot start bash: {error}"))?;
    let job = pause.as_ref().map(Job::of);
    thread::spawn(move || stop_when_asked(stop, grace, job));
    if let Some((pause, processes)) = pause {
        let bash = bash.id();
        thread::spawn(move || pause.serve(bash, processes));
    }
    let ended = bash
        .wait()
        .map_err(|error| format!("waiting for bash failed: {error}"))?;
    match (ended.code(), ended.signal()) {
        (Some(code), _) => Ok(EntryStatus::Exited(code)),
        (None, Some(signal)) => Ok(EntryStatus::Signalled(signal)),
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
            "the sandbox lets a command signal processes outside it, so nothing is run".to_owned(),
        ),
        Err(error) => Err(format!(
            "cannot tell whether the sandbox keeps signals inside it: {error}"
        )),
    }
}

/// Waits for SIGTERM, then stops every process in the sandbox. Those that are paused end without
/// running again, unless Halter had asked for the end of the pause.
///
/// This process exits as soon as bash has ended, which ends this thread with it.
fn stop_when_asked(stop: StopSignal, grace: Duration, job: Option<Job>) {
    if !stop.wait() {
        return;
    }
    // This runs in its own process, outside the clock Halter passes around. Halter kills this
    // process's group after the whole grace, so the kill here comes first.
    let time_to_kill = Instant::now() + grace / 2;
    let is_paused = |job: &Job| job.line.close_if_paused(grace / 4);
    let was_paused = job.as_ref().is_some_and(is_paused);
    if !was_paused {
        ask_everything_to_end();
        thread::sleep(time_to_kill.saturating_duration_since(Instant::now()));
    }
    match job {
        Some(job) => {
            if !was_paused {
                ask_everything_to_end();
            }
            job.kill(grace);
        }
        None => end_everything(),
    }
}

/// Ends every process in the sandbox: SIGTERM and SIGCONT, then SIGKILL a moment later. On
/// macOS the kill reaches this process too, so this may not return.
///
/// macOS skips a process that is in the middle of starting a program when it signals every
/// process, and the SIGKILL ends this process with the rest, so no second kill can follow. A
/// job starting up as the first signals go out would be missed. The pause lets it finish
/// starting, so the SIGKILL reaches it. This process catches SIGTERM, so it lives to send the
/// SIGKILL.
pub(crate) fn end_everything() {
    ask_everything_to_end();
    // This runs in its own process, outside the clock Halter passes around.
    thread::sleep(STARTING_PAUSE);
    kill_everything();
}

/// What it takes to end a job.
struct Job {
    line: Arc<Line>,
    processes: Processes,
}

impl Job {
    /// The job that is paused over these pipes, for one more part of this process.
    fn of((pause, processes): &(PausePipes, Processes)) -> Job {
        Job {
            line: pause.line(),
            processes: processes.for_another_part(),
        }
    }

    /// Kills every process of the job, one that is just being made too. A paused one does not run
    /// again. This may not return, as with [`end_everything`].
    ///
    /// A process can be in the middle of starting a program, in a pause too when it moved there, so it
    /// is given the same time to finish. The search for those just being made takes tens of
    /// milliseconds, which a job can spend and each short command should not.
    fn kill(self, grace: Duration) {
        // This runs in its own process, outside the clock Halter passes around.
        thread::sleep(STARTING_PAUSE);
        // It begins when half of the grace is over at most, and ends before Halter's own kill.
        let end = Instant::now() + grace * 3 / 8;
        self.processes.kill_all(end);
        kill_everything();
    }
}

/// Sends every process in the sandbox SIGTERM.
fn ask_everything_to_end() {
    signal_everything(Signal::SIGTERM);
    // A paused process cannot act on SIGTERM until it is woken.
    signal_everything(Signal::SIGCONT);
}

/// Kills every process in the sandbox. On macOS that is this one too, so this may not return.
fn kill_everything() {
    for _ in 0..MOST_ROUNDS {
        if !signal_everything(Signal::SIGKILL) {
            return;
        }
    }
}

/// Sends `signal` to every process in the sandbox, this one too on macOS, and says whether any
/// got it.
fn signal_everything(signal: Signal) -> bool {
    // The one error is ESRCH: no process was left to signal.
    kill(Pid::from_raw(-1), signal).is_ok()
}
