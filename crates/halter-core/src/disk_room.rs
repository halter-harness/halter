//! When a command has to stop because the project's disk is filling up.

use std::fmt;
use std::path::Path;

use nix::sys::statvfs::statvfs;

const GIGABYTE: u64 = 1_000_000_000;

/// The least that stays free. A command that starts with less than this can't break it, so for one
/// only the share counts.
const LEAST_FREE: u64 = GIGABYTE;

/// One part of this many has to stay of what was free when the command started.
const SHARE_LEFT: u64 = 10;

/// The free space of a disk when a command started and when it was stopped, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskFilled {
    /// What was free when the command started.
    pub before: u64,
    /// What was free when Halter stopped it.
    pub left: u64,
}

/// Goes on after "stopped because", in one line.
impl fmt::Display for DiskFilled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the project's disk was nearly full: {} free, and {} when the command started. Another \
             program may have filled it",
            Gigabytes(self.left),
            Gigabytes(self.before)
        )
    }
}

/// A size as in "0.9 GB", never above what it is.
struct Gigabytes(u64);

impl fmt::Display for Gigabytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tenths = self.0 / (GIGABYTE / 10);
        write!(f, "{}.{} GB", tenths / 10, tenths % 10)
    }
}

/// How many bytes a program without special rights can still write on the disk that holds `folder`,
/// or none when the system does not say.
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    let disk = statvfs(folder).ok()?;
    #[expect(
        clippy::useless_conversion,
        reason = "one of the two is narrower on macOS"
    )]
    let (blocks, size) = (
        u64::from(disk.blocks_available()),
        u64::from(disk.fragment_size()),
    );
    blocks.checked_mul(size)
}

/// The free space when a command is too much for the disk that had `before` bytes free as it
/// started and has `left` now: nine tenths are gone, or less than 1 GB is left where there was more.
pub(crate) fn filled(before: u64, left: u64) -> Option<DiskFilled> {
    is_too_little(before, left).then_some(DiskFilled { before, left })
}

fn is_too_little(before: u64, left: u64) -> bool {
    let least = if before < LEAST_FREE { 0 } else { LEAST_FREE };
    // On a full disk a command that takes nothing more has to run, such as one that makes room.
    left < before && (left < least || left <= before / SHARE_LEFT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_may_take_nine_tenths_but_not_the_last_gigabyte() {
        let gb = |tenths: u64| tenths * GIGABYTE / 10;
        assert!(!is_too_little(gb(1_000), gb(101)));
        assert!(is_too_little(gb(1_000), gb(100)));
        // A tenth of 5 GB is less than the gigabyte that stays.
        assert!(!is_too_little(gb(50), gb(10)));
        assert!(is_too_little(gb(50), gb(9)));
        assert!(!is_too_little(gb(10), gb(10)));
        assert!(is_too_little(gb(10), gb(9)));
        // Nothing can hold a gigabyte free where there was less.
        assert!(!is_too_little(gb(9), gb(9)));
        assert!(!is_too_little(gb(9), gb(1)));
        assert!(is_too_little(gb(9), gb(9) / 10));
        assert!(!is_too_little(0, 0));
    }

    #[test]
    fn the_system_tells_how_much_is_free() {
        let free = free_space(&std::env::temp_dir());
        assert!(free.is_some_and(|free| free > 0), "{free:?}");
        assert_eq!(free_space(Path::new("/no/such/folder")), None);
    }
}
