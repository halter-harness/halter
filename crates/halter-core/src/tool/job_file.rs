//! Saves what a job prints for as long as it runs, always with the newest part of it.

use std::fs::{self, File};
use std::io::{self, Write};
use std::thread;

use tokio::sync::{mpsc, oneshot};

use crate::tool::output_file::{NotSaved, OutputFolder};

/// How many pieces of output, of up to 8 KiB each, wait for the writer. 2 MiB in memory at most.
const QUEUE_PIECES: usize = 256;

/// The name of the file with the newest output of the job with the number `job`.
pub(crate) fn job_file(job: u32) -> String {
    format!("job-{job}.txt")
}

/// The name of the file with the output just before that.
pub(crate) fn older_job_file(job: u32) -> String {
    format!("job-{job}.old.txt")
}

/// The name of the file that says why the job with the number `job` has output that is not saved.
pub(crate) fn not_saved_file(job: u32) -> String {
    format!("job-{job}.not-saved.txt")
}

/// Which of a job's output its files hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SavedOutput {
    /// Whether `job-N.old.txt` holds what came before `job-N.txt`.
    pub(crate) has_older: bool,
    /// Whether output from before both is gone.
    pub(crate) start_is_gone: bool,
}

/// What the writer tells of a job's files.
pub(super) enum FileNews {
    /// They hold this from now on.
    Saved(SavedOutput),
    /// The writing has ended early, and this is why.
    Ended(NotSaved),
}

/// The files of one job in the session's outputs folder.
///
/// Every byte goes to `job-N.txt`. When that has as much as one file may hold, it takes the place
/// of `job-N.old.txt` and a new one begins, so at least the newest file's worth is always there.
/// Both count against the session's limit. A file is made with the first byte.
///
/// A thread of its own writes them. The first failure ends the writing for good, and the files
/// then keep what they hold. `job-N.not-saved.txt` says why, for whoever reads the files while the
/// job runs.
#[derive(Debug)]
pub(crate) struct JobFile {
    pub(super) queue: mpsc::Sender<Vec<u8>>,
    pub(super) ended: oneshot::Receiver<()>,
}

impl JobFile {
    /// Starts writing the files of the job with the number `job` in `folder`. `tell` hears the news
    /// of them on the writer's own thread.
    pub(super) fn start(
        folder: OutputFolder,
        job: u32,
        tell: impl Fn(FileNews) + Send + 'static,
    ) -> io::Result<JobFile> {
        let (queue, pieces) = mpsc::channel(QUEUE_PIECES);
        let (end, ended) = oneshot::channel();
        let writer = Writer {
            folder,
            job,
            newest: None,
            older_bytes: 0,
            saved: SavedOutput::default(),
            tell,
        };
        thread::Builder::new()
            .name("halter-job-output".to_owned())
            .spawn(move || {
                writer.write_all(pieces);
                // Nobody waits when the job was dropped.
                let _ = end.send(());
            })?;
        Ok(JobFile { queue, ended })
    }

    /// Hands `bytes` to the writer, and waits while it is behind. Dropping the future drops them.
    pub(crate) async fn push(&self, bytes: Vec<u8>) {
        // It fails once the writer has stopped, which `tell` was told of.
        let _ = self.queue.send(bytes).await;
    }

    /// Waits until everything pushed is written and the files are closed.
    pub(crate) async fn finish(self) {
        drop(self.queue);
        // It fails only when the writer panicked, and then it has ended too.
        let _ = self.ended.await;
    }
}

/// What the writer's thread works with.
struct Writer<T> {
    folder: OutputFolder,
    job: u32,
    newest: Option<Newest>,
    /// How many bytes `job-N.old.txt` holds.
    older_bytes: u64,
    saved: SavedOutput,
    tell: T,
}

/// The open file with the newest output, and how many bytes it holds.
struct Newest {
    file: File,
    bytes: u64,
}

impl<T: Fn(FileNews)> Writer<T> {
    /// Writes each piece until the queue closes or a write fails. After a failure too, `job-N.txt`
    /// is the file with the newest output.
    fn write_all(mut self, mut pieces: mpsc::Receiver<Vec<u8>>) {
        while let Some(piece) = pieces.blocking_recv() {
            let mut left = piece.as_slice();
            while !left.is_empty() {
                match self.write_some(left) {
                    Ok(written) => left = &left[written..],
                    Err(why) => {
                        self.bring_back();
                        self.leave_word(&why);
                        (self.tell)(FileNews::Ended(why));
                        return;
                    }
                }
            }
        }
    }

    /// Writes down why the files hold no more from now on. It is a few bytes, so it is not counted
    /// against the limits.
    fn leave_word(&self, why: &NotSaved) {
        let file = self.folder.new_file(&not_saved_file(self.job));
        // Where nothing can be written, the model is told all the same.
        let _ = file.and_then(|mut file| file.write_all(why.reason().as_bytes()));
    }

    /// Gives the older file the name of the newest when a new one was not begun.
    fn bring_back(&mut self) {
        if self.newest.is_none() && self.older_bytes > 0 {
            let folder = self.folder.path();
            let renamed = fs::rename(
                folder.join(older_job_file(self.job)),
                folder.join(job_file(self.job)),
            );
            // Without it the file is there under its older name, as was told.
            if renamed.is_ok() {
                self.saved.has_older = false;
                (self.tell)(FileNews::Saved(self.saved));
            }
        }
    }

    /// Writes as much of `bytes` as the newest file still takes, and returns how many that were.
    fn write_some(&mut self, bytes: &[u8]) -> Result<usize, NotSaved> {
        let failed = |error: io::Error| NotSaved::WriteFailed(error.to_string());
        let most = self.folder.most_per_file();
        let held = self.newest.as_ref().map_or(0, |newest| newest.bytes);
        let is_full = held >= most;
        let room = usize::try_from(if is_full { most } else { most - held }).unwrap_or(usize::MAX);
        let piece = &bytes[..bytes.len().min(room)];
        let size = piece.len() as u64;
        if !self
            .folder
            .disk_takes(size)
            .map_err(NotSaved::WriteFailed)?
        {
            return Err(NotSaved::DiskNearlyFull);
        }
        if is_full {
            self.set_aside().map_err(failed)?;
        }
        if size == 0 || !self.folder.take_room(size) {
            return Err(NotSaved::SessionLimitReached);
        }
        let newest = match &mut self.newest {
            Some(newest) => newest,
            None => self.newest.insert(Newest {
                file: self.folder.new_file(&job_file(self.job)).map_err(failed)?,
                bytes: 0,
            }),
        };
        newest.file.write_all(piece).map_err(failed)?;
        newest.bytes += size;
        Ok(piece.len())
    }

    /// Puts the full newest file in the place of the older one, which is gone then.
    fn set_aside(&mut self) -> io::Result<()> {
        let Some(newest) = self.newest.take() else {
            return Ok(());
        };
        let folder = self.folder.path();
        fs::rename(
            folder.join(job_file(self.job)),
            folder.join(older_job_file(self.job)),
        )?;
        self.folder.give_back(self.older_bytes);
        self.saved = SavedOutput {
            has_older: true,
            start_is_gone: self.older_bytes > 0,
        };
        (self.tell)(FileNews::Saved(self.saved));
        self.older_bytes = newest.bytes;
        Ok(())
    }
}
