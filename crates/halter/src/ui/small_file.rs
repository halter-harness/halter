//! Reads a file of the workspace for the screen, without waiting and only when it is small.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use nix::fcntl::OFlag;

/// The most bytes a file may hold to be read. A larger one isn't worth the time on the screen.
pub(crate) const LARGEST_FILE: u64 = 4 * 1024 * 1024;

/// The file's text, or none when it can't be read, isn't UTF-8 or is too big to be worth it.
///
/// A command can leave a named pipe in a file's place, and a plain open would wait for its
/// writer. A pipe reads as an empty file here.
pub(crate) fn read_small_file(path: &Path) -> Option<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(OFlag::O_NONBLOCK.bits())
        .open(path)
        .ok()?;
    let mut text = String::new();
    // One byte past the limit is read, so a file that grew past it is caught.
    file.take(LARGEST_FILE + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= LARGEST_FILE).then_some(text)
}
