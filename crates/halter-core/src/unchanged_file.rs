//! Reads a file only when it still holds the bytes that Halter knows it by.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use nix::fcntl::OFlag;

use crate::sha256::sha256_hex;

/// The bytes of the file at `path` when it has `size` bytes and their SHA-256 is `sha256`.
/// Anything else gives none: a file that changed, is gone, is a link, is no regular file or can't
/// be read.
///
/// It never waits on a named pipe and reads no more than `size` bytes and one.
pub(crate) fn read_unchanged(path: &Path, size: u64, sha256: &str) -> Option<Vec<u8>> {
    let opened = File::options()
        .read(true)
        .custom_flags((OFlag::O_NONBLOCK | OFlag::O_NOFOLLOW).bits())
        .open(path)
        .ok()?;
    let details = opened.metadata().ok()?;
    if !details.is_file() || details.len() != size {
        return None;
    }
    let mut bytes = Vec::new();
    opened
        .take(size.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (sha256_hex(&bytes) == sha256).then_some(bytes)
}
