//! Reads the workspace's files for a snapshot, and never one that a link leads to.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read as _};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use nix::errno::Errno;
use nix::fcntl::{OFlag, openat, readlinkat};
use nix::sys::stat::Mode;

use crate::checkpoint_store::file_ledger::FileLook;
use crate::checkpoint_store::snapshot_note::LeftOutReason;
use crate::checkpoint_store::sorting::modified;
use crate::workspace_path::WorkspacePath;

/// How a folder on the way to a file is opened.
const FOLDER: OFlag = OFlag::O_DIRECTORY
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);

/// How a file is opened. It never waits for a pipe that took the file's place.
const READ_FILE: OFlag = OFlag::O_NONBLOCK
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);

/// The files of one workspace.
///
/// A command that still runs can swap a folder for a link at any moment, so each folder on the
/// way is opened from the one above it.
pub(crate) struct WorkspaceFiles {
    top: OwnedFd,
}

/// What the disk says of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) look: FileLook,
    /// Its permission bits.
    pub(crate) mode: u32,
    /// Whether the same file has another name somewhere.
    pub(crate) has_other_names: bool,
}

impl Seen {
    fn of(file: &Metadata) -> Seen {
        Seen {
            look: FileLook::of(file),
            mode: file.mode() & 0o777,
            has_other_names: file.nlink() > 1,
        }
    }
}

/// What reading one path gave.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// A link, with what it leads to.
    Link(Vec<u8>),
    File {
        bytes: Vec<u8>,
        seen: Seen,
    },
    /// Nothing is there any more, or a folder on the way has become something else.
    Gone,
    LeftOut(LeftOutReason),
}

impl WorkspaceFiles {
    pub(crate) fn open(workspace: &Path) -> io::Result<WorkspaceFiles> {
        let top = OpenOptions::new()
            .read(true)
            .custom_flags(FOLDER.bits())
            .open(workspace)?;
        Ok(WorkspaceFiles { top: top.into() })
    }

    pub(crate) fn read_link(&self, path: &WorkspacePath) -> Found {
        let folder = match self.folder_of(path) {
            Ok(folder) => folder,
            Err(found) => return found,
        };
        match readlinkat(folder, path.name()) {
            Ok(target) => Found::Link(target.into_vec()),
            Err(error) => not_read(error),
        }
    }

    /// Reads a file of at most `limit` bytes.
    pub(crate) fn read_file(&self, path: &WorkspacePath, limit: u64) -> Found {
        let folder = match self.folder_of(path) {
            Ok(folder) => folder,
            Err(found) => return found,
        };
        let file = match openat(folder, path.name(), READ_FILE, Mode::empty()) {
            Ok(file) => File::from(file),
            Err(error) => return not_read(error),
        };
        match read_whole(&file, limit) {
            Ok((found, _)) if !found.is_file() => Found::LeftOut(LeftOutReason::Special),
            Ok((found, bytes)) if bytes.len() as u64 > limit => {
                Found::LeftOut(LeftOutReason::TooBig {
                    bytes: found.len(),
                    modified: modified(&found),
                })
            }
            Ok((found, bytes)) => Found::File {
                bytes,
                seen: Seen::of(&found),
            },
            Err(_) => Found::LeftOut(LeftOutReason::Unreadable),
        }
    }

    /// What the disk says of the file at `path`, without reading it. None when there is
    /// no file that can be looked at.
    pub(crate) fn look_at(&self, path: &WorkspacePath) -> Option<Seen> {
        let folder = self.folder_of(path).ok()?;
        let found = openat(folder, path.name(), READ_FILE, Mode::empty()).ok()?;
        let found = File::from(found).metadata().ok()?;
        found.is_file().then(|| Seen::of(&found))
    }

    /// Opens the folder `path` lies in, or tells what became of the path when it cannot.
    fn folder_of(&self, path: &WorkspacePath) -> Result<OwnedFd, Found> {
        let mut open = self.top.try_clone();
        let folder = path.folder();
        for part in folder.iter().flat_map(WorkspacePath::parts) {
            let above = open.map_err(|_| Found::LeftOut(LeftOutReason::Unreadable))?;
            open = match openat(above, part, FOLDER, Mode::empty()) {
                Ok(next) => Ok(next),
                Err(Errno::ELOOP) => return Err(Found::Gone),
                Err(error) => return Err(not_read(error)),
            };
        }
        open.map_err(|_| Found::LeftOut(LeftOutReason::Unreadable))
    }
}

/// Reads at most one byte more than `limit`.
fn read_whole(file: &File, limit: u64) -> io::Result<(fs::Metadata, Vec<u8>)> {
    let found = file.metadata()?;
    let mut bytes = Vec::new();
    // Reading a pipe would take what is in it.
    if found.is_file() {
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    }
    // It can have grown while it was read.
    Ok((file.metadata()?, bytes))
}

fn not_read(error: Errno) -> Found {
    match error {
        Errno::ENOENT | Errno::ENOTDIR => Found::Gone,
        _ => Found::LeftOut(LeftOutReason::Unreadable),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn nothing_behind_a_link_is_read() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("workspace-files-{}", std::process::id()));
        let work = root.join("work");
        fs::create_dir_all(work.join("a/b")).unwrap();
        fs::create_dir_all(root.join("outside")).unwrap();
        for file in ["work/a/b/file", "outside/file"] {
            fs::write(root.join(file), file).unwrap();
        }
        symlink("elsewhere", root.join("outside/link")).unwrap();
        symlink("elsewhere", work.join("a/link")).unwrap();
        symlink("../outside", work.join("out")).unwrap();
        symlink("../../outside/file", work.join("a/file")).unwrap();
        let files = WorkspaceFiles::open(&work).unwrap();
        let path = |text: &str| WorkspacePath::new(text).unwrap();
        let read = |text: &str| files.read_file(&path(text), 100);

        let Found::File { bytes, .. } = read("a/b/file") else {
            panic!("the file is there");
        };
        assert_eq!(bytes, b"work/a/b/file");
        assert_eq!(read("out/file"), Found::Gone);
        assert_eq!(read("a/file"), Found::LeftOut(LeftOutReason::Unreadable));
        assert_eq!(read("a/b/file/x"), Found::Gone);
        let link = |text: &str| files.read_link(&path(text));
        assert_eq!(link("a/link"), Found::Link(b"elsewhere".to_vec()));
        assert_eq!(link("out/link"), Found::Gone);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_of_the_largest_size_is_read_and_one_byte_more_is_not() {
        let work = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("workspace-sizes-{}", std::process::id()));
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("file"), "12345").unwrap();
        let files = WorkspaceFiles::open(&work).unwrap();
        let read = |limit| files.read_file(&WorkspacePath::new("file").unwrap(), limit);
        assert!(matches!(read(5), Found::File { bytes, .. } if bytes == b"12345"));
        assert!(matches!(
            read(4),
            Found::LeftOut(LeftOutReason::TooBig { bytes: 5, .. })
        ));
        fs::remove_dir_all(&work).unwrap();
    }
}
