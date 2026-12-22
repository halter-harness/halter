//! The hidden mode that does one job on a project's checkpoint store. Halter starts it, in a
//! sandbox of its own when the session has one, writes the job as JSON on its standard input
//! and reads the answer as JSON on its standard output.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use halter_core::checkpoint_store::serve_job::{StorePaths, serve_job};
use halter_core::clock::SystemClock;

/// The paths a job works with.
#[derive(Debug, Args)]
pub(crate) struct SnapshotEntryArgs {
    /// The git program.
    #[arg(long)]
    git: PathBuf,
    /// The store's folder.
    #[arg(long)]
    store: PathBuf,
    /// The workspace.
    #[arg(long)]
    workspace: PathBuf,
}

/// Does the one job it is given. When it cannot answer, the reason goes to standard error,
/// which Halter shows.
pub(crate) fn snapshot_entry(args: &SnapshotEntryArgs) -> ExitCode {
    match do_job(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problem) => {
            // There is nowhere else to say it if standard error is gone too.
            let _ = writeln!(io::stderr(), "{problem}");
            ExitCode::FAILURE
        }
    }
}

fn do_job(args: &SnapshotEntryArgs) -> Result<(), String> {
    let paths = StorePaths {
        git: args.git.clone(),
        store: args.store.clone(),
        workspace: args.workspace.clone(),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|error| format!("cannot start the async runtime: {error}"))?;
    runtime.block_on(serve_job(
        &paths,
        &SystemClock,
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
    ))
}
