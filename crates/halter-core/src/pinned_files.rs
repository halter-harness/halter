//! Hashes the files an extension is made of, so that a later change to any of them is found.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use serde::{Deserialize, Serialize};

use crate::sha256::{sha256_hex, sha256_hex_read};

/// The most files, links and folders an install may hold.
const MOST_INSTALL_ENTRIES: usize = 50_000;

/// The folder beside a Python module that holds it compiled.
const PYTHON_CACHE: &str = "__pycache__";

/// The most of those folders that are set aside in one install. The sandbox hides each by a rule
/// of its own, and has room for about a thousand.
const MOST_CACHES_SET_ASIDE: usize = 500;

/// The most bytes the files of an install may hold.
const MOST_INSTALL_BYTES: u64 = 1024 * 1024 * 1024;

/// The most files and folders a skill may hold.
const MOST_SKILL_ENTRIES: usize = 200;

/// The most bytes the files of a skill may hold.
const MOST_SKILL_BYTES: u64 = 5 * 1024 * 1024;

/// What each file of an extension held, by its path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PinnedFiles(BTreeMap<String, PinnedEntry>);

/// What was at one path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinnedEntry {
    /// A file, by the SHA-256 of its bytes in lowercase hex.
    File(String),
    /// A link, by the path it leads to once every link is followed. For one that leads nowhere,
    /// the path it names, which may hold `..`.
    Link(String),
}

/// A file of a folder that was read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderFile {
    /// The file's bytes.
    pub bytes: Vec<u8>,
    /// Whether its owner may run it.
    pub executable: bool,
}

/// Why a set of files cannot be pinned.
#[derive(Debug, thiserror::Error)]
pub enum PinError {
    /// A path does not say on its own where it is.
    #[error("{} is not an absolute path", shown(.0))]
    NotAbsolute(PathBuf),
    /// Something could not be read.
    #[error("cannot read {}: {error}", shown(.path))]
    Unreadable {
        /// The file or folder.
        path: PathBuf,
        /// What the operating system said.
        error: io::Error,
    },
    /// A folder that may hold no link holds one.
    #[error("{} is a link, which could point at any file", shown(.0))]
    Link(PathBuf),
    /// A pipe, a socket or a device.
    #[error("{} is not a regular file", shown(.0))]
    NotAFile(PathBuf),
    /// A path is not UTF-8, so the pins file could not name it.
    #[error("the name of {} is not UTF-8 text", shown(.0))]
    NameNotText(PathBuf),
    /// There are too many files and folders.
    #[error("it holds more than {0} files and folders")]
    TooManyEntries(usize),
    /// The files are too large together.
    #[error("its files hold more than {} MiB", .0 / (1024 * 1024))]
    TooLarge(u64),
}

impl PinnedFiles {
    /// Each path with what was there, in the order of the paths.
    pub fn entries(&self) -> &BTreeMap<String, PinnedEntry> {
        &self.0
    }

    /// Replaces what lies in each `__pycache__` folder that is not as `approved` has it with what
    /// was approved there, and returns those folders. One that `can_be_hidden` is not true for
    /// stays as it is. Changes nothing when there are more than `MOST_CACHES_SET_ASIDE`.
    pub(crate) fn keep_approved_caches(
        &mut self,
        approved: &PinnedFiles,
        can_be_hidden: impl Fn(&Path) -> bool,
    ) -> BTreeSet<PathBuf> {
        let caches = |pin: &PinnedFiles| {
            let mut caches: BTreeMap<PathBuf, BTreeMap<String, PinnedEntry>> = BTreeMap::new();
            for (path, entry) in &pin.0 {
                if let Some(folder) = cache_folder(path) {
                    let cache = caches.entry(folder).or_default();
                    cache.insert(path.clone(), entry.clone());
                }
            }
            caches
        };
        let (now, approved) = (caches(self), caches(approved));
        let folders = now.keys().chain(approved.keys());
        let changed: BTreeSet<PathBuf> = folders
            .filter(|folder| now.get(*folder) != approved.get(*folder) && can_be_hidden(folder))
            .cloned()
            .collect();
        if changed.len() > MOST_CACHES_SET_ASIDE {
            return BTreeSet::new();
        }
        for folder in &changed {
            for path in now.get(folder).into_iter().flat_map(BTreeMap::keys) {
                self.0.remove(path);
            }
            self.0
                .extend(approved.get(folder).cloned().unwrap_or_default());
        }
        changed
    }

    /// The path of every file and link that this pin covers, and where each link leads. A folder
    /// is not among them, though a new file in one changes the pin too.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.0.iter().flat_map(|(path, entry)| {
            let target = match entry {
                PinnedEntry::File(_) => None,
                PinnedEntry::Link(target) => Some(Path::new(target)),
            };
            std::iter::once(Path::new(path)).chain(target)
        })
    }
}

/// The folder that `path` lies in with modules that Python compiled, if it does.
fn cache_folder(path: &str) -> Option<PathBuf> {
    let folders = Path::new(path).ancestors().skip(1);
    // The topmost one holds the others.
    folders
        .filter(|folder| folder.ends_with(PYTHON_CACHE))
        .last()
        .map(Path::to_owned)
}

/// Pins `roots`, each an absolute path to a file or a folder with all it holds but the paths in
/// `left_out`.
///
/// Links are followed: a link is pinned with the path it leads to, and so is what lies there,
/// even outside the roots. A link that leads nowhere is pinned as one, so whatever appears
/// behind it later is found as a change. Fails when a root is not absolute, when something cannot
/// be read, is no file, folder or link, or has a name that is not text, and past
/// 50,000 files, links and folders or 1 GiB in all.
///
/// The files are read one after another, so the pin says what each held at the moment it was
/// read. Only paths that nothing can write meanwhile are safe to use on its word.
pub fn pin_install(roots: &[PathBuf], left_out: &[PathBuf]) -> Result<PinnedFiles, PinError> {
    pin_within(
        roots,
        left_out,
        Allowance::new(MOST_INSTALL_ENTRIES, MOST_INSTALL_BYTES),
    )
}

fn pin_within(
    roots: &[PathBuf],
    left_out: &[PathBuf],
    mut left: Allowance,
) -> Result<PinnedFiles, PinError> {
    let mut pinned = BTreeMap::new();
    let mut folders = BTreeSet::new();
    let mut waiting: Vec<PathBuf> = Vec::new();
    for root in roots {
        if !root.is_absolute() {
            return Err(PinError::NotAbsolute(root.clone()));
        }
        // A link above a root would not show up as a link on the way down to it.
        let real = fs::canonicalize(root).map_err(|error| unreadable(root, error))?;
        if real != *root {
            left.take_entry()?;
            pinned.insert(text(root)?, PinnedEntry::Link(text(&real)?));
        }
        waiting.push(real);
    }
    while let Some(path) = waiting.pop() {
        let name = text(&path)?;
        if pinned.contains_key(&name) || folders.contains(&path) {
            continue;
        }
        left.take_entry()?;
        let found = fs::symlink_metadata(&path).map_err(|error| unreadable(&path, error))?;
        if found.is_symlink() {
            let target = if let Ok(target) = fs::canonicalize(&path) {
                waiting.push(target.clone());
                target
            } else {
                let written = fs::read_link(&path).map_err(|error| unreadable(&path, error))?;
                path.parent().unwrap_or(&path).join(written)
            };
            pinned.insert(name, PinnedEntry::Link(text(&target)?));
        } else if found.is_dir() {
            let inside = children(&path, &left)?;
            waiting.extend(inside.into_iter().filter(|path| !left_out.contains(path)));
            folders.insert(path);
        } else {
            let (file, opened) = open_file(&path, &found)?;
            left.check_bytes(opened.len())?;
            // The file may still grow. One byte past the allowance shows that it did.
            let (sha256, size) = sha256_hex_read(file.take(left.bytes.saturating_add(1)))
                .map_err(|error| unreadable(&path, error))?;
            left.take_bytes(size)?;
            pinned.insert(name, PinnedEntry::File(sha256));
        }
    }
    Ok(PinnedFiles(pinned))
}

/// Reads every file under `folder`, by its path inside the folder.
///
/// The folder may come from anyone, as a skill in a cloned repository does. Fails on the first
/// link, pipe, socket or device in it, on a name that is not text, and past
/// 200 files and folders or 5 MiB. `folder` itself may not be a link either; the
/// folders above it are the caller's to vouch for.
///
/// What is pinned with `pin_contents` and what is used should both be the returned bytes: the
/// files on disk may change right after.
///
/// # Panics
///
/// Never: every path it reads was listed under `folder`.
pub fn read_folder(folder: &Path) -> Result<BTreeMap<String, FolderFile>, PinError> {
    let mut left = Allowance::new(MOST_SKILL_ENTRIES, MOST_SKILL_BYTES);
    let mut files = BTreeMap::new();
    // Without the slash that may end the path: with it, a link would be looked up as the folder
    // behind it.
    let folder: PathBuf = folder.components().collect();
    let found = fs::symlink_metadata(&folder).map_err(|error| unreadable(&folder, error))?;
    if found.is_symlink() {
        return Err(PinError::Link(folder));
    }
    let mut waiting = children(&folder, &left)?;
    while let Some(path) = waiting.pop() {
        left.take_entry()?;
        let found = fs::symlink_metadata(&path).map_err(|error| unreadable(&path, error))?;
        if found.is_symlink() {
            return Err(PinError::Link(path));
        }
        if found.is_dir() {
            waiting.append(&mut children(&path, &left)?);
            continue;
        }
        let (file, opened) = open_file(&path, &found)?;
        let mut bytes = Vec::new();
        file.take(left.bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| unreadable(&path, error))?;
        left.take_bytes(bytes.len() as u64)?;
        let inside = path
            .strip_prefix(&folder)
            .expect("every path was found under the folder");
        let executable = opened.permissions().mode() & 0o100 != 0;
        files.insert(text(inside)?, FolderFile { bytes, executable });
    }
    Ok(files)
}

/// The pin of files that were read whole, by the paths they are given under. It covers their
/// names and bytes, and not whether they may be run.
pub fn pin_contents(files: &BTreeMap<String, FolderFile>) -> PinnedFiles {
    let entries = files
        .iter()
        .map(|(path, file)| (path.clone(), PinnedEntry::File(sha256_hex(&file.bytes))))
        .collect();
    PinnedFiles(entries)
}

/// How much more a set of files may hold.
struct Allowance {
    entries: usize,
    bytes: u64,
    most_entries: usize,
    most_bytes: u64,
}

impl Allowance {
    fn new(entries: usize, bytes: u64) -> Allowance {
        Allowance {
            entries,
            bytes,
            most_entries: entries,
            most_bytes: bytes,
        }
    }

    fn take_entry(&mut self) -> Result<(), PinError> {
        self.entries = self
            .entries
            .checked_sub(1)
            .ok_or(PinError::TooManyEntries(self.most_entries))?;
        Ok(())
    }

    /// Fails when a file of this size is past what is left, before anyone reads it.
    fn check_bytes(&self, bytes: u64) -> Result<(), PinError> {
        if bytes > self.bytes {
            return Err(PinError::TooLarge(self.most_bytes));
        }
        Ok(())
    }

    fn take_bytes(&mut self, bytes: u64) -> Result<(), PinError> {
        self.bytes = self
            .bytes
            .checked_sub(bytes)
            .ok_or(PinError::TooLarge(self.most_bytes))?;
        Ok(())
    }
}

/// The paths of what is directly in `folder`, up to one more than is allowed in all. A folder of
/// millions of files is then not listed to its end, and what is listed is already too much.
fn children(folder: &Path, allowance: &Allowance) -> Result<Vec<PathBuf>, PinError> {
    fs::read_dir(folder)
        .and_then(|entries| {
            entries
                .take(allowance.most_entries.saturating_add(1))
                .map(|entry| Ok(entry?.path()))
                .collect()
        })
        .map_err(|error| unreadable(folder, error))
}

/// Opens the file at `path`, which a pin has by its real path. What took its place since is
/// refused unless it is a regular file too, and the open waits for nothing.
pub(crate) fn open_pinned(path: &Path) -> Result<File, PinError> {
    let found = fs::symlink_metadata(path).map_err(|error| unreadable(path, error))?;
    open_file(path, &found).map(|(file, _)| file)
}

/// Opens a regular file with what the opened file is. `found` says what was at its path: a socket
/// or a device is refused without an open. A link or a pipe that took the file's place since is
/// refused too, and the open waits for nothing.
fn open_file(path: &Path, found: &Metadata) -> Result<(File, Metadata), PinError> {
    if !found.is_file() {
        return Err(PinError::NotAFile(path.to_owned()));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(path)
        .map_err(|error| unreadable(path, error))?;
    let opened = file.metadata().map_err(|error| unreadable(path, error))?;
    if !opened.is_file() {
        return Err(PinError::NotAFile(path.to_owned()));
    }
    Ok((file, opened))
}

fn unreadable(path: &Path, error: io::Error) -> PinError {
    PinError::Unreadable {
        path: path.to_owned(),
        error,
    }
}

/// A path in a message. It may come from a cloned repository, and the message may be printed on a
/// terminal, so nothing in it can act there.
fn shown(path: &Path) -> String {
    path.to_string_lossy().escape_debug().to_string()
}

fn text(path: &Path) -> Result<String, PinError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| PinError::NameNotText(path.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with two files of 3 bytes and an empty folder, removed when dropped.
    struct Install(PathBuf);

    impl Install {
        fn new(name: &str) -> Install {
            let folder = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
            fs::create_dir_all(folder.join("empty")).unwrap();
            fs::write(folder.join("a"), "one").unwrap();
            fs::write(folder.join("b"), "two").unwrap();
            Install(folder.canonicalize().unwrap())
        }

        fn pin(&self, entries: usize, bytes: u64) -> Result<PinnedFiles, PinError> {
            pin_within(
                std::slice::from_ref(&self.0),
                &[],
                Allowance::new(entries, bytes),
            )
        }
    }

    impl Drop for Install {
        fn drop(&mut self) {
            // A folder left in the temporary folder harms nothing.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_install_exactly_at_both_limits_is_pinned_and_one_past_either_is_not() {
        let install = Install::new("halter-install-limits");
        assert_eq!(install.pin(4, 6).unwrap().entries().len(), 2);
        assert!(matches!(
            install.pin(3, 6),
            Err(PinError::TooManyEntries(3))
        ));
        assert!(matches!(install.pin(4, 5), Err(PinError::TooLarge(5))));
    }

    #[test]
    fn a_folder_past_the_limit_is_not_listed_whole() {
        let install = Install::new("halter-long-folder");
        let mut allowance = Allowance::new(1, 0);
        // What was taken already makes no difference, or a file found twice could hide another.
        allowance.take_entry().unwrap();
        assert_eq!(children(&install.0, &allowance).unwrap().len(), 2);
    }

    #[test]
    fn a_file_found_twice_does_not_hide_that_the_limit_is_passed() {
        let install = Install::new("halter-file-found-twice");
        let roots = [install.0.clone(), install.0.join("a")];
        assert!(pin_within(&roots, &[], Allowance::new(4, 6)).is_ok());
        assert!(matches!(
            pin_within(&roots, &[], Allowance::new(2, 6)),
            Err(PinError::TooManyEntries(2))
        ));
    }

    #[test]
    fn a_file_swapped_for_a_link_or_a_pipe_after_the_look_is_refused() {
        let install = Install::new("halter-swapped-file");
        let file = install.0.join("a");
        let found = fs::symlink_metadata(&file).unwrap();
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(install.0.join("b"), &file).unwrap();
        assert!(matches!(
            open_file(&file, &found),
            Err(PinError::Unreadable { .. })
        ));
        fs::remove_file(&file).unwrap();
        nix::unistd::mkfifo(&file, nix::sys::stat::Mode::S_IRWXU).unwrap();
        assert!(matches!(
            open_file(&file, &found),
            Err(PinError::NotAFile(_))
        ));
    }
}
