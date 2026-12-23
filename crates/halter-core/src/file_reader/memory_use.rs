//! Watches how much memory a reader uses, on macOS, which refuses to limit it.

use std::process::Stdio;
use std::sync::PoisonError;
use std::time::Duration;

use tokio::process::Command;

use crate::clock::Clock;
use crate::file_reader::ReadFailure;
use crate::tool::shell::STARTING;

/// How long to wait from one look to the next.
const BETWEEN_LOOKS: Duration = Duration::from_millis(100);

/// How long one look may take.
const LOOK_LIMIT: Duration = Duration::from_secs(1);

/// How many looks in a row may show nothing. One does when the reader has just ended.
const MOST_MISSED_LOOKS: u32 = 3;

/// Waits until `process` uses more than `most` bytes of memory, or its memory cannot be seen, and
/// says which.
pub(super) async fn trouble(process: Option<u32>, most: u64, clock: &impl Clock) -> ReadFailure {
    let mut missed = 0;
    while missed < MOST_MISSED_LOOKS {
        clock.sleep(BETWEEN_LOOKS).await;
        let used = tokio::select! {
            used = used_by(process) => used,
            () = clock.sleep(LOOK_LIMIT) => None,
        };
        match used {
            Some(used) if used > most => return ReadFailure::OutOfMemory,
            Some(_) => missed = 0,
            None => missed += 1,
        }
    }
    ReadFailure::MemoryNotSeen
}

/// How many bytes of memory `process` uses now. None when that cannot be seen, whatever the
/// reason, since the caller stops the reader for each of them.
async fn used_by(process: Option<u32>) -> Option<u64> {
    let mut look = Command::new("/bin/ps");
    look.args(["-o", "rss=", "-p", &process?.to_string()])
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let started = {
        // The lock guards no data, so one a panicking thread left poisoned is still sound.
        let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
        look.spawn()
    };
    let printed = started.ok()?.wait_with_output().await.ok()?.stdout;
    let kibibytes: u64 = str::from_utf8(&printed).ok()?.trim().parse().ok()?;
    kibibytes.checked_mul(1024)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    #[tokio::test]
    async fn a_process_whose_memory_cannot_be_seen_is_trouble_after_three_looks() {
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let time = async {
            for _ in 0..3 {
                clock.advance_through_sleep(BETWEEN_LOOKS).await;
            }
        };
        let (trouble, ()) = tokio::join!(trouble(None, 1, &clock), time);
        assert_eq!(trouble, ReadFailure::MemoryNotSeen);
        assert!(used_by(Some(std::process::id())).await.unwrap() > 0);
    }
    #[tokio::test]
    async fn a_process_within_its_memory_is_looked_at_again_and_again() {
        let clock = ManualClock::new("2027-01-10T09:00:00Z".parse().unwrap());
        let time = async {
            // The next wait starts only once a look is over.
            for _ in 0..5 {
                clock.advance_through_sleep(BETWEEN_LOOKS).await;
            }
        };
        tokio::select! {
            trouble = trouble(Some(std::process::id()), u64::MAX, &clock) => panic!("{trouble}"),
            () = time => {}
        }
    }
}
