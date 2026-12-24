//! The hidden mode that becomes the program that runs a model. Halter starts it in a sandbox. It
//! tries to get out first, and starts the program only when it can't.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use nix::sys::resource::{Resource, setrlimit};

/// The arguments of the mode.
#[derive(Debug, clap::Args)]
pub(crate) struct ModelEntryArgs {
    /// A port of this machine that Halter listens on.
    #[arg(long)]
    port: u16,
    /// A file that Halter can read.
    #[arg(long)]
    file: PathBuf,
    /// The program and its arguments.
    #[arg(last = true, required = true)]
    program: Vec<OsString>,
}

/// Says in one line on standard output what of the two attempts worked. When neither did, this
/// process becomes the program, with standard error for all it writes.
pub(crate) fn model_entry(args: &ModelEntryArgs) -> ExitCode {
    let mut could = Vec::new();
    if TcpStream::connect(("127.0.0.1", args.port)).is_ok() {
        could.push("connect to a port");
    }
    if File::open(&args.file).is_ok() {
        could.push("read a file outside");
    }
    let said = writeln!(io::stdout(), "{}", could.join(" and "));
    if !could.is_empty() {
        return ExitCode::FAILURE;
    }
    let error = said
        .and_then(|()| {
            // A crash would write the whole model from memory to the disk.
            setrlimit(Resource::RLIMIT_CORE, 0, 0).map_err(io::Error::from)
        })
        .map_or_else(
            |error| error,
            |()| {
                let (program, arguments) = args.program.split_first().expect("clap requires one");
                Command::new(program)
                    .args(arguments)
                    .stdout(io::stderr())
                    .exec()
            },
        );
    // There is nowhere else to say it if standard error is gone too.
    let _ = writeln!(io::stderr(), "{error}");
    ExitCode::FAILURE
}
