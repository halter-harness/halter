//! Takes the steps of a restore on the disk, without ever passing through a symbolic link.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{File, Permissions};
use std::io::{self, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use nix::dir::Dir;
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat, readlinkat, renameat};
use nix::libc::{dev_t, ino_t};
use nix::sys::stat::{FileStat, Mode, SFlag, fstatat, mkdirat};
use nix::unistd::{UnlinkatFlags, linkat, symlinkat, unlinkat};

use crate::restore_files::{
    Expected, LeftAlone, RestoreStep, StepOutcome, TEMPORARY_DIGITS, TEMPORARY_END, TEMPORARY_START,
};
use crate::sha256::{sha256_hex, sha256_hex_read};
use crate::workspace_path::WorkspacePath;

/// How a folder is opened: only when it is a folder itself, never through a link.
const FOLDER: OFlag = OFlag::O_RDONLY
    .union(OFlag::O_DIRECTORY)
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);

/// How a file is read. It never waits, even if a named pipe has taken the file's place since it
/// was looked at.
const READ_FILE: OFlag = OFlag::O_RDONLY
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_NONBLOCK)
    .union(OFlag::O_CLOEXEC);

/// How a temporary file is made: new, and never through a link.
const NEW_FILE: OFlag = OFlag::O_WRONLY
    .union(OFlag::O_CREAT)
    .union(OFlag::O_EXCL)
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);

/// The permission bits a restore gives a file. A set-user or set-group bit would hand the user's
/// rights to the file, so it is left out.
const PERMISSION_BITS: u32 = 0o777;

/// Takes the steps of one restore in one workspace.
///
/// A caller can rely on this:
/// - Every path is reached from the workspace's top one folder at a time, and a link on the way
///   stops it. So a link planted while the restore runs cannot send a change outside.
/// - A step changes its path only if the path holds what the step expects, looked at just
///   before the change. A writer that slips in after that look can still be overwritten.
/// - A file's new contents appear at its path whole or not at all, and are on disk before they
///   do.
/// - Taking the same steps again changes nothing more, so a restore that was cut off is
///   finished by running it again. That also removes the temporary files the cut left.
#[derive(Debug)]
pub struct Restorer {
    workspace: OwnedFd,
    changed_folders: BTreeSet<Option<WorkspacePath>>,
}

/// What is at a path now.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Nothing,
    File {
        sha256: String,
        mode: u32,
    },
    Link {
        target: Vec<u8>,
    },
    Folder,
    /// A named pipe, a socket or a device.
    Other,
}

impl Found {
    fn is(&self, expected: &Expected) -> bool {
        match (self, expected) {
            (Found::Nothing, Expected::Nothing) => true,
            (Found::File { sha256, .. }, Expected::File { sha256: wanted }) => sha256 == wanted,
            (Found::Link { target }, Expected::Link { target: wanted }) => target == wanted,
            _ => false,
        }
    }
}

/// What a write puts at its path.
enum Content<'a> {
    File { bytes: &'a [u8], mode: u32 },
    Link { target: &'a [u8] },
}

impl From<Errno> for LeftAlone {
    fn from(error: Errno) -> LeftAlone {
        let reason = error.desc().to_owned();
        match error {
            // On Linux the sandbox protects a file by mounting it, which makes it busy.
            Errno::EACCES | Errno::EPERM | Errno::EROFS | Errno::EBUSY => {
                LeftAlone::Refused { reason }
            }
            _ => LeftAlone::Failed { reason },
        }
    }
}

impl From<io::Error> for LeftAlone {
    fn from(error: io::Error) -> LeftAlone {
        match error.raw_os_error() {
            Some(number) => Errno::from_raw(number).into(),
            None => LeftAlone::Failed {
                reason: error.to_string(),
            },
        }
    }
}

impl Restorer {
    /// Opens the workspace whose files are put back.
    pub fn new(workspace: &Path) -> io::Result<Restorer> {
        Ok(Restorer {
            workspace: File::open(workspace)?.into(),
            changed_folders: BTreeSet::new(),
        })
    }

    /// Takes one step. `contents` is what a `WriteFile` puts in the file, and is empty for
    /// every other step.
    pub fn take(&mut self, step: &RestoreStep, contents: &[u8]) -> StepOutcome {
        let outcome = match step {
            RestoreStep::Remove {
                path,
                expected,
                stays,
            } => self.remove(path, expected, stays),
            RestoreStep::WriteFile {
                path,
                expected,
                mode,
            } => {
                let content = Content::File {
                    bytes: contents,
                    mode: mode & PERMISSION_BITS,
                };
                self.write(path, expected, &content)
            }
            RestoreStep::WriteLink {
                path,
                expected,
                target,
            } => self.write(path, expected, &Content::Link { target }),
            RestoreStep::RemoveEmptyFolder { path } => self.remove_empty_folder(path),
        };
        match outcome {
            Ok(outcome) => outcome,
            Err(why) => StepOutcome::LeftAlone(why),
        }
    }

    /// Flushes the names the steps changed to disk. Call it after the last step: until then a
    /// power cut can bring back an old name, though never half a file.
    pub fn finish(self) -> io::Result<()> {
        for folder in &self.changed_folders {
            let open = match folder {
                None => self.workspace.try_clone()?,
                Some(folder) => match self.open_folder(folder)? {
                    Some(open) => open,
                    // A later step removed it.
                    None => continue,
                },
            };
            File::from(open).sync_all()?;
        }
        Ok(())
    }

    fn remove(
        &mut self,
        path: &WorkspacePath,
        expected: &Expected,
        stays: &[WorkspacePath],
    ) -> Result<StepOutcome, LeftAlone> {
        let Some(folder) = self.parent(path)? else {
            return Ok(StepOutcome::AlreadyInPlace);
        };
        let found = look_at(&folder, path.name())?;
        if found == Found::Nothing {
            return Ok(StepOutcome::AlreadyInPlace);
        }
        if !found.is(expected) {
            return Err(LeftAlone::Changed);
        }
        if !stays.is_empty()
            && let Some(removed) = self.name_on_disk(path)?
        {
            for other in stays {
                if let Some(staying) = self.name_on_disk(other)?
                    && is_same_entry(removed, staying)
                {
                    return Err(LeftAlone::SameFile {
                        stays: other.clone(),
                    });
                }
            }
        }
        unlinkat(&folder, path.name(), UnlinkatFlags::NoRemoveDir)?;
        self.changed_folders.insert(path.folder());
        Ok(StepOutcome::Done)
    }

    fn write(
        &mut self,
        path: &WorkspacePath,
        expected: &Expected,
        content: &Content<'_>,
    ) -> Result<StepOutcome, LeftAlone> {
        let name = path.name();
        let temporary = temporary_name(path);
        let found = match self.parent(path)? {
            Some(folder) => {
                remove_if_there(&folder, &temporary)?;
                look_at(&folder, name)?
            }
            None => Found::Nothing,
        };
        if holds(&found, content) {
            return Ok(StepOutcome::AlreadyInPlace);
        }
        match found {
            Found::Folder | Found::Other if *expected != Expected::Nothing => {
                return Err(LeftAlone::Changed);
            }
            Found::Other => return Err(LeftAlone::InTheWay { path: path.clone() }),
            Found::Folder => {}
            found if !found.is(expected) => return Err(LeftAlone::Changed),
            _ => {}
        }
        let folder = self.make_parent(path)?;
        let placed = write_temporary(&folder, &temporary, content)
            .and_then(|()| match found {
                Found::Folder => clear_empty_folder(&folder, path),
                _ => Ok(()),
            })
            .and_then(|()| put_in_place(&folder, &temporary, name, expected));
        if placed.is_err() {
            // The path is as it was. A temporary file that cannot be removed is hidden, and the
            // next restore of this path removes it.
            let _ = unlinkat(&folder, temporary.as_os_str(), UnlinkatFlags::NoRemoveDir);
        }
        placed?;
        self.changed_folders.insert(path.folder());
        Ok(StepOutcome::Done)
    }

    fn remove_empty_folder(&mut self, path: &WorkspacePath) -> Result<StepOutcome, LeftAlone> {
        let Some(folder) = self.parent(path)? else {
            return Ok(StepOutcome::AlreadyInPlace);
        };
        match unlinkat(&folder, path.name(), UnlinkatFlags::RemoveDir) {
            Ok(()) => {
                self.changed_folders.insert(path.folder());
                Ok(StepOutcome::Done)
            }
            Err(Errno::ENOENT) => Ok(StepOutcome::AlreadyInPlace),
            Err(Errno::ENOTEMPTY | Errno::EEXIST | Errno::ENOTDIR) => {
                Err(LeftAlone::InTheWay { path: path.clone() })
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Opens the folder `path` lies in, or gives none as `open_folder` does.
    fn parent(&self, path: &WorkspacePath) -> Result<Option<OwnedFd>, Errno> {
        match path.folder() {
            Some(folder) => self.open_folder(&folder),
            None => Ok(Some(self.top()?)),
        }
    }

    /// Opens a folder, one part at a time from the workspace's top. None when a part is missing
    /// or is not a folder itself: nothing in the workspace then lies below it.
    fn open_folder(&self, folder: &WorkspacePath) -> Result<Option<OwnedFd>, Errno> {
        let mut open = self.top()?;
        for part in folder.parts() {
            match openat(&open, part, FOLDER, Mode::empty()) {
                Ok(next) => open = next,
                Err(Errno::ENOENT | Errno::ENOTDIR | Errno::ELOOP) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        Ok(Some(open))
    }

    /// Opens the folder `path` lies in, making each missing folder on the way.
    fn make_parent(&mut self, path: &WorkspacePath) -> Result<OwnedFd, LeftAlone> {
        let mut open = self.top()?;
        let Some(folder) = path.folder() else {
            return Ok(open);
        };
        let mut so_far: Option<WorkspacePath> = None;
        for part in folder.parts() {
            let here = below(so_far.as_ref(), part);
            match mkdirat(&open, part, Mode::from_bits_truncate(0o777)) {
                Ok(()) => {
                    self.changed_folders.insert(so_far);
                }
                Err(Errno::EEXIST) => {}
                // A folder the sandbox keeps read-only says so before it says the name is taken.
                Err(error) if status(&open, part).is_err() => return Err(error.into()),
                Err(_) => {}
            }
            open = match openat(&open, part, FOLDER, Mode::empty()) {
                Ok(next) => next,
                Err(Errno::ENOTDIR | Errno::ELOOP) => {
                    return Err(LeftAlone::InTheWay { path: here });
                }
                Err(error) => return Err(error.into()),
            };
            so_far = Some(here);
        }
        Ok(open)
    }

    fn top(&self) -> Result<OwnedFd, Errno> {
        openat(&self.workspace, ".", FOLDER, Mode::empty())
    }

    /// The file `path` leads to, and whether each of its parts is a name its folder lists. A
    /// disk that ignores letter case finds a file under names it does not list. None when the
    /// path leads to nothing.
    fn name_on_disk(&self, path: &WorkspacePath) -> Result<Option<NameOnDisk>, Errno> {
        let Some(folder) = self.parent(path)? else {
            return Ok(None);
        };
        let id = match status(&folder, path.name()) {
            Ok(status) => file_id(&status),
            Err(Errno::ENOENT) => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut open = self.top()?;
        let mut is_listed = true;
        let mut parts = path.parts().peekable();
        while let Some(part) = parts.next() {
            is_listed &= names_in(&open)?.iter().any(|name| name == part);
            if parts.peek().is_some() {
                open = openat(&open, part, FOLDER, Mode::empty())?;
            }
        }
        Ok(Some(NameOnDisk { id, is_listed }))
    }
}

/// A file's device and number, which two names share when they lead to one file.
type FileId = (dev_t, ino_t);

fn file_id(status: &FileStat) -> FileId {
    (status.st_dev, status.st_ino)
}

/// What a path leads to.
#[derive(Debug, Clone, Copy)]
struct NameOnDisk {
    id: FileId,
    /// Whether each part of the path is a name its folder lists.
    is_listed: bool,
}

/// Whether removing the file at one path takes the file at the other away too.
///
/// Two hard links share an id, and both names are listed: removing one leaves the other. A name
/// that leads to the file without being listed is another spelling of the one listed name.
fn is_same_entry(removed: NameOnDisk, staying: NameOnDisk) -> bool {
    removed.id == staying.id && !(removed.is_listed && staying.is_listed)
}

/// The path of `part` below `folder`, which is none for the workspace's top.
fn below(folder: Option<&WorkspacePath>, part: &OsStr) -> WorkspacePath {
    match folder {
        Some(folder) => folder.join(part),
        None => WorkspacePath::new(part.as_bytes()).expect("a part of a sound path is sound"),
    }
}

/// Where the new contents of `path` are written first: beside it, under a name that is the same
/// each time this path is restored.
fn temporary_name(path: &WorkspacePath) -> OsString {
    let digits = &sha256_hex(path.as_bytes())[..TEMPORARY_DIGITS];
    format!("{TEMPORARY_START}{digits}{TEMPORARY_END}").into()
}

fn status(folder: &OwnedFd, name: &OsStr) -> Result<FileStat, Errno> {
    fstatat(folder, name, AtFlags::AT_SYMLINK_NOFOLLOW)
}

fn kind(status: &FileStat) -> SFlag {
    SFlag::from_bits_truncate(status.st_mode) & SFlag::S_IFMT
}

fn look_at(folder: &OwnedFd, name: &OsStr) -> Result<Found, LeftAlone> {
    let status = match status(folder, name) {
        Ok(status) => status,
        Err(Errno::ENOENT) => return Ok(Found::Nothing),
        Err(error) => return Err(error.into()),
    };
    match kind(&status) {
        SFlag::S_IFREG => {
            let file = File::from(openat(folder, name, READ_FILE, Mode::empty())?);
            Ok(Found::File {
                // The set-user and set-group bits too, so that a file with one is written anew.
                mode: file.metadata()?.permissions().mode() & 0o7777,
                sha256: sha256_hex_read(file)?.0,
            })
        }
        SFlag::S_IFLNK => Ok(Found::Link {
            target: readlinkat(folder, name)?.into_vec(),
        }),
        SFlag::S_IFDIR => Ok(Found::Folder),
        _ => Ok(Found::Other),
    }
}

/// Whether the path already holds what the write puts there.
fn holds(found: &Found, content: &Content<'_>) -> bool {
    match (found, content) {
        (
            Found::File { sha256, mode },
            Content::File {
                bytes,
                mode: wanted,
            },
        ) => mode == wanted && *sha256 == sha256_hex(bytes),
        (Found::Link { target }, Content::Link { target: wanted }) => target == wanted,
        _ => false,
    }
}

fn write_temporary(
    folder: &OwnedFd,
    temporary: &OsStr,
    content: &Content<'_>,
) -> Result<(), LeftAlone> {
    match content {
        Content::File { bytes, mode } => {
            // Private until it has the file's own bits.
            let mode_until_then = Mode::from_bits_truncate(0o600);
            let mut file = File::from(openat(folder, temporary, NEW_FILE, mode_until_then)?);
            file.write_all(bytes)?;
            file.set_permissions(Permissions::from_mode(*mode))?;
            flush_before_rename(&file)?;
        }
        Content::Link { target } => symlinkat(OsStr::from_bytes(target), folder, temporary)?,
    }
    Ok(())
}

/// Moves the temporary file to `name`, once `name` is seen to hold what is expected.
fn put_in_place(
    folder: &OwnedFd,
    temporary: &OsStr,
    name: &OsStr,
    expected: &Expected,
) -> Result<(), LeftAlone> {
    if *expected == Expected::Nothing {
        // A hard link fails when the name is taken, so a file made since the look is kept.
        match linkat(folder, temporary, folder, name, AtFlags::empty()) {
            Ok(()) => {
                // The path holds its new contents whatever becomes of the temporary name, which
                // the next restore of this path removes too.
                let _ = unlinkat(folder, temporary, UnlinkatFlags::NoRemoveDir);
                return Ok(());
            }
            Err(Errno::EEXIST) => return Err(LeftAlone::Changed),
            // The disk knows no hard links, as one formatted for Windows does not. When there
            // is another reason, the rename below fails for it too.
            Err(_) => {}
        }
    }
    if !look_at(folder, name)?.is(expected) {
        return Err(LeftAlone::Changed);
    }
    Ok(renameat(folder, temporary, folder, name)?)
}

/// Makes sure that `file`'s contents reach the disk before a rename that comes later does.
fn flush_before_rename(file: &File) -> io::Result<()> {
    // On a Mac a full flush takes far longer, for each file. This one keeps the order, and
    // `finish` makes the full one. A disk that does not know it gets the full one here.
    #[cfg(target_os = "macos")]
    if nix::fcntl::fcntl(file, nix::fcntl::FcntlArg::F_BARRIERFSYNC).is_ok() {
        return Ok(());
    }
    file.sync_all()
}

fn remove_if_there(folder: &OwnedFd, name: &OsStr) -> Result<(), Errno> {
    match unlinkat(folder, name, UnlinkatFlags::NoRemoveDir) {
        Ok(()) | Err(Errno::ENOENT) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Removes the folder at `path`, which lies in the open folder `parent`, when it holds nothing
/// but empty folders. Otherwise it changes nothing and names a file inside.
fn clear_empty_folder(parent: &OwnedFd, path: &WorkspacePath) -> Result<(), LeftAlone> {
    let folder = openat(parent, path.name(), FOLDER, Mode::empty())?;
    if let Some(file) = file_inside(&folder, path)? {
        return Err(LeftAlone::InTheWay { path: file });
    }
    remove_folders(parent, path.name())?;
    Ok(())
}

/// The first thing in `folder`, at `path`, that is not a folder.
fn file_inside(folder: &OwnedFd, path: &WorkspacePath) -> Result<Option<WorkspacePath>, Errno> {
    let mut names = names_in(folder)?;
    names.sort();
    for name in names {
        let here = path.join(&name);
        if kind(&status(folder, &name)?) != SFlag::S_IFDIR {
            return Ok(Some(here));
        }
        let inner = openat(folder, name.as_os_str(), FOLDER, Mode::empty())?;
        if let Some(file) = file_inside(&inner, &here)? {
            return Ok(Some(file));
        }
    }
    Ok(None)
}

/// Removes the folder `name` and the folders in it. A file that appeared inside stops it.
fn remove_folders(parent: &OwnedFd, name: &OsStr) -> Result<(), Errno> {
    let folder = openat(parent, name, FOLDER, Mode::empty())?;
    for inner in names_in(&folder)? {
        remove_folders(&folder, &inner)?;
    }
    unlinkat(parent, name, UnlinkatFlags::RemoveDir)
}

/// The names a folder lists, without `.` and `..`.
fn names_in(folder: &OwnedFd) -> Result<Vec<OsString>, Errno> {
    // A second opening, since reading the names moves a position the copies would share.
    let mut listing = Dir::openat(folder, ".", FOLDER, Mode::empty())?;
    let mut names = Vec::new();
    for entry in listing.iter() {
        let name = OsStr::from_bytes(entry?.file_name().to_bytes()).to_owned();
        if name != "." && name != ".." {
            names.push(name);
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_the_folder_does_not_list_is_another_spelling_of_the_listed_one() {
        let name = |file, is_listed| NameOnDisk {
            id: (1, file),
            is_listed,
        };
        // On a disk that ignores letter case both spellings lead to one file, and the folder
        // lists one of them, or a third.
        assert!(is_same_entry(name(100, true), name(100, false)));
        assert!(is_same_entry(name(100, false), name(100, true)));
        assert!(is_same_entry(name(100, false), name(100, false)));
        // Two hard links are two names.
        assert!(!is_same_entry(name(100, true), name(100, true)));
        assert!(!is_same_entry(name(100, true), name(200, false)));
    }
}
