//! The hidden mode that starts inside the sandbox of an extension: it runs one program, such as
//! an MCP server, with the standard input, output and error output it has itself.
//!
//! It stays while the program runs. On Linux, when the program may reach a host, it listens on a
//! loopback port inside and passes each connection to the program's proxy, and the sandbox ends
//! when it does, with everything the program started. A macOS sandbox has no list of processes of
//! its own, so there this mode ends what the program started, once the program has ended or Halter
//! asks for a stop.

use std::ffi::OsString;
use std::io::{self, Write};
#[cfg(target_os = "linux")]
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use clap::Args;
#[cfg(target_os = "linux")]
use halter_core::sandbox::bubblewrap::PROXY_SOCKET_INSIDE;

use crate::inherited_files::close_inherited;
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
    /// The program and its arguments.
    #[arg(last = true, required = true)]
    program: Vec<OsString>,
}

/// Runs the program and waits for its end. A problem before it starts goes to standard error,
/// which Halter reads for why the program ended.
pub(crate) fn program_entry(args: &ProgramEntryArgs) -> ExitCode {
    match prepare(args) {
        Ok(()) => {}
        Err(problem) => return failed(&problem),
    }
    let ended = match run(&args.program) {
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

/// Does what has to be done before the program starts.
#[cfg(target_os = "linux")]
fn prepare(args: &ProgramEntryArgs) -> Result<(), String> {
    // bubblewrap passes on every file it was given open, and the program must get none of them.
    close_inherited(&[])?;
    if let Some(port) = args.bridge_port {
        start_bridge(port, PathBuf::from(PROXY_SOCKET_INSIDE))
            .map_err(|error| format!("cannot listen on port {port} for the proxy: {error}"))?;
    }
    Ok(())
}

/// Does what has to be done before the program starts. When it fails, a signal to every process
/// could leave the sandbox, so none may be sent.
#[cfg(target_os = "macos")]
fn prepare(_args: &ProgramEntryArgs) -> Result<(), String> {
    close_inherited(&[])?;
    let stop = listen_for_stop()?;
    std::thread::spawn(move || {
        // The program had its time when its input closed, so it gets no more here.
        if stop.wait() {
            end_everything();
        }
    });
    Ok(())
}

fn run(program: &[OsString]) -> Result<(), String> {
    let (name, arguments) = program.split_first().expect("clap requires a program");
    let ended = Command::new(name).args(arguments).status();
    let ended = ended.map_err(|error| format!("cannot start {}: {error}", name.display()))?;
    if ended.success() {
        return Ok(());
    }
    Err(format!("{} ended with {ended}", name.display()))
}
