//! The lock that lets one session at a time work on a store.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use crate::clock::Clock;

/// The file that carries the lock, inside the store.
const LOCK_FILE: &str = "halter.lock";

/// How long a session waits for another one's snapshot before it gives up.
pub const LOCK_WAIT: Duration = Duration::from_secs(10);

/// How long to wait between two tries. It is short next to a snapshot, and long enough that
/// waiting costs no processor time worth counting.
const BETWEEN_TRIES: Duration = Duration::from_millis(20);

/// A store's lock, held until this value and every copy of its file that a child process
/// inherited are closed.
///
/// The system lets go of the lock when the last holder ends, however it ends, so a killed Halter
/// never leaves one behind. While a git that Halter started is still running with the file
/// open, the store stays locked even when Halter has died.
#[derive(Debug)]
pub struct StoreLock {
    file: File,
}

/// Why a store's lock was not taken.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// Another process held it for the whole wait.
    #[error("another session kept the checkpoint store busy for {} seconds", LOCK_WAIT.as_secs())]
    Busy,
    /// The lock's file could not be opened or locked.
    #[error("the checkpoint store's lock cannot be used: {0}")]
    Io(#[from] io::Error),
}

impl StoreLock {
    /// Takes the lock of the store in the folder `store`, which must exist, waiting at most
    /// [`LOCK_WAIT`] on `clock` while another process holds it.
    ///
    /// Dropping the future stops the wait and takes nothing.
    pub async fn take(store: &Path, clock: &impl Clock) -> Result<StoreLock, LockError> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(store.join(LOCK_FILE))?;
        let mut waited = Duration::ZERO;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(StoreLock { file }),
                Err(TryLockError::WouldBlock) if waited >= LOCK_WAIT => {
                    return Err(LockError::Busy);
                }
                Err(TryLockError::WouldBlock) => clock.sleep(BETWEEN_TRIES).await,
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            waited += BETWEEN_TRIES;
        }
    }

    /// The file whose copies keep the store locked, for passing to a child process.
    pub fn file(&self) -> &File {
        &self.file
    }
}
