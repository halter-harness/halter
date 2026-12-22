//! Runs a program of the user's, such as their pager or editor, on the terminal in place of the
//! screen.
//!
//! The program runs in a process group of its own, which becomes the terminal's foreground
//! group while it runs. So the keys that send signals, such as Ctrl-C, Ctrl-\ and Ctrl-Z, reach
//! the program and not Halter, whose session goes on working behind it. A program that stops
//! itself, as an editor's suspend key does, is woken again, since there is no shell to bring
//! it back.

use std::io::{self, Write};
use std::os::fd::BorrowedFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use nix::sys::signal::{SigSet, SigmaskHow, Signal, killpg, pthread_sigmask};
use nix::sys::termios::{SetArg, tcgetattr, tcsetattr};
use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
use nix::unistd::{Pid, getpgrp, tcsetpgrp};

/// The program that is open on the terminal, if any, so another thread can end it.
#[derive(Debug, Default)]
pub(crate) struct OpenProgram {
    // The program's process group while it runs, and 0 when none does.
    group: AtomicI32,
    // Set once `stop` was called, since a program may open just after it.
    stopped: AtomicBool,
}

impl OpenProgram {
    /// Ends the program, if one is open, and every one that opens later, so the thread that waits
    /// for it goes on. Safe to call from any thread at any time.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.end();
    }

    fn end(&self) {
        let group = self.group.load(Ordering::SeqCst);
        if group != 0 {
            // The group may have ended since it was read; then there is nothing left to stop.
            let _ = killpg(Pid::from_raw(group), Signal::SIGKILL);
        }
    }
}

/// A command that runs `script` through the shell, as `PAGER` and `EDITOR` are meant to be
/// read. Arguments added to it become `$0`, `$1` and so on inside the script.
///
/// It starts in the root folder, not the workspace. The program shows Halter's own text and
/// runs outside the sandbox, so it must not pick up a settings file the project carries, such
/// as a `.exrc` an editor reads from the folder it starts in.
pub(crate) fn shell_command(script: &str) -> Command {
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg(script)
        .current_dir(OUTSIDE_ANY_PROJECT);
    command
}

/// The folder Halter starts its own helper programs in: the root folder, which belongs to the
/// system and holds no project's files.
pub(crate) const OUTSIDE_ANY_PROJECT: &str = "/";

/// Runs `command` on `terminal` until it ends, with `input`, when given, on its standard input,
/// and returns how it ended. `open` lets another thread end it.
///
/// The caller gives the terminal back first and takes it again afterwards. The terminal's
/// settings are put back as they were before, whatever the program left them as. A program
/// that stops reading its input early is no failure. Fails when the command cannot be started.
pub(crate) fn run(
    mut command: Command,
    input: Option<&str>,
    terminal: BorrowedFd,
    open: &OpenProgram,
) -> io::Result<ExitStatus> {
    let settings = tcgetattr(terminal).ok();
    command.process_group(0);
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn()?;
    let group = Pid::from_raw(child.id().cast_signed());
    open.group.store(group.as_raw(), Ordering::SeqCst);
    if open.stopped.load(Ordering::SeqCst) {
        open.end();
    }
    // A terminal that is not this process's own cannot be handed over, and then it sends this
    // process no signals either, so the program runs as it is.
    let handed = tcsetpgrp(terminal, group).is_ok();
    // The program may have tried to read the terminal before it was its own, which stops it.
    // Waking a group that is not stopped does nothing.
    let _ = killpg(group, Signal::SIGCONT);
    if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
        // The user may quit a pager before it has read everything, which ends the write with
        // a broken pipe. What they saw is what they wanted.
        let _ = pipe.write_all(text.as_bytes());
    }
    let status = wait_waking_stops(group);
    open.group.store(0, Ordering::SeqCst);
    if handed {
        take_the_terminal_back(terminal)?;
    }
    if let Some(settings) = settings {
        tcsetattr(terminal, SetArg::TCSANOW, &settings)?;
    }
    status
}

/// Waits for the process `leader` until it ends, waking its group each time it stops.
fn wait_waking_stops(leader: Pid) -> io::Result<ExitStatus> {
    loop {
        match waitpid(leader, Some(WaitPidFlag::WUNTRACED)) {
            Ok(WaitStatus::Exited(_, code)) => return Ok(ExitStatus::from_raw(code << 8)),
            Ok(WaitStatus::Signaled(_, signal, _)) => {
                return Ok(ExitStatus::from_raw(signal as i32));
            }
            Ok(WaitStatus::Stopped(..)) => {
                // Nothing here can bring a stopped program back later, so it goes on now.
                killpg(leader, Signal::SIGCONT)?;
            }
            Ok(_) | Err(nix::errno::Errno::EINTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// The failure a shell's exit status names, when it says the program was not found or could
/// not be run.
pub(crate) fn shell_failure(status: ExitStatus) -> Option<io::Error> {
    match status.code() {
        Some(NOT_FOUND) => Some(io::Error::other("the shell found no such command")),
        Some(NOT_RUNNABLE) => Some(io::Error::other("the shell could not run it")),
        _ => None,
    }
}

/// Makes this process's group the terminal's foreground group again.
///
/// A process outside the foreground group that sets the foreground group gets SIGTTOU, which
/// stops it, so the signal is held back on this thread for the call.
pub(crate) fn take_the_terminal_back(terminal: BorrowedFd) -> io::Result<()> {
    let mut held = SigSet::empty();
    held.add(Signal::SIGTTOU);
    let mut before = SigSet::empty();
    pthread_sigmask(SigmaskHow::SIG_BLOCK, Some(&held), Some(&mut before))?;
    let taken = tcsetpgrp(terminal, getpgrp());
    pthread_sigmask(SigmaskHow::SIG_SETMASK, Some(&before), None)?;
    Ok(taken?)
}

/// The status a POSIX shell exits with when the command is not found.
const NOT_FOUND: i32 = 127;

/// The status a POSIX shell exits with when the command was found but could not be run.
const NOT_RUNNABLE: i32 = 126;
