//! A lock that one process at a time holds on a file, taken with a wait on the clock.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use crate::clock::Clock;

/// How long to wait between two tries. It is short next to what a holder does, and long enough
/// that waiting costs no processor time worth counting.
const BETWEEN_TRIES: Duration = Duration::from_millis(20);

/// A lock on a file, held until this value is dropped.
///
/// The system lets go of the lock when the last process with the file open ends, however it
/// ends, so a killed Halter never leaves one behind.
#[derive(Debug)]
pub(crate) struct FileLock {
    file: File,
}

impl FileLock {
    /// Takes the lock on the file at `path`, which is made when missing, waiting at most
    /// `longest` on `clock` while another process holds it. None when it was held all that time.
    ///
    /// Dropping the future stops the wait and takes nothing.
    pub(crate) async fn take(
        path: &Path,
        longest: Duration,
        clock: &impl Clock,
    ) -> io::Result<Option<FileLock>> {
        let mut waited = Duration::ZERO;
        loop {
            if let Some(lock) = FileLock::try_take(path)? {
                return Ok(Some(lock));
            }
            if waited >= longest {
                return Ok(None);
            }
            clock.sleep(BETWEEN_TRIES).await;
            waited += BETWEEN_TRIES;
        }
    }

    /// Takes the lock on the file at `path`, which is made when missing, or returns none while
    /// another process holds it.
    pub(crate) fn try_take(path: &Path) -> io::Result<Option<FileLock>> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(FileLock { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// The file whose copies keep the lock held, for passing to a child process.
    pub(crate) fn file(&self) -> &File {
        &self.file
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Closing the file is not enough. A process that another thread is just starting has a
        // copy of every open file until its program runs. When this fails, closing still counts.
        let _ = self.file.unlock();
    }
}
