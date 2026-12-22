//! The lock that lets one session at a time work on a store.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use crate::clock::Clock;

/// The file that carries the lock, inside the store.
const LOCK_FILE: &str = "halter.lock";

/// The file that carries the lock of tidying, inside the store.
const TIDYING_LOCK_FILE: &str = "tidying.lock";

/// How long a session waits for another one's snapshot before it gives up.
pub const LOCK_WAIT: Duration = Duration::from_secs(10);

/// How long to wait between two tries. It is short next to a snapshot, and long enough that
/// waiting costs no processor time worth counting.
const BETWEEN_TRIES: Duration = Duration::from_millis(20);

/// A lock on a store, held until this value is dropped. Every git that got a copy of its file
/// has ended by then.
///
/// The system lets go of the lock when the last holder ends, however it ends, so a killed Halter
/// never leaves one behind. While a git that a killed Halter started is still running with the
/// file open, the store stays locked.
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
        let file = lock_file(&store.join(LOCK_FILE))?;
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

    /// Takes the lock of the store in the folder `store`, or returns none while another process
    /// holds it.
    pub(crate) fn try_take(store: &Path) -> io::Result<Option<StoreLock>> {
        try_lock(&store.join(LOCK_FILE))
    }

    /// Takes the lock under which one session at a time tidies the store in the folder `store`,
    /// or returns none while another session has it. It keeps nobody from taking snapshots.
    pub(crate) fn try_take_tidying(store: &Path) -> io::Result<Option<StoreLock>> {
        try_lock(&store.join(TIDYING_LOCK_FILE))
    }

    /// The file whose copies keep the store locked, for passing to a child process.
    pub fn file(&self) -> &File {
        &self.file
    }
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        // Closing the file is not enough. A process that another thread is just starting has a
        // copy of every open file until its program runs. When this fails, closing still counts.
        let _ = self.file.unlock();
    }
}

fn try_lock(path: &Path) -> io::Result<Option<StoreLock>> {
    let file = lock_file(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(StoreLock { file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

fn lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}
