//! The hidden mode that starts inside the sandbox of an extension: it runs one program, such as
//! an MCP server, with the standard input, output and error output it has itself.
//!
//! A program that runs once, such as a hook, gets a status pipe too, on which this mode writes how
//! the program ended. For any other the reason goes to standard error, which Halter reads for why
//! the program ended.
//!
//! It stays while the program runs. On Linux, when the program may reach a host, it listens on a
//! loopback port inside and passes each connection to the program's proxy, and the sandbox ends
//! when it does, with everything the program started. A macOS sandbox has no list of processes of
//! its own, so there this mode ends what the program started, once the program has ended or Halter
//! asks for a stop.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::ExitStatusExt;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, ExitCode, ExitStatus};

use clap::Args;
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::PROXY_SOCKET_INSIDE;
use halter_core::sandbox::entry_status::{EntryReport, EntryStatus, STARTED_LINE};

use crate::inherited_files::{close_inherited, take_status_pipe};
#[cfg(target_os = "linux")]
use crate::pass_on::WayOut;
#[cfg(target_os = "linux")]
use crate::proxy_bridge::start_bridge;
#[cfg(target_os = "macos")]
use crate::seatbelt_entry::{end_everything, listen_for_stop};

/// What the mode takes.
#[derive(Args)]
pub(crate) struct ProgramEntryArgs {
    /// The loopback port inside the sandbox that leads to the proxy, when there is one.
    #[cfg(target_os = "linux")]
    #[arg(long, value_name = "PORT")]
    bridge_port: Option<u16>,
    /// The file number of the pipe that takes how the program ended, when Halter asks for that.
    #[arg(long, value_name = "FD")]
    status_fd: Option<i32>,
    /// The program and its arguments.
    #[arg(last = true, required = true)]
    program: Vec<OsString>,
}

/// Runs the program and waits for its end.
pub(crate) fn program_entry(args: &ProgramEntryArgs) -> ExitCode {
    let mut status = match prepare(args) {
        Ok(status) => status,
        Err(problem) => return failed(&problem),
    };
    let ended = match &mut status {
        Some(status) => run_and_report(&args.program, status),
        None => run(&args.program),
    };
    drop(status);
    let ended = match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => failed(&problem),
    };
    // The last kill reaches this process too, so all it has to say is said by now.
    #[cfg(target_os = "macos")]
    end_everything();
    ended
}

fn failed(problem: &str) -> ExitCode {
    // Nothing is left to tell if Halter has gone.
    let _ = writeln!(io::stderr(), "{problem}");
    ExitCode::FAILURE
}

/// Does what has to be done before the program starts, and takes the status pipe if there is one.
#[cfg(target_os = "linux")]
fn prepare(args: &ProgramEntryArgs) -> Result<Option<File>, String> {
    if args.status_fd.is_some() {
        // The program runs as the same user, and could otherwise open the pipe through /proc.
        nix::sys::prctl::set_dumpable(false)
            .map_err(|error| format!("cannot hide the status pipe: {error}"))?;
    }
    let status = keep_only_the_status_pipe(args.status_fd)?;
    if let Some(port) = args.bridge_port {
        start_bridge(port, PathBuf::from(PROXY_SOCKET_INSIDE), WayOut::default())
            .map_err(|error| format!("cannot listen on port {port} for the proxy: {error}"))?;
    }
    Ok(status)
}

/// Does what has to be done before the program starts, and takes the status pipe if there is one.
/// When it fails, a signal to every process could leave the sandbox, so none may be sent.
#[cfg(target_os = "macos")]
fn prepare(args: &ProgramEntryArgs) -> Result<Option<File>, String> {
    let status = keep_only_the_status_pipe(args.status_fd)?;
    let stop = listen_for_stop()?;
    std::thread::spawn(move || {
        // The program had its time when its input closed, so it gets no more here.
        if stop.wait() {
            end_everything();
        }
    });
    Ok(status)
}

/// Closes every file that this mode was given open but the standard three and the status pipe,
/// since the program must get none of them.
fn keep_only_the_status_pipe(number: Option<i32>) -> Result<Option<File>, String> {
    let status = number.map(take_status_pipe).transpose()?;
    let kept: Vec<_> = status.iter().map(AsRawFd::as_raw_fd).collect();
    close_inherited(&kept)?;
    Ok(status)
}

fn run(program: &[OsString]) -> Result<(), String> {
    let name = &program[0];
    let ended = wait_for(program)?;
    if ended.success() {
        return Ok(());
    }
    Err(format!("{} ended with {ended}", name.display()))
}

/// Runs the program and writes on `status` how it ended, or why it could not be started.
fn run_and_report(program: &[OsString], status: &mut File) -> Result<(), String> {
    // Written first, so a program that kills this mode can't make it look as though it never ran.
    let cannot = |error: io::Error| format!("cannot write the status: {error}");
    status.write_all(STARTED_LINE.as_bytes()).map_err(cannot)?;
    let line = match wait_for(program) {
        Ok(ended) => match (ended.code(), ended.signal()) {
            (Some(code), _) => EntryStatus::Exited(code).line(),
            (None, Some(signal)) => EntryStatus::Signalled(signal).line(),
            (None, None) => EntryReport::failed_line("it ended with neither a status nor a signal"),
        },
        Err(problem) => EntryReport::failed_line(&problem),
    };
    status.write_all(line.as_bytes()).map_err(cannot)
}

fn wait_for(program: &[OsString]) -> Result<ExitStatus, String> {
    let (name, arguments) = program.split_first().expect("clap requires a program");
    let ended = Command::new(name).args(arguments).status();
    ended.map_err(|error| format!("cannot start {}: {error}", name.display()))
}
