//! The `halter` command: reads the command line and reports that the harness is not built yet.

use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// The commit the binary was built from, or "unknown". Set by `build.rs`.
const COMMIT: &str = env!("HALTER_COMMIT");

/// Whether the source differed from that commit when it was built. Set by `build.rs`.
const DIRTY: bool = matches!(env!("HALTER_DIRTY").as_bytes(), b"true");

/// Exit status for a command that could not run.
const CANNOT_RUN: u8 = 2;

/// Halter, an open-source agent harness.
#[derive(Parser)]
#[command(name = "halter", version = version_line())]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start a session on a prompt.
    Run {
        /// What the agent should do.
        prompt: String,
    },
    /// Carry on a session, or give it its next prompt.
    Resume {
        /// The session to carry on.
        session_id: String,
        /// The session's next prompt, once its last one has ended.
        prompt: Option<String>,
    },
}

/// The version and the source it was built from, such as `0.1.0 (commit 2f1e…, dirty)`.
fn version_line() -> String {
    let dirty = if DIRTY { ", dirty" } else { "" };
    format!("{} (commit {COMMIT}{dirty})", env!("CARGO_PKG_VERSION"))
}

#[expect(
    clippy::print_stderr,
    reason = "the command writes its errors straight to the terminal"
)]
fn main() -> ExitCode {
    let not_built = match Cli::parse().command {
        Command::Run { prompt } => {
            format!("run is not built yet, so the prompt {prompt:?} was not sent")
        }
        Command::Resume {
            session_id,
            prompt: None,
        } => {
            format!("resume is not built yet, so session {session_id:?} was not resumed")
        }
        Command::Resume {
            session_id,
            prompt: Some(prompt),
        } => {
            format!("resume is not built yet, so session {session_id:?} was not sent {prompt:?}")
        }
    };
    eprintln!("halter: {not_built}");
    ExitCode::from(CANNOT_RUN)
}
