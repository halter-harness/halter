//! The hidden mode bubblewrap starts inside the sandbox of an extension: it runs one program,
//! such as an MCP server, with the standard input, output and error output it has itself.
//!
//! When the program may reach a host, this mode also listens on a loopback port inside and
//! passes each connection to the program's proxy. That is why it stays while the program runs.
//! The sandbox ends when it does, with everything the program started.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use clap::Args;
use halter_core::sandbox::bubblewrap::PROXY_SOCKET_INSIDE;

use crate::inherited_files::close_inherited;
use crate::proxy_bridge::start_bridge;

/// What the mode takes.
#[derive(Args)]
pub(crate) struct ProgramEntryArgs {
    /// The loopback port inside the sandbox that leads to the proxy, when there is one.
    #[arg(long, value_name = "PORT")]
    bridge_port: Option<u16>,
    /// The program and its arguments.
    #[arg(last = true, required = true)]
    program: Vec<OsString>,
}

/// Runs the program and waits for its end. A problem before it starts goes to standard error,
/// which Halter reads for why the program ended.
pub(crate) fn program_entry(args: &ProgramEntryArgs) -> ExitCode {
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // Nothing is left to tell if Halter has gone.
            let _ = writeln!(io::stderr(), "{problem}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &ProgramEntryArgs) -> Result<(), String> {
    // bubblewrap passes on every file it was given open, and the program must get none of them.
    close_inherited(&[])?;
    if let Some(port) = args.bridge_port {
        start_bridge(port, PathBuf::from(PROXY_SOCKET_INSIDE))
            .map_err(|error| format!("cannot listen on port {port} for the proxy: {error}"))?;
    }
    let (name, arguments) = args.program.split_first().expect("clap requires a program");
    let ended = Command::new(name).args(arguments).status();
    let ended = ended.map_err(|error| format!("cannot start {}: {error}", name.display()))?;
    if ended.success() {
        return Ok(());
    }
    Err(format!("{} ended with {ended}", name.display()))
}
