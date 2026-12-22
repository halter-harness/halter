//! The empty files bubblewrap makes where a sandbox keeps a missing path from being made, and
//! the lock that keeps one session from removing another's.
//!
//! bubblewrap binds over such a path, so it first makes an empty file there on the real disk.
//! Removing that file also removes the bind from every sandbox that is still running, and with
//! it the protection of the path. So a file is removed only while no sandbox in the workspace
//! holds the lock, and a Halter that was killed leaves its files for the next one.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::sha256::sha256_hex;

/// The places in a workspace where an empty file nobody may write is always a stand-in, and where
/// one left behind would break Git and the project's rules. Elsewhere it could be the user's own.
const NEVER_THE_USERS: [&str; 2] = [".git", ".halter"];

/// The lock every sandbox in one workspace holds while its stand-ins are in use.
///
/// It is a file in Halter's home, which commands cannot see, so no command can hold it. Two
/// sessions with different Halter homes do not see each other's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInLock(PathBuf);

/// A [`StandInLock`] held together with any other sandbox in the workspace, until it is dropped.
#[derive(Debug)]
pub(crate) struct HeldStandIns(File);

impl StandInLock {
    /// The lock for `workspace` in Halter's home at `halter_home`. Nothing is made until it is
    /// taken.
    pub fn new(halter_home: &Path, workspace: &Path) -> StandInLock {
        // A workspace that is not there holds no stand-in, so its name makes no difference.
        let workspace = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_owned());
        let hash = sha256_hex(workspace.as_os_str().as_encoded_bytes());
        StandInLock(
            halter_home
                .join("locks")
                .join(format!("{}.lock", &hash[..12])),
        )
    }

    /// Takes the lock for one sandbox, before its stand-ins are made. It waits only while
    /// another Halter removes a few files. Fails when the lock's file cannot be made or locked.
    pub(crate) fn hold(&self) -> io::Result<HeldStandIns> {
        let file = self.open()?;
        file.lock_shared()?;
        Ok(HeldStandIns(file))
    }

    fn open(&self) -> io::Result<File> {
        if let Some(folder) = self.0.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)?;
        }
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(&self.0)
    }
}

impl HeldStandIns {
    /// Lets the lock go, and removes the stand-ins among `paths` when no other sandbox in the
    /// workspace holds it. The last sandbox to end removes them otherwise.
    ///
    /// Call it once everything in the sandbox has ended.
    pub(crate) fn remove(&self, paths: &[PathBuf]) {
        // Taking the lock alone would keep the shared one when it fails on some systems.
        let _ = self.0.unlock();
        remove_when_alone(&self.0, paths);
    }
}

impl Drop for HeldStandIns {
    fn drop(&mut self) {
        // A process forked at the wrong moment holds a copy of the file until it starts its
        // program, and would keep the lock with it. Unlocking frees every copy.
        let _ = self.0.unlock();
    }
}

/// Removes the stand-ins a Halter that was killed left at the workspace's `.git` and `.halter`,
/// unless another session's sandbox in the workspace is using them.
///
/// Call it before a session reads anything of the workspace. A stand-in that cannot be removed
/// stays, and the policy and the sandbox's rules treat its path as missing.
pub fn remove_left_stand_ins(halter_home: &Path, workspace: &Path) {
    let left: Vec<PathBuf> = NEVER_THE_USERS
        .iter()
        .map(|name| workspace.join(name))
        .filter(|path| is_stand_in(path))
        .collect();
    if !left.is_empty()
        && let Ok(file) = StandInLock::new(halter_home, workspace).open()
    {
        remove_when_alone(&file, &left);
    }
}

/// Removes the stand-ins among `paths` while holding `lock` alone, or none when another holds it.
fn remove_when_alone(lock: &File, paths: &[PathBuf]) {
    if lock.try_lock().is_ok() {
        for path in paths {
            remove_stand_in(path);
        }
        let _ = lock.unlock();
    }
}

/// Removes `path` when it is a stand-in, and leaves any other file alone.
pub(crate) fn remove_stand_in(path: &Path) {
    if is_stand_in(path) {
        // One that cannot be removed stays, and its path still counts as missing.
        let _ = fs::remove_file(path);
    }
}

/// Whether `path` is a stand-in at the workspace's own `.git` or `.halter`, where it counts as
/// missing.
pub(crate) fn is_left_stand_in(workspace: &Path, path: &Path) -> bool {
    NEVER_THE_USERS
        .iter()
        .any(|name| path == workspace.join(name))
        && is_stand_in(path)
}

/// Whether `path` looks like a file bubblewrap made: a plain empty file nobody may write.
/// bubblewrap makes it with mode 0444, less whatever the user's umask takes away.
pub(crate) fn is_stand_in(path: &Path) -> bool {
    let Ok(metadata) = fs::symlink_metadata(path) else {
        return false;
    };
    metadata.file_type().is_file()
        && metadata.size() == 0
        && metadata.permissions().mode() & 0o222 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("halter-stand-in-{}-{name}", std::process::id()));
            fs::create_dir_all(&path).expect("the temporary folder is writable");
            Scratch(path)
        }

        fn file(&self, name: &str, text: &str, mode: u32) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, text).expect("the scratch folder is writable");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode))
                .expect("the test owns the file");
            path
        }

        fn halter_home(&self) -> PathBuf {
            self.0.join("halter-home")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_an_empty_file_nobody_may_write_is_a_stand_in() {
        let scratch = Scratch::new("which");
        assert!(is_stand_in(&scratch.file("made", "", 0o444)));
        assert!(is_stand_in(&scratch.file("strict-umask", "", 0o400)));
        assert!(!is_stand_in(&scratch.file("writable", "", 0o644)));
        assert!(!is_stand_in(&scratch.file("full", "x", 0o444)));
        assert!(!is_stand_in(&scratch.0));
        assert!(!is_stand_in(&scratch.0.join("missing")));
    }

    #[test]
    fn a_stand_in_counts_as_missing_at_the_workspaces_git_and_halter_only() {
        let scratch = Scratch::new("where");
        fs::create_dir_all(scratch.0.join("inside")).unwrap();
        for (name, is_left) in [
            (".git", true),
            (".halter", true),
            ("Makefile", false),
            ("inside/.git", false),
        ] {
            let path = scratch.file(name, "", 0o444);
            assert_eq!(is_left_stand_in(&scratch.0, &path), is_left, "{name}");
        }
    }

    #[test]
    fn left_files_are_removed_at_the_start_at_git_and_halter_only() {
        let scratch = Scratch::new("start");
        let left = [".git", ".halter"].map(|name| scratch.file(name, "", 0o444));
        let own = scratch.file("config", "", 0o444);

        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);

        assert!(left.iter().all(|path| !path.exists()));
        assert!(own.exists());
    }

    #[test]
    fn a_file_the_user_wrote_at_git_is_kept_and_no_lock_is_made() {
        let scratch = Scratch::new("own");
        let git = scratch.file(".git", "gitdir: ../elsewhere\n", 0o444);

        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);

        assert!(git.exists());
        assert!(!scratch.halter_home().exists());
    }

    #[test]
    fn the_last_sandbox_to_end_removes_the_files() {
        let scratch = Scratch::new("last");
        let git = scratch.file(".git", "", 0o444);
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        let first = lock.hold().unwrap();
        let second = lock.hold().unwrap();

        first.remove(std::slice::from_ref(&git));
        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);
        assert!(git.exists(), "another sandbox still uses it");

        second.remove(std::slice::from_ref(&git));
        assert!(!git.exists());
    }

    #[test]
    fn a_sandbox_that_was_dropped_holds_nothing() {
        let scratch = Scratch::new("dropped");
        let git = scratch.file(".git", "", 0o444);
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        drop(lock.hold().unwrap());

        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);

        assert!(!git.exists());
    }
}
