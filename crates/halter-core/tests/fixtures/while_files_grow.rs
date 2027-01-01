//! Waits for work that says nothing for a long time, by what it writes meanwhile.

use std::fs;
use std::path::PathBuf;
use std::pin::pin;
use std::time::Duration;

/// Waits for `work`, and fails when it isn't done and none of `files` has grown for 3 seconds. A busy
/// machine starts programs slowly, and a session starts many between two events. Work that goes on
/// without an end fails after ten times that.
pub(crate) async fn while_files_grow<T>(files: &[PathBuf], work: impl Future<Output = T>) -> T {
    let mut work = pin!(work);
    let mut bytes_before = bytes_in(files);
    for _ in 0..10 {
        if let Ok(done) = tokio::time::timeout(Duration::from_secs(3), &mut work).await {
            return done;
        }
        let bytes = bytes_in(files);
        assert!(bytes > bytes_before, "nothing happened for 3 seconds");
        bytes_before = bytes;
    }
    panic!("the work goes on and on");
}

fn bytes_in(files: &[PathBuf]) -> u64 {
    files
        .iter()
        .map(|path| fs::metadata(path).map_or(0, |file| file.len()))
        .sum()
}
