//! What a search remembers of folders with many names, so that the next one need not read them again
//! while they are as they were.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nix::sys::statfs::{Statfs, fstatfs};
use serde::{Deserialize, Serialize};

use super::folders::{Entry, Listed, is_git_name, looks_like_git_folder};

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
        let about = fs::symlink_metadata(path).ok()?;
        about.is_dir().then(|| Stamp::in_metadata(&about))
    }

    fn in_metadata(about: &Metadata) -> Stamp {
        Stamp {
            disk: about.dev(),
            inode: about.ino(),
            changed: (about.ctime(), about.ctime_nsec()),
        }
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
    /// The folder that was `listed` at `path` after `now`. None when it is not worth it, when it
    /// holds something that a search looks for, or when it could change without a sign.
    ///
    /// Everything it says is of the folder whose names were read, also when another one is at the
    /// path by now. That other one has another inode, so it is read when it is still there.
    pub(super) fn of(path: &Path, listed: &Listed, now: SystemTime) -> Option<KnownFolder> {
        let names = &listed.names;
        let is_plain = |entry: &Entry| !entry.kind.is_symlink() && !is_git_name(&entry.name);
        if names.len() < WORTH_KNOWING
            || !names.iter().all(is_plain)
            || looks_like_git_folder(names)
        {
            return None;
        }
        let folder = listed.folder.fd().ok()?;
        if !keeps_times(&fstatfs(folder).ok()?) {
            return None;
        }
        let folder = File::from(folder.try_clone_to_owned().ok()?);
        // A name that came or went after they were read gave the folder a time after `now`.
        let stamp = Stamp::in_metadata(&folder.metadata().ok()?);
        if !stamp.is_settled(now) {
            return None;
        }
        let folders = names.iter().filter(|entry| entry.kind.is_dir());
        let folders = folders.map(|entry| entry.name.to_str().map(str::to_owned));
        Some(KnownFolder {
            path: path.to_str()?.to_owned(),
            stamp,
            folders: folders.collect::<Option<_>>()?,
            names: names.len(),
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
        BTRFS_SUPER_MAGIC, EXT4_SUPER_MAGIC, FsType, OVERLAYFS_SUPER_MAGIC, TMPFS_MAGIC,
    };
    // The library does not name it in a build with musl.
    const XFS: FsType = FsType(0x5846_5342);
    [
        BTRFS_SUPER_MAGIC,
        EXT4_SUPER_MAGIC,
        OVERLAYFS_SUPER_MAGIC,
        TMPFS_MAGIC,
        XFS,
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
    use std::path::PathBuf;

    use nix::sys::statfs::statfs;
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    use super::super::folders::list;
    use super::*;

    /// A folder for one test, removed when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let folder = format!("known-folders-{name}-{}", std::process::id());
            let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/tmp")
                .join(folder);
            fs::create_dir_all(&scratch).expect("the build's folder is writable");
            Scratch(scratch.canonicalize().expect("it was just made"))
        }

        /// Makes `folder` with so many files in it that it is worth to know.
        fn fill(&self, folder: &str) -> PathBuf {
            let folder = self.0.join(folder);
            fs::create_dir_all(&folder).expect("the build's folder is writable");
            for file in 0..WORTH_KNOWING {
                fs::write(folder.join(file.to_string()), "").expect("it is writable");
            }
            folder
        }

        /// The disk's clock moves in steps of some milliseconds. Returns once it has.
        fn let_the_clock_move(&self) {
            let file = self.0.join("clock");
            let time = || {
                fs::write(&file, "").expect("it is writable");
                let about = fs::metadata(&file).expect("it is there");
                (about.ctime(), about.ctime_nsec())
            };
            let before = time();
            while time() == before {}
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // What stays behind lies in the build's own temporary folder.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn exchange(one: &Path, other: &Path) {
        renameat_with(CWD, one, CWD, other, RenameFlags::EXCHANGE).expect("the disk can do it");
    }

    #[test]
    fn a_folder_that_took_the_place_of_the_one_that_was_read_is_not_taken_for_it() {
        let scratch = Scratch::new("exchange");
        let (read, other) = (scratch.fill("p/x"), scratch.fill("q/x"));
        fs::create_dir(other.join(".git")).unwrap();
        let listed = list(&read).unwrap();
        // Their own times stay, since only the folders around them change.
        exchange(&scratch.0.join("p"), &scratch.0.join("q"));
        let later = SystemTime::now() + Duration::from_secs(3600);
        let known = KnownFolder::of(&read, &listed, later).unwrap();
        let known = KnownFolders::new(vec![known]);
        assert_eq!(known.unchanged(&read), None);
        exchange(&scratch.0.join("p"), &scratch.0.join("q"));
        assert!(known.unchanged(&read).is_some());
    }

    #[test]
    fn every_new_gone_or_changed_name_gives_a_folder_another_stamp() {
        let scratch = Scratch::new("stamps");
        let folder = scratch.fill("folder");
        let at = |name: &str| folder.join(name);
        let outside = scratch.0.join("outside");
        fs::create_dir(&outside).unwrap();
        let changes: [(&str, &dyn Fn()); 9] = [
            ("a new file", &|| fs::write(at("new"), "").unwrap()),
            ("a new folder", &|| fs::create_dir(at("a")).unwrap()),
            ("another name", &|| fs::rename(at("a"), at("b")).unwrap()),
            ("another case", &|| fs::rename(at("b"), at("B")).unwrap()),
            ("a link", &|| {
                std::os::unix::fs::symlink("0", at("link")).unwrap();
            }),
            ("a file and a folder that trade places", &|| {
                exchange(&at("new"), &at("B"));
            }),
            ("a file and a folder outside that trade places", &|| {
                exchange(&at("0"), &outside);
            }),
            ("one moved out", &|| {
                fs::rename(at("new"), scratch.0.join("moved")).unwrap();
            }),
            ("one moved in over another", &|| {
                fs::rename(scratch.0.join("clock"), at("1")).unwrap();
            }),
        ];
        for (what, change) in changes {
            let before = Stamp::of(&folder).unwrap();
            scratch.let_the_clock_move();
            change();
            assert_ne!(Stamp::of(&folder), Some(before), "{what}");
        }
    }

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
