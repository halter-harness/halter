//! Tests of who may use a checkpoint store when.
//!
//! No test in this file starts a process. A process that another test starts holds a copy of
//! every open file for a moment, and a copy of the lock's file keeps the store locked.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use halter_core::checkpoint_store::store_lock::{LOCK_WAIT, LockError, StoreLock};
use halter_core::clock::ManualClock;

/// A made-up store's folder, removed when the test ends.
struct Store(PathBuf);

impl Store {
    fn new() -> Store {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "store-lock-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&folder).expect("the build's temporary folder is writable");
        Store(folder)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // A folder left in the build's temporary folder is harmless.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn clock() -> ManualClock {
    ManualClock::new("2027-01-10T09:00:00Z".parse().expect("the time is valid"))
}

#[tokio::test]
async fn a_second_session_waits_for_the_lock_and_gives_up_after_ten_seconds() {
    let store = Store::new();
    let clock = clock();
    let held = StoreLock::take(&store.0, &clock).await.unwrap();

    let start = clock.clone();
    let waiting = StoreLock::take(&store.0, &clock);
    let pass_time = async {
        let mut passed = Duration::ZERO;
        let step = Duration::from_millis(20);
        while passed < LOCK_WAIT {
            start.advance_through_sleep(step).await;
            passed += step;
        }
    };
    let (taken, ()) = tokio::join!(waiting, pass_time);
    assert!(matches!(taken, Err(LockError::Busy)), "{taken:?}");

    drop(held);
    assert!(StoreLock::take(&store.0, &clock).await.is_ok());
}

#[tokio::test]
async fn a_waiting_session_gets_the_lock_once_it_is_free() {
    let store = Store::new();
    let clock = clock();
    let held = StoreLock::take(&store.0, &clock).await.unwrap();
    let mover = clock.clone();
    let waiting = StoreLock::take(&store.0, &clock);
    let release = async {
        mover.advance_through_sleep(Duration::from_millis(20)).await;
        drop(held);
    };
    let (taken, ()) = tokio::join!(waiting, release);
    assert!(taken.is_ok(), "{taken:?}");
}

#[tokio::test]
async fn the_store_stays_locked_while_a_copy_of_the_locks_file_is_open() {
    let store = Store::new();
    let held = StoreLock::take(&store.0, &clock()).await.unwrap();
    // A child process that is given the file has such a copy.
    let copy = held.file().try_clone().unwrap();
    drop(held);

    let again = fs::File::open(store.0.join("halter.lock")).unwrap();
    assert!(again.try_lock().is_err());
    drop(copy);
    assert!(again.try_lock().is_ok());
}
