//! The lock that lets one session at a time work on a store.

use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

use crate::clock::Clock;
use crate::file_lock::FileLock;

/// The file that carries the lock, inside the store.
const LOCK_FILE: &str = "halter.lock";

/// The file that carries the lock of tidying, inside the store.
const TIDYING_LOCK_FILE: &str = "tidying.lock";

/// How long a session waits for another one's snapshot before it gives up.
pub const LOCK_WAIT: Duration = Duration::from_secs(10);

/// A lock on a store, held until this value is dropped. Every git that got a copy of its file
/// has ended by then.
///
/// The system lets go of the lock when the last holder ends, however it ends, so a killed Halter
/// never leaves one behind. While a git that a killed Halter started is still running with the
/// file open, the store stays locked.
#[derive(Debug)]
pub struct StoreLock(FileLock);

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
        FileLock::take(&store.join(LOCK_FILE), LOCK_WAIT, clock)
            .await?
            .map(StoreLock)
            .ok_or(LockError::Busy)
    }

    /// Takes the lock of the store in the folder `store`, or returns none while another process
    /// holds it.
    pub(crate) fn try_take(store: &Path) -> io::Result<Option<StoreLock>> {
        Ok(FileLock::try_take(&store.join(LOCK_FILE))?.map(StoreLock))
    }

    /// Takes the lock under which one session at a time tidies the store in the folder `store`,
    /// or returns none while another session has it. It keeps nobody from taking snapshots.
    pub(crate) fn try_take_tidying(store: &Path) -> io::Result<Option<StoreLock>> {
        Ok(FileLock::try_take(&store.join(TIDYING_LOCK_FILE))?.map(StoreLock))
    }

    /// Notes that a command waits at `now` for the store in the folder `store`, or will in a moment,
    /// so that work which nobody waits for can stay out of its way. It needs no lock, so that such
    /// work hears of the command before it is done.
    pub(crate) fn note_a_command(store: &Path, now: Timestamp) -> io::Result<()> {
        let since_1970 = now.duration_since(Timestamp::UNIX_EPOCH).unsigned_abs();
        let file = File::options().append(true).open(store.join(LOCK_FILE))?;
        file.set_modified(SystemTime::UNIX_EPOCH + since_1970)
    }

    /// Takes back the last note of a command on the store in the folder `store`, for a command that
    /// waits for the very work that the note keeps away.
    pub(crate) fn forget_the_command(store: &Path) -> io::Result<()> {
        StoreLock::note_a_command(store, Timestamp::UNIX_EPOCH)
    }

    /// When a command last waited for the store in the folder `store`, or a little before that when
    /// the lock's file is new.
    pub(crate) fn last_command(store: &Path) -> io::Result<Timestamp> {
        let noted = fs::metadata(store.join(LOCK_FILE))?.modified()?;
        Timestamp::try_from(noted).map_err(io::Error::other)
    }

    /// The file whose copies keep the store locked, for passing to a child process.
    pub fn file(&self) -> &File {
        self.0.file()
    }
}
