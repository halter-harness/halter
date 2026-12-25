//! Makes the folder of one test, which no other test has and no earlier run left.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// Makes an empty folder where `place` puts a name that starts with `name`.
///
/// The name holds this process's id, and the system gives an id out again later. A run that was
/// killed can have left a folder of that name with a session in it, so one that is there already is
/// passed over.
pub(crate) fn new_folder(
    name: &str,
    mut place: impl FnMut(&str) -> PathBuf,
) -> io::Result<PathBuf> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    loop {
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let folder = place(&format!("{name}-{}-{count}", std::process::id()));
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

#[test]
fn a_folder_that_an_earlier_run_left_is_passed_over() {
    let parent = new_folder("halter-new-folder-test", |name| {
        std::env::temp_dir().join(name)
    });
    let parent = parent.unwrap();
    let mut left = None;
    let made = new_folder("test", |name| {
        let folder = parent.join(name);
        if left.is_none() {
            fs::create_dir(&folder).unwrap();
            left = Some(folder.clone());
        }
        folder
    });
    let made = made.unwrap();
    let is_there = made.is_dir();
    fs::remove_dir_all(&parent).unwrap();
    assert!(is_there);
    assert_ne!(Some(made), left);
}

#[test]
fn a_place_that_is_missing_is_an_error() {
    let missing = new_folder("test", |name| {
        std::env::temp_dir().join("halter-no-such-place").join(name)
    });
    assert_eq!(missing.unwrap_err().kind(), ErrorKind::NotFound);
}
