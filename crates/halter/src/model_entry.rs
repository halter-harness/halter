//! The hidden mode that becomes the program that runs a model. Halter starts it in a sandbox. It
//! tries to get out first, and starts the program only when it can't.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use halter_core::model_process::{COULD, HOLDS_LINE};
use nix::sys::resource::{Resource, setrlimit};

use crate::inherited_files::{close_inherited, take_status_pipe};

/// The arguments of the mode.
#[derive(Debug, clap::Args)]
pub(crate) struct ModelEntryArgs {
    /// A port of this machine that Halter listens on.
    #[arg(long)]
    port: u16,
    /// A file that Halter can read.
    #[arg(long)]
    file: PathBuf,
    /// The file number of the pipe that takes what this mode has to say. The start of the program
    /// closes it.
    #[arg(long, value_name = "FD")]
    status_fd: i32,
    /// The program and its arguments.
    #[arg(last = true, required = true)]
    program: Vec<OsString>,
}

/// Says what of the two attempts worked. When neither did, this process becomes the program, with
/// standard error for all it writes.
pub(crate) fn model_entry(args: &ModelEntryArgs) -> ExitCode {
    if let Err(problem) = take_status_pipe(args.status_fd).and_then(|status| run(args, status)) {
        // There is nowhere else to say it if standard error is gone too.
        let _ = writeln!(io::stderr(), "{problem}");
    }
    ExitCode::FAILURE
}

/// Returns only when the program was not started.
fn run(args: &ModelEntryArgs, mut status: File) -> Result<(), String> {
    // The program must get no other file that Halter had open.
    close_inherited(&[status.as_raw_fd()])?;
    let mut could = Vec::new();
    if TcpStream::connect(("127.0.0.1", args.port)).is_ok() {
        could.push("connect to a port");
    }
    if File::open(&args.file).is_ok() {
        could.push("read a file outside");
    }
    let said = if could.is_empty() {
        status.write_all(HOLDS_LINE.as_bytes())
    } else {
        writeln!(status, "{COULD}{}", could.join(" and "))
    };
    said.map_err(|error| format!("cannot write the status: {error}"))?;
    if could.is_empty() {
        let error = become_the_program(&args.program);
        // The status says it too, since Halter reads that to its end before it goes on.
        let _ = writeln!(status, "{error}");
    }
    Ok(())
}

/// Returns only the reason when it fails.
fn become_the_program(program: &[OsString]) -> io::Error {
    // A crash would write the whole model from memory to the disk.
    if let Err(error) = setrlimit(Resource::RLIMIT_CORE, 0, 0) {
        return error.into();
    }
    let (name, arguments) = program.split_first().expect("clap requires a program");
    Command::new(name)
        .args(arguments)
        .stdout(io::stderr())
        .exec()
}
