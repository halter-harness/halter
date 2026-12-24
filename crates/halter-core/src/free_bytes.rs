//! Asks the system how much room a disk has left.

use std::io;
use std::path::Path;

use nix::sys::statvfs::statvfs;

/// How many bytes are free for this user on the disk that holds `path`, which has to exist.
pub(crate) fn free_bytes(path: &Path) -> io::Result<u64> {
    let stats = statvfs(path)?;
    Ok(widened(stats.blocks_available()).saturating_mul(widened(stats.fragment_size())))
}

/// A count of a platform's own integer type as a u64. The types differ between Linux and macOS,
/// and a u64 holds each of them.
fn widened<T: Into<u64>>(count: T) -> u64 {
    count.into()
}
