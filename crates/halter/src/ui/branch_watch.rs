//! Notices when the project's git branch is switched while a session is open.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use halter_core::clock::Clock;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use super::git_branch::branch;

/// The time between two reads of the branch.
const BETWEEN_READS: Duration = Duration::from_secs(1);

/// The system had no thread to give for a read.
struct NotRead;

/// Reads a folder's branch every second, away from the screen's thread, since a disk that has
/// stopped answering would hold the keys up. Only one read is under way at a time.
pub(crate) struct BranchWatch<C> {
    folder: PathBuf,
    /// The branch as last told.
    known: Option<String>,
    clock: C,
    /// The next read, with the wait before it. Dropping the watch ends the wait.
    reading: JoinSet<Result<Option<String>, NotRead>>,
}

impl<C: Clock + Clone + 'static> BranchWatch<C> {
    /// Watches the branch of `folder`, which was `known` before.
    pub(crate) fn new(folder: &Path, known: Option<String>, clock: C) -> BranchWatch<C> {
        BranchWatch {
            folder: folder.to_path_buf(),
            known,
            clock,
            reading: JoinSet::new(),
        }
    }

    /// Waits until the folder is on another branch, and returns that, or none when it is on none.
    /// Dropping the future loses no switch and does not start the wait again. A read that can't be
    /// done tells nothing, and the next one follows it.
    pub(crate) async fn switched(&mut self) -> Option<String> {
        loop {
            match self.reading.join_next().await {
                None => self.read_later(),
                Some(read) => {
                    let read = read.expect("the wait does not panic, and only a drop cancels it");
                    if let Ok(now) = read
                        && now != self.known
                    {
                        self.known.clone_from(&now);
                        return now;
                    }
                }
            }
        }
    }

    /// Starts the wait for the next read, with the read after it.
    fn read_later(&mut self) {
        let clock = self.clock.clone();
        let folder = self.folder.clone();
        self.reading.spawn(async move {
            clock.sleep(BETWEEN_READS).await;
            let (done, read) = oneshot::channel();
            // Tokio's own threads for this panic when the system has no thread left to give.
            let reader = thread::Builder::new().spawn(move || {
                // Nobody waits for the read once the session has closed.
                let _ = done.send(branch(&folder));
            });
            match reader {
                Ok(_) => read.await.map_err(|_| NotRead),
                Err(_) => Err(NotRead),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use halter_core::clock::ManualClock;
    use jiff::Timestamp;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// Puts `folder` on `branch` in one step, as git does.
    fn switch(folder: &Path, branch: &str) {
        let lock = folder.join(".git/HEAD.lock");
        fs::write(&lock, format!("ref: refs/heads/{branch}\n")).unwrap();
        fs::rename(lock, folder.join(".git/HEAD")).unwrap();
    }

    /// The next switch that `watch` tells, as `clock` runs on.
    async fn next(watch: &mut BranchWatch<ManualClock>, clock: &ManualClock) -> Option<String> {
        let run_on = async {
            loop {
                clock.advance_through_sleep(SECOND).await;
            }
        };
        tokio::select! {
            told = watch.switched() => told,
            () = run_on => unreachable!("the clock runs on for ever"),
        }
    }

    #[tokio::test]
    async fn a_switched_branch_is_told_once() {
        let folder = std::env::temp_dir().join(format!("halter-switched-{}", std::process::id()));
        fs::create_dir_all(folder.join(".git")).unwrap();
        switch(&folder, "main");
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let mut watch = BranchWatch::new(&folder, Some("main".to_owned()), clock.clone());

        // The second wait begins only once the first read has found nothing to tell.
        tokio::select! {
            told = watch.switched() => panic!("no switch, but {told:?} was told"),
            () = async {
                clock.advance_through_sleep(SECOND).await;
                clock.advance_through_sleep(SECOND).await;
            } => {}
        }
        switch(&folder, "new-look");
        assert_eq!(next(&mut watch, &clock).await.as_deref(), Some("new-look"));
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(next(&mut watch, &clock).await, None);
    }

    #[tokio::test]
    async fn a_wait_that_is_left_and_taken_up_again_does_not_start_over() {
        let clock = ManualClock::new(Timestamp::UNIX_EPOCH);
        let nowhere = Path::new("/no/such/folder");
        let mut watch = BranchWatch::new(nowhere, Some("main".to_owned()), clock.clone());
        tokio::select! {
            biased;
            told = watch.switched() => panic!("{told:?} was told before its time"),
            () = tokio::task::yield_now() => {}
        }
        clock.advance(Duration::from_millis(600));

        let the_rest = clock.advance_through_sleep(Duration::from_millis(400));
        let (told, ()) = tokio::join!(watch.switched(), the_rest);

        assert_eq!(told, None);
    }
}
