//! The empty files bubblewrap makes where a sandbox keeps a missing path from being made, and
//! the lock that keeps one session from removing another's.
//!
//! bubblewrap binds over such a path, so it first makes an empty file there on the real disk.
//! Removing that file also removes the bind from every sandbox that is still running, and with
//! it the protection of the path. So every sandbox holds a lock on its workspace and lists its
//! files there, and the last one to end removes them all. A Halter that was killed leaves its
//! list for the next one.
//!
//! The lock goes with Halter, and the sandbox of a killed Halter ends a moment later. Another
//! session that ends a command in that moment can still remove a file too early.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::mem::ManuallyDrop;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::sha256::sha256_hex;

/// The places in a workspace where an empty file nobody may write is always a stand-in, and where
/// one left behind would break Git and the project's rules. Elsewhere it could be the user's own.
const NEVER_THE_USERS: [&str; 3] = [".git", ".halter", "HEAD"];

/// The places in a workspace where the stand-in is an empty folder. Git passes over one, where it stops
/// at a file: `git add -A` fails at the device that is bound over it.
pub(crate) const STAND_IN_FOLDERS: [&str; 2] = [".git", ".halter"];

/// The lock every sandbox in one workspace holds while its stand-ins are in use.
///
/// It is a file in Halter's home, which commands cannot see, so no command can hold it. Two
/// sessions with different Halter homes do not see each other's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandInLock(PathBuf);

/// A [`StandInLock`] held together with any other sandbox in the workspace.
///
/// Dropped without a call to `remove`, it is held until Halter ends, since nobody waited for
/// the sandbox to end.
#[derive(Debug)]
pub(crate) struct HeldStandIns(ManuallyDrop<File>);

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

    /// Removes the lock's file, if there is one. Only for a workspace that goes too and that no
    /// other Halter knows: two that lock different files at one path would not see each other.
    pub fn remove(self) -> io::Result<()> {
        match std::fs::remove_file(&self.0) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }

    /// Takes the lock for one sandbox. Call it before looking at the paths the sandbox protects,
    /// so a stand-in seen there is not removed before the sandbox binds it.
    ///
    /// It waits only while another Halter removes a few files. Fails when the lock's file cannot
    /// be made or locked.
    pub(crate) fn hold(&self) -> io::Result<HeldStandIns> {
        let file = self.open()?;
        file.lock_shared()?;
        Ok(HeldStandIns(ManuallyDrop::new(file)))
    }

    /// Whether no sandbox holds the lock.
    #[cfg(test)]
    pub(crate) fn is_free(&self) -> bool {
        self.open().is_ok_and(|file| file.try_lock().is_ok())
    }

    fn open(&self) -> io::Result<File> {
        if let Some(folder) = self.0.parent() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)?;
        }
        OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.0)
    }
}

impl HeldStandIns {
    /// Lists `paths`, where the sandbox will make its stand-ins. Call it before the sandbox
    /// starts, and don't start it when this fails. The lock is let go then.
    pub(crate) fn list(self, paths: &[PathBuf]) -> io::Result<HeldStandIns> {
        if let Err(error) = list(&self.0, paths) {
            self.remove();
            return Err(error);
        }
        Ok(self)
    }

    /// Lets the lock go, and removes every listed stand-in when no other sandbox in the workspace
    /// holds it. The last sandbox to end removes them otherwise.
    ///
    /// Call it once everything in the sandbox has ended.
    pub(crate) fn remove(self) {
        let file = ManuallyDrop::into_inner(self.0);
        // A process forked at the wrong moment holds a copy of the file until it starts its
        // program, and would keep the lock with it. Unlocking frees every copy.
        let _ = file.unlock();
        remove_when_alone(&file, &[]);
    }
}

/// Removes the stand-ins a Halter that was killed left in `workspace`, unless another session's
/// sandbox there may be using them.
///
/// Call it before a session reads anything of the workspace. A stand-in that cannot be removed
/// stays, and the policy and the sandbox's rules treat one at `.git`, `.halter` or `HEAD` as
/// missing.
pub fn remove_left_stand_ins(halter_home: &Path, workspace: &Path) {
    // The list outlives this process, so it holds no path that depends on the current folder.
    let Ok(workspace) = workspace.canonicalize() else {
        return;
    };
    let named: Vec<PathBuf> = NEVER_THE_USERS
        .iter()
        .map(|name| workspace.join(name))
        .filter(|path| is_stand_in(path))
        .collect();
    let lock = StandInLock::new(halter_home, &workspace);
    if named.is_empty() && !lock.0.exists() {
        return;
    }
    if let Ok(file) = lock.open() {
        remove_when_alone(&file, &named);
    }
}

/// Adds `paths` to the list in the lock's file, each between two zero bytes, which no path holds.
/// So a path cut short by a full disk stays apart from the next one.
fn list(mut lock: &File, paths: &[PathBuf]) -> io::Result<()> {
    let mut entries = Vec::new();
    for path in paths {
        entries.push(0);
        entries.extend_from_slice(path.as_os_str().as_bytes());
        entries.push(0);
    }
    lock.write_all(&entries)
}

/// Removes the stand-ins at `also` and at every path the lock's file lists, while holding the
/// lock alone, or none when another holds it. One that could not be removed stays listed.
fn remove_when_alone(lock: &File, also: &[PathBuf]) {
    if lock.try_lock().is_err() {
        return;
    }
    // What cannot be read or written here is left for the next sandbox to end.
    let _ = remove_listed(lock, also);
    let _ = lock.unlock();
}

fn remove_listed(mut lock: &File, also: &[PathBuf]) -> io::Result<()> {
    let mut entries = Vec::new();
    lock.rewind()?;
    lock.read_to_end(&mut entries)?;
    let mut paths = also.to_vec();
    for entry in entries.split(|byte| *byte == 0) {
        if !entry.is_empty() {
            paths.push(OsString::from_vec(entry.to_vec()).into());
        }
    }
    for path in &paths {
        remove_stand_in(path);
    }
    paths.retain(|path| may_be_stand_in(path));
    lock.set_len(0)?;
    list(lock, &paths)
}

/// Gives the owner of the folder holding `path` read, write and search permission back.
///
/// A command can take them off a folder it may write, which it owns as Halter does, so that
/// what it made there cannot be removed after it.
pub(crate) fn open_parent_to_owner(path: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    let Ok(metadata) = fs::symlink_metadata(parent) else {
        return;
    };
    let mode = metadata.permissions().mode();
    if metadata.is_dir() && mode & 0o700 != 0o700 {
        // A failure shows as the removal failing next.
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(mode | 0o700));
    }
}

/// Makes an empty folder at the missing `path`, one of [`STAND_IN_FOLDERS`], for a sandbox that closes
/// all of it. One that another session's sandbox made meanwhile does as well.
///
/// List `path` first, so that it is removed with the stand-ins if nothing was put in it.
pub(crate) fn make_stand_in_folder(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

/// Makes a stand-in at the missing `path`, for a sandbox in which it has to be a file that can be
/// read. One that another session's sandbox made meanwhile does as well.
///
/// List `path` first, so that it is removed with the others.
pub(crate) fn make_stand_in(path: &Path) -> io::Result<()> {
    let made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o444)
        .open(path);
    match made {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

/// Removes `path` when it is a stand-in or one of [`STAND_IN_FOLDERS`] with nothing in it, and leaves
/// anything else alone. A folder a command locked around it is opened to its owner again.
pub(crate) fn remove_stand_in(path: &Path) {
    open_parent_to_owner(path);
    if is_stand_in(path) {
        // One that cannot be removed stays, and its path still counts as missing.
        let _ = fs::remove_file(path);
    } else if STAND_IN_FOLDERS.iter().any(|name| path.ends_with(name)) {
        // It fails, and is meant to, when there is anything in the folder.
        let _ = fs::remove_dir(path);
    }
}

/// Whether `path` is a stand-in at the workspace's own `.git`, `.halter` or `HEAD`, where it counts
/// as missing.
pub(crate) fn is_left_stand_in(workspace: &Path, path: &Path) -> bool {
    NEVER_THE_USERS
        .iter()
        .any(|name| path == workspace.join(name))
        && is_stand_in(path)
}

/// Whether `path` is one of [`STAND_IN_FOLDERS`] at the top of `workspace` with nothing in it.
pub(crate) fn is_empty_stand_in_folder(workspace: &Path, path: &Path) -> bool {
    STAND_IN_FOLDERS
        .iter()
        .any(|name| path == workspace.join(name))
        && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// Whether a stand-in may still be at `path`, which is so too when the path cannot be looked at.
fn may_be_stand_in(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => is_stand_in(path),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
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
    fn a_stand_in_that_is_there_already_does_as_well_and_other_failures_are_told() {
        let scratch = Scratch::new("made-meanwhile");
        let own = scratch.file("config.worktree", "of another session", 0o644);
        make_stand_in(&own).unwrap();
        assert_eq!(fs::read_to_string(&own).unwrap(), "of another session");
        let nowhere = scratch.0.join("no-such-folder/config.worktree");
        let error = make_stand_in(&nowhere).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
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
    fn a_stand_in_counts_as_missing_at_the_workspaces_git_halter_and_head_only() {
        let scratch = Scratch::new("where");
        fs::create_dir_all(scratch.0.join("inside")).unwrap();
        for (name, is_left) in [
            (".git", true),
            (".halter", true),
            ("HEAD", true),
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
    fn the_last_sandbox_to_end_removes_every_file_listed() {
        let scratch = Scratch::new("last");
        let git = scratch.file(".git", "", 0o444);
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        let first = lock.hold().unwrap();
        let first = first.list(std::slice::from_ref(&git)).unwrap();
        let second = lock.hold().unwrap();

        first.remove();
        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);
        assert!(git.exists(), "another sandbox still uses it");

        second.remove();
        assert!(!git.exists());
    }

    #[test]
    fn a_file_a_killed_halter_listed_is_removed_at_the_next_start_and_only_then() {
        let scratch = Scratch::new("listed");
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        let left = scratch.file("config", "", 0o444);
        // What a kill leaves: the list with no lock, after an entry a full disk cut short.
        fs::create_dir_all(scratch.halter_home().join("locks")).unwrap();
        fs::write(&lock.0, scratch.0.join("conf").as_os_str().as_bytes()).unwrap();
        list(&lock.open().unwrap(), std::slice::from_ref(&left)).unwrap();

        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);
        assert!(!left.exists());

        let own = scratch.file("config", "", 0o444);
        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);
        assert!(own.exists(), "the list was emptied");
    }

    #[test]
    fn a_listed_file_that_was_written_since_is_kept_and_no_longer_listed() {
        let scratch = Scratch::new("written");
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        let path = scratch.file("config", "text", 0o444);
        let gone = scratch.0.join("gone");
        let held = lock.hold().unwrap();
        held.list(&[path.clone(), gone]).unwrap().remove();
        assert_eq!(fs::read(&lock.0).unwrap(), b"");
        assert!(path.exists());
    }

    #[test]
    fn a_file_in_a_folder_that_was_locked_since_is_removed_too() {
        let scratch = Scratch::new("locked");
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        let folder = scratch.0.join("conf");
        fs::create_dir_all(&folder).unwrap();
        let left = scratch.file("conf/prod.yaml", "", 0o444);
        let held = lock.hold().unwrap().list(std::slice::from_ref(&left));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();

        held.unwrap().remove();

        let mode = fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!left.exists());
    }

    #[test]
    fn a_git_folder_that_was_made_goes_unless_somebody_filled_it() {
        let scratch = Scratch::new("folder");
        let git = scratch.0.join(".git");
        make_stand_in_folder(&git).unwrap();
        make_stand_in_folder(&git).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        remove_stand_in(&git);
        assert!(git.join("HEAD").exists());

        fs::remove_file(git.join("HEAD")).unwrap();
        remove_stand_in(&git);
        assert!(!git.exists());
        assert!(make_stand_in_folder(&scratch.0.join("missing/.git")).is_err());
    }

    #[test]
    fn a_lock_is_removed_once_and_a_failure_to_is_told() {
        let scratch = Scratch::new("remove");
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        lock.hold().unwrap().remove();
        assert!(lock.0.is_file());
        lock.clone().remove().unwrap();
        assert!(!lock.0.exists());
        lock.clone().remove().unwrap();

        fs::create_dir(&lock.0).unwrap();
        assert!(lock.remove().is_err());
    }

    #[test]
    fn a_path_that_cannot_be_looked_at_may_still_hold_a_stand_in() {
        let scratch = Scratch::new("unknown");
        let file = scratch.file("file", "x", 0o644);
        assert!(may_be_stand_in(&file.join("below-a-file")));
        assert!(may_be_stand_in(&scratch.file("made", "", 0o444)));
        assert!(!may_be_stand_in(&file));
        assert!(!may_be_stand_in(&scratch.0.join("missing")));
    }

    #[test]
    fn a_sandbox_that_was_never_waited_for_keeps_the_lock() {
        let scratch = Scratch::new("dropped");
        let git = scratch.file(".git", "", 0o444);
        let lock = StandInLock::new(&scratch.halter_home(), &scratch.0);
        {
            let _never_waited_for = lock.hold().unwrap();
        }

        remove_left_stand_ins(&scratch.halter_home(), &scratch.0);

        assert!(git.exists());
    }
}
