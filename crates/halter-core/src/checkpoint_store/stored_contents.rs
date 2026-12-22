//! Reads the contents of files back from the store, one after the other.

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{ChildStdout, Command};

use crate::checkpoint_store::serve_job::{ContentsLine, StoreJob};
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_jobs::READ_LIMIT;
use crate::checkpoints::CheckpointFailure;
use crate::clock::Clock;
use crate::tool::shell::entry_process::EntryProcess;

/// The contents that were asked for, in the order they were asked for.
///
/// Dropping it ends the process that reads them.
pub struct StoredContents {
    /// None once the last one has been read, and after a time limit.
    reading: Option<Reading>,
    /// How many are still to come.
    left: usize,
}

/// The process that reads, and what it answers.
struct Reading {
    process: EntryProcess,
    output: BufReader<ChildStdout>,
}

impl StoredContents {
    /// Has `program`, a command that runs the snapshot mode, read the `contents` with these ids.
    pub(crate) async fn ask_for(
        mut program: Command,
        contents: Vec<String>,
    ) -> Result<StoredContents, CheckpointFailure> {
        let mut process = EntryProcess::start(&mut program).map_err(|why| failure(&why))?;
        let left = contents.len();
        // A mode that ended early says why when its first line is read.
        let _ = process.send(&StoreJob::Read { contents }).await;
        let piped = "the snapshot mode was started with its output on a pipe";
        let output = BufReader::new(process.child.stdout.take().expect(piped));
        Ok(StoredContents {
            reading: Some(Reading { process, output }),
            left,
        })
    }

    /// The next of the contents, or none when the store no longer has them. It comes within
    /// [`READ_LIMIT`].
    ///
    /// Fails when the store cannot be read, when it takes too long, and when no more were asked
    /// for. After a failure, and after a call that was dropped, use this no more.
    pub async fn next(&mut self, clock: &impl Clock) -> Result<Option<Vec<u8>>, CheckpointFailure> {
        let Some(reading) = &mut self.reading else {
            return Err(failure("no more contents were asked for"));
        };
        let read = tokio::select! {
            biased;
            read = reading.next() => read?,
            () = clock.sleep(READ_LIMIT) => {
                // Dropping it kills the process and its git.
                self.reading = None;
                return Err(CheckpointFailure::TimedOut);
            }
        };
        self.left = self.left.saturating_sub(1);
        if self.left == 0
            && let Some(mut reading) = self.reading.take()
        {
            // The process ends by itself now. Once it has been waited for, nothing is left for
            // the drop to kill.
            reading.process.end().await;
        }
        Ok(read)
    }
}

impl Reading {
    async fn next(&mut self) -> Result<Option<Vec<u8>>, CheckpointFailure> {
        let mut line = String::new();
        // A failure shows as a line that says nothing.
        let _ = self.output.read_line(&mut line).await;
        match serde_json::from_str(&line) {
            Ok(ContentsLine::Bytes(size)) => {
                let mut contents = vec![0; size];
                match self.output.read_exact(&mut contents).await {
                    Ok(_) => Ok(Some(contents)),
                    Err(_) => Err(failure(&self.process.why_it_ended().await)),
                }
            }
            Ok(ContentsLine::Missing) => Ok(None),
            Ok(ContentsLine::Failed(failure)) => Err(failure),
            Err(_) => Err(failure(&self.process.why_it_ended().await)),
        }
    }
}
