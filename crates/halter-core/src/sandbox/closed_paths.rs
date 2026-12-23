//! Tells whether the paths a running sandbox hides or keeps read-only are still the files it
//! closed when it started.
//!
//! bubblewrap closes a file that is there, not its name. An editor that saves by putting a new
//! file in the old one's place opens the name again, and so does a `git checkout`. A command is
//! over too soon for that to matter, but a server stays up while the user works.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::sandbox::stand_in::is_stand_in;

/// What a closed path held when its sandbox started.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AtStart {
    /// This file or folder.
    There(FileIdentity),
    /// Nothing, and nothing kept it from being made.
    Missing,
    /// Nothing, so the sandbox puts an empty file there.
    StandIn,
}

/// Which file a path leads to. A new file can get the number of one that was just removed, so
/// the time it was made counts too, where the disk keeps it. In a container that time can change
/// with the first write to a file of its image, which then counts as another file once.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileIdentity {
    disk: u64,
    number: u64,
    made: Option<SystemTime>,
}

/// The paths one sandbox closes, each with what it held at the start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ClosedPaths(Vec<(PathBuf, AtStart)>);

impl ClosedPaths {
    /// Adds `path`, closed as it is now. Call it before the sandbox starts, so that a change in
    /// between shows as one.
    pub(crate) fn add(&mut self, path: PathBuf) {
        let at_start = identity(&path).map_or(AtStart::Missing, AtStart::There);
        self.0.push((path, at_start));
    }

    /// Adds `path`, a missing one that nothing keeps from being made.
    pub(crate) fn add_missing(&mut self, path: PathBuf) {
        self.0.push((path, AtStart::Missing));
    }

    /// Adds `path`, where the sandbox will put an empty file that nobody may write.
    pub(crate) fn add_stand_in(&mut self, path: PathBuf) {
        self.0.push((path, AtStart::StandIn));
    }

    /// The first path that may no longer be closed, since it doesn't hold what it held at the
    /// start. Call it once the sandbox is up: before that its empty files are missing.
    pub(crate) fn first_opened(&self) -> Option<&Path> {
        self.0
            .iter()
            .find(|(path, at_start)| match at_start {
                AtStart::There(then) => identity(path).ok().as_ref() != Some(then),
                AtStart::Missing => !matches!(identity(path), Err(error) if is_missing(&error)),
                AtStart::StandIn => !is_stand_in(path),
            })
            .map(|(path, _)| path.as_path())
    }
}

fn identity(path: &Path) -> io::Result<FileIdentity> {
    let metadata = fs::metadata(path)?;
    Ok(FileIdentity {
        disk: metadata.dev(),
        number: metadata.ino(),
        made: metadata.created().ok(),
    })
}

/// Whether `error` says that a path is not there, which it can't be below a file either.
pub(crate) fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir()
                .join(format!("halter-closed-paths-{}-{name}", std::process::id()));
            fs::create_dir_all(&path).expect("the temporary folder is writable");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // A folder left in the temporary folder is harmless.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn closing(path: &Path) -> ClosedPaths {
        let mut closed = ClosedPaths::default();
        closed.add(path.to_owned());
        closed
    }

    #[test]
    fn a_file_that_is_written_in_place_stays_closed_and_one_that_is_replaced_does_not() {
        let scratch = Scratch::new("replaced");
        let path = scratch.0.join(".env");
        fs::write(&path, "one").unwrap();
        let closed = closing(&path);
        fs::write(&path, "two").unwrap();
        assert_eq!(closed.first_opened(), None);

        fs::write(scratch.0.join("new"), "three").unwrap();
        fs::rename(scratch.0.join("new"), &path).unwrap();
        assert_eq!(closed.first_opened(), Some(path.as_path()));
    }

    #[test]
    fn a_file_that_was_moved_away_is_no_longer_closed() {
        let scratch = Scratch::new("moved");
        let path = scratch.0.join("keys");
        fs::create_dir(&path).unwrap();
        let closed = closing(&path);
        fs::rename(&path, scratch.0.join("old-keys")).unwrap();
        assert_eq!(closed.first_opened(), Some(path.as_path()));
    }

    #[test]
    fn a_path_that_was_missing_is_open_once_something_is_there() {
        let scratch = Scratch::new("made");
        let path = scratch.0.join("folder/.env");
        let closed = closing(&path);
        assert_eq!(closed.first_opened(), None);
        fs::create_dir(scratch.0.join("folder")).unwrap();
        assert_eq!(closed.first_opened(), None);
        fs::write(&path, "text").unwrap();
        assert_eq!(closed.first_opened(), Some(path.as_path()));

        let mut closed = ClosedPaths::default();
        closed.add_missing(path.clone());
        assert_eq!(closed.first_opened(), Some(path.as_path()));
    }

    #[test]
    fn a_missing_path_that_cannot_be_looked_at_any_more_counts_as_open() {
        let scratch = Scratch::new("unknown");
        let path = scratch.0.join(".env");
        let closed = closing(&path);
        // A link to itself can't be followed, and says nothing of what is there.
        std::os::unix::fs::symlink(".env", &path).unwrap();
        assert_eq!(closed.first_opened(), Some(path.as_path()));
    }

    #[test]
    fn a_path_with_an_empty_file_is_open_once_that_file_is_gone_or_another_is_there() {
        let scratch = Scratch::new("stand-in");
        let path = scratch.0.join(".halter");
        let mut closed = ClosedPaths::default();
        closed.add_stand_in(path.clone());
        assert_eq!(closed.first_opened(), Some(path.as_path()));
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        assert_eq!(closed.first_opened(), None);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(closed.first_opened(), Some(path.as_path()));
    }
}
