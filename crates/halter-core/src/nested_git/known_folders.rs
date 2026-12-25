//! What a search remembers of folders with many names, so that the next one need not read them again
//! while they are as they were.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nix::sys::statfs::{Statfs, statfs};
use serde::{Deserialize, Serialize};

use super::folders::{Entry, is_git_name};

/// The fewest names for which a folder is remembered. A smaller one is read about as fast as it is
/// asked whether it changed.
const WORTH_KNOWING: usize = 100;

/// How long ago a folder must have changed to be remembered. The disk's clock moves in steps, so a
/// change right after the search can have the same time as one right before it.
const SETTLED: Duration = Duration::from_secs(1);

/// A folder with many names, and nothing among them that a search looks for.
///
/// What makes it another one is a new, removed or renamed name, and the disk gives the folder a new
/// time of change for each. No program can set that time, unlike the time of its last write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownFolder {
    path: String,
    stamp: Stamp,
    /// The folders in it.
    folders: Vec<String>,
    /// How many files and folders are in it.
    names: usize,
}

/// What a disk says of a folder, which is another when a name in it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    disk: u64,
    inode: u64,
    /// When it changed, in seconds and nanoseconds.
    changed: (i64, i64),
}

impl Stamp {
    /// None when there is no folder at `path`, or it can't be looked at.
    fn of(path: &Path) -> Option<Stamp> {
        let about = fs::symlink_metadata(path)
            .ok()
            .filter(fs::Metadata::is_dir)?;
        Some(Stamp {
            disk: about.dev(),
            inode: about.ino(),
            changed: (about.ctime(), about.ctime_nsec()),
        })
    }

    /// Whether every change after `now` gives the folder another stamp.
    fn is_settled(&self, now: SystemTime) -> bool {
        let latest = now.checked_sub(SETTLED);
        let latest = latest.and_then(|latest| latest.duration_since(UNIX_EPOCH).ok());
        latest.is_some_and(|latest| {
            i64::try_from(latest.as_secs()).is_ok_and(|latest| self.changed.0 < latest)
        })
    }
}

impl KnownFolder {
    /// The folder at `path`, in which `entries` were found after `now`. None when it is not worth
    /// it, when it holds something that a search looks for, or when it could change without a sign.
    ///
    /// Call it after the names were read. What changed since then has a time after `now`.
    pub(super) fn of(path: &Path, entries: &[Entry], now: SystemTime) -> Option<KnownFolder> {
        let is_plain = |entry: &Entry| !entry.kind.is_symlink() && !is_git_name(&entry.name);
        if entries.len() < WORTH_KNOWING || !entries.iter().all(is_plain) {
            return None;
        }
        let stamp = Stamp::of(path).filter(|stamp| stamp.is_settled(now))?;
        if !keeps_times(&statfs(path).ok()?) {
            return None;
        }
        let folders = entries.iter().filter(|entry| entry.kind.is_dir());
        let folders = folders.map(|entry| entry.name.to_str().map(str::to_owned));
        Some(KnownFolder {
            path: path.to_str()?.to_owned(),
            stamp,
            folders: folders.collect::<Option<_>>()?,
            names: entries.len(),
        })
    }

    /// Whether it lies in a folder with Git's name, or is one.
    pub(crate) fn is_in_git(&self) -> bool {
        Path::new(&self.path).iter().any(is_git_name)
    }

    /// The paths of the folders in it.
    pub(super) fn folders(&self) -> impl Iterator<Item = PathBuf> {
        let path = Path::new(&self.path);
        self.folders.iter().map(|name| path.join(name))
    }

    /// How many files and folders are in it.
    pub(super) fn names(&self) -> usize {
        self.names
    }
}

/// The folders that the last search remembered, by their paths.
#[derive(Debug, Default)]
pub(super) struct KnownFolders(BTreeMap<OsString, KnownFolder>);

impl KnownFolders {
    pub(super) fn new(known: Vec<KnownFolder>) -> KnownFolders {
        let by_path = known.into_iter();
        KnownFolders(
            by_path
                .map(|known| (OsString::from(&known.path), known))
                .collect(),
        )
    }

    /// The folder at `path`, when it is known and nothing in it is new, gone or renamed.
    pub(super) fn unchanged(&self, path: &Path) -> Option<&KnownFolder> {
        let known = self.0.get(AsRef::<OsStr>::as_ref(path))?;
        (Stamp::of(path)? == known.stamp).then_some(known)
    }
}

/// Whether a disk gives a folder a new time for each change, which no program can set. Others, such
/// as those of a camera or in a network, keep no such time or take it from another computer.
#[cfg(target_os = "linux")]
fn keeps_times(disk: &Statfs) -> bool {
    use nix::sys::statfs::{
        BTRFS_SUPER_MAGIC, EXT4_SUPER_MAGIC, OVERLAYFS_SUPER_MAGIC, TMPFS_MAGIC, XFS_SUPER_MAGIC,
    };
    [
        BTRFS_SUPER_MAGIC,
        EXT4_SUPER_MAGIC,
        OVERLAYFS_SUPER_MAGIC,
        TMPFS_MAGIC,
        XFS_SUPER_MAGIC,
    ]
    .contains(&disk.filesystem_type())
}

/// Whether a disk gives a folder a new time for each change, which no program can set. Others, such
/// as those of a camera or in a network, keep no such time or take it from another computer.
#[cfg(target_os = "macos")]
fn keeps_times(disk: &Statfs) -> bool {
    disk.filesystem_type_name() == "apfs"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_disk_that_keeps_times_is_trusted() {
        let is_trusted = |path: &str| keeps_times(&statfs(path).unwrap());
        assert!(is_trusted(env!("CARGO_MANIFEST_DIR")));
        assert!(!is_trusted("/dev/fd/"));
    }

    #[test]
    fn a_folder_lies_in_git_by_the_name_of_any_around_it() {
        let is_in_git = |path: &str| {
            let stamp = Stamp {
                disk: 1,
                inode: 2,
                changed: (3, 4),
            };
            let known = KnownFolder {
                path: path.to_owned(),
                stamp,
                folders: Vec::new(),
                names: WORTH_KNOWING,
            };
            known.is_in_git()
        };
        assert!(is_in_git("/work/lib/.GIT/objects/00"));
        assert!(!is_in_git("/work/.github/files"));
    }
}
