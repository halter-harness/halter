//! A lock that one process at a time holds on a file, taken with a wait on the clock.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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
pub struct FileLock {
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
    /// another process holds it. A holder may delete the file.
    pub fn try_take(path: &Path) -> io::Result<Option<FileLock>> {
        loop {
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(path)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(error)) => return Err(error),
            }
            if leads_to(path, &file)? {
                return Ok(Some(FileLock { file }));
            }
        }
    }

    /// The file whose copies keep the lock held, for passing to a child process.
    pub(crate) fn file(&self) -> &File {
        &self.file
    }
}

/// Whether `path` still leads to `file`. The holder before can have deleted it after it was opened here,
/// and then the next process would lock another file.
fn leads_to(path: &Path, file: &File) -> io::Result<bool> {
    let locked = file.metadata()?;
    match fs::metadata(path) {
        Ok(there) => Ok((there.dev(), there.ino()) == (locked.dev(), locked.ino())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Closing the file is not enough. A process that another thread is just starting has a
        // copy of every open file until its program runs. When this fails, closing still counts.
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_on_a_file_that_was_deleted_in_the_meantime_counts_for_nothing() {
        let path = std::env::temp_dir().join(format!("halter-file-lock-{}", std::process::id()));
        let opened = File::create(&path).unwrap();
        assert!(leads_to(&path, &opened).unwrap());
        fs::remove_file(&path).unwrap();
        assert!(!leads_to(&path, &opened).unwrap());
        let lock = FileLock::try_take(&path).unwrap().unwrap();
        assert!(!leads_to(&path, &opened).unwrap());
        assert!(leads_to(&path, lock.file()).unwrap());
        assert!(FileLock::try_take(&path).unwrap().is_none());
        // A place that can't be looked at is a failure and no deleted file.
        assert!(leads_to(&path.join("inside-a-file"), &opened).is_err());
        fs::remove_file(&path).unwrap();
    }
}
