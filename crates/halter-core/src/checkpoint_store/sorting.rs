//! Decides for each listed path whether a snapshot stores it, drops it or leaves it out.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use nix::libc;
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::index_file::IndexFile;
use crate::checkpoint_store::listing::Listing;
use crate::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
use crate::checkpoints::CheckpointFailure;
use crate::restore_files::is_temporary_name;
use crate::sandbox::stand_in::is_left_stand_in;
use crate::workspace_path::WorkspacePath;

/// How much of a workspace a store takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotLimits {
    /// The largest file, in bytes.
    pub file_bytes: u64,
    /// The largest file an ignore rule names, in bytes. None leaves every such file out.
    pub ignored_file_bytes: Option<u64>,
    /// The most files.
    pub files: u64,
    /// The most bytes in all files together.
    pub bytes: u64,
}

impl SnapshotLimits {
    /// Halter's own limits: 10 MiB for a file and 1 MiB for an ignored one, 300,000 files and
    /// 4 GiB.
    pub const DEFAULT: SnapshotLimits = SnapshotLimits {
        file_bytes: 10 * 1024 * 1024,
        ignored_file_bytes: Some(1024 * 1024),
        files: 300_000,
        bytes: 4 * 1024 * 1024 * 1024,
    };
}

/// What a snapshot covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    /// How much the store takes.
    pub limits: SnapshotLimits,
    /// The files and folders the session's rules hide. In the sandbox they look empty, so what
    /// is seen there says nothing about them.
    pub hidden: Vec<WorkspacePath>,
}

/// What a snapshot does with the listed paths.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Sorted {
    /// The stored files that are gone or no longer covered.
    pub(crate) drop: Vec<WorkspacePath>,
    /// The files and links to store, new or again.
    pub(crate) store: Vec<ToStore>,
    /// The stored files that only something other than their contents changed of, with the
    /// permission bits they have now.
    pub(crate) touched: Vec<(WorkspacePath, u32)>,
    /// What the snapshot does not cover.
    pub(crate) left_out: Vec<LeftOut>,
}

/// One file or link to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToStore {
    pub(crate) path: WorkspacePath,
    /// A file's permission bits, or none for a link.
    pub(crate) mode: Option<u32>,
    pub(crate) bytes: u64,
}

/// What is at a path now, looked at once.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    File {
        bytes: u64,
        mode: u32,
        modified: i64,
    },
    Link {
        bytes: u64,
    },
    /// Nothing, or a folder, which git stores by the files in it.
    NoFile,
    Special,
    Unreadable,
}

/// Sorts the paths in `listing`, looking at each on the disk once. `index` is what the store
/// holds.
///
/// Fails when the store holds nothing yet and the workspace is over the limits on files or
/// bytes. Half as many files again as the limit, by their names, are refused without a look at
/// them, so files that are too big or can't be read count too. A store that has files already
/// takes what fits, and the rest is left out.
pub(crate) fn sort_paths(
    workspace: &Path,
    listing: Listing,
    index: &IndexFile,
    coverage: &Coverage,
) -> Result<Sorted, CheckpointFailure> {
    let limits = &coverage.limits;
    let mut sorting = Sorting {
        workspace,
        index,
        real_folders: HashMap::new(),
        closed: BTreeSet::new(),
        sorted: Sorted::default(),
    };
    for path in &coverage.hidden {
        let there = fs::symlink_metadata(workspace.join(path.as_path()));
        if !there.is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
            sorting.leave_out_all(path.clone(), LeftOutReason::Hidden);
        }
    }
    for folder in listing.ignored_folders {
        sorting.leave_out_all(folder, LeftOutReason::IgnoredFolder);
    }
    for folder in listing.unreadable {
        sorting.leave_out_all(folder, LeftOutReason::Unreadable);
    }
    for folder in listing.nested {
        sorting.leave_out_all(folder, LeftOutReason::NestedRepository);
    }
    let ignored: BTreeSet<WorkspacePath> = listing.ignored_files.into_iter().collect();
    if index.files() == 0 {
        let listed = listing
            .changed
            .iter()
            .filter(|path| !ignored.contains(path));
        let files = listed.filter(|path| !sorting.is_left_alone(path)).count() as u64;
        // Looking at each of a million files takes longer than a snapshot may. Near the limit only
        // that look tells, since it leaves files out that are too big or can't be read.
        if files > limits.files.saturating_add(limits.files / 2) {
            return Err(CheckpointFailure::OverLimit { files, bytes: 0 });
        }
    }
    for path in listing.changed {
        if !ignored.contains(&path) {
            sorting.sort_changed(path, limits.file_bytes);
        }
    }
    for path in ignored {
        match limits.ignored_file_bytes {
            Some(limit) => sorting.sort_changed(path, limit),
            None if sorting.is_closed(&path) => {}
            // In a folder that cannot be entered nobody can tell a file from a folder.
            None if sorting.is_out_of_reach(&path) => {
                sorting.leave_out(path, LeftOutReason::Unreadable);
            }
            None => sorting.leave_out(path, LeftOutReason::IgnoredFile),
        }
    }
    for path in listing.touched {
        if let Found::File { mode, .. } = sorting.look_at(&path) {
            sorting.sorted.touched.push((path, mode));
        }
    }
    let mut sorted = sorting.sorted;
    // A folder left out can lie in another one, and its files are dropped for each.
    sorted.drop.sort();
    sorted.drop.dedup();
    keep_within(limits, index, &mut sorted)?;
    sorted.left_out.sort();
    Ok(sorted)
}

struct Sorting<'a> {
    workspace: &'a Path,
    index: &'a IndexFile,
    /// The folders looked at so far, and whether each is a folder itself and not a link.
    real_folders: HashMap<WorkspacePath, bool>,
    /// The files and folders left out with everything in them.
    closed: BTreeSet<WorkspacePath>,
    sorted: Sorted,
}

impl Sorting<'_> {
    fn sort_changed(&mut self, path: WorkspacePath, limit: u64) {
        if self.is_left_alone(&path) {
            return;
        }
        // Nobody owns an empty file that keeps a protected path from being made while a command runs.
        // It is gone when the command ends.
        if is_left_stand_in(self.workspace, &self.workspace.join(path.as_path())) {
            self.drop_stored(path);
            return;
        }
        match self.look_at(&path) {
            Found::File {
                bytes, modified, ..
            } if bytes > limit => {
                self.leave_out(path, LeftOutReason::TooBig { bytes, modified });
            }
            Found::File { bytes, mode, .. } => self.sorted.store.push(ToStore {
                path,
                mode: Some(mode),
                bytes,
            }),
            Found::Link { bytes } => self.sorted.store.push(ToStore {
                path,
                mode: None,
                bytes,
            }),
            Found::NoFile => self.drop_stored(path),
            Found::Special => self.leave_out(path, LeftOutReason::Special),
            Found::Unreadable => self.leave_out(path, LeftOutReason::Unreadable),
        }
    }

    fn leave_out(&mut self, path: WorkspacePath, reason: LeftOutReason) {
        self.sorted.left_out.push(LeftOut {
            path: path.clone(),
            reason,
        });
        self.drop_stored(path);
    }

    /// Leaves out `path` with everything below it.
    fn leave_out_all(&mut self, path: WorkspacePath, reason: LeftOutReason) {
        if self.is_closed(&path) {
            return;
        }
        let stored = self.index.inside(path.as_bytes());
        self.sorted
            .drop
            .extend(stored.filter_map(WorkspacePath::new));
        self.closed.insert(path.clone());
        self.leave_out(path, reason);
    }

    /// Whether the name of `path` alone tells that it is not stored and needs no word: a folder it
    /// lies in is left out, or a restore that was killed left it and it belongs to nobody.
    fn is_left_alone(&self, path: &WorkspacePath) -> bool {
        is_temporary_name(path.name().as_encoded_bytes()) || self.is_closed(path)
    }

    /// Whether `path` or a folder it lies in is left out with everything in it.
    fn is_closed(&self, path: &WorkspacePath) -> bool {
        self.closed.contains(path) || path.folder().is_some_and(|folder| self.is_closed(&folder))
    }

    /// Whether the disk refuses to say what is at `path`.
    fn is_out_of_reach(&self, path: &WorkspacePath) -> bool {
        let found = fs::symlink_metadata(self.workspace.join(path.as_path()));
        found.is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
    }

    fn drop_stored(&mut self, path: WorkspacePath) {
        if self.index.size(path.as_bytes()).is_some() {
            self.sorted.drop.push(path);
        }
    }

    fn look_at(&mut self, path: &WorkspacePath) -> Found {
        // Git does not follow a link on the way to a file, so nothing is stored below one.
        if !path.folder().is_none_or(|folder| self.is_real(folder)) {
            return Found::NoFile;
        }
        let file = self.workspace.join(path.as_path());
        let found = match fs::symlink_metadata(&file) {
            Ok(found) => found,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                return Found::Unreadable;
            }
            Err(_) => return Found::NoFile,
        };
        let kind = found.file_type();
        if kind.is_symlink() {
            Found::Link { bytes: found.len() }
        } else if kind.is_dir() {
            Found::NoFile
        } else if !kind.is_file() {
            Found::Special
        } else if can_open(&file) {
            Found::File {
                bytes: found.len(),
                mode: found.permissions().mode() & 0o777,
                modified: modified(&found),
            }
        } else {
            Found::Unreadable
        }
    }

    /// Whether `folder` and every folder above it, up to the workspace, is a folder itself.
    fn is_real(&mut self, folder: WorkspacePath) -> bool {
        if let Some(&known) = self.real_folders.get(&folder) {
            return known;
        }
        let is_real = folder.folder().is_none_or(|above| self.is_real(above))
            && !fs::symlink_metadata(self.workspace.join(folder.as_path()))
                .is_ok_and(|found| found.is_symlink());
        self.real_folders.insert(folder, is_real);
        is_real
    }
}

/// When a file's contents last changed, in nanoseconds since 1970.
pub(crate) fn modified(file: &Metadata) -> i64 {
    let seconds = file.mtime().saturating_mul(1_000_000_000);
    seconds.saturating_add(file.mtime_nsec())
}

/// Whether the file can be read. A file that vanished since it was looked at counts as one that
/// can, and git drops it.
fn can_open(file: &Path) -> bool {
    // Never waits, even if a named pipe has taken the file's place since.
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file);
    !opened.is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
}

/// Leaves out the new files that would take the store past its limits, or fails when the store
/// holds nothing yet.
fn keep_within(
    limits: &SnapshotLimits,
    index: &IndexFile,
    sorted: &mut Sorted,
) -> Result<(), CheckpointFailure> {
    let is_new = |file: &ToStore| index.size(file.path.as_bytes()).is_none();
    let new = || sorted.store.iter().filter(|file| is_new(file));
    let (new_files, new_bytes) = (new().count() as u64, new().map(|file| file.bytes).sum());
    let dropped = sorted
        .drop
        .iter()
        .filter_map(|path| index.size(path.as_bytes()));
    // A stored file that grew stays covered, so it counts before any new one.
    let changed = || sorted.store.iter().filter(|file| !is_new(file));
    let grown: u64 = changed().map(|file| file.bytes).sum();
    let before = changed().filter_map(|file| index.size(file.path.as_bytes()));
    let mut files = index.files() - sorted.drop.len() as u64;
    let mut bytes = index.bytes() + grown - dropped.sum::<u64>() - before.sum::<u64>();
    if files + new_files <= limits.files && bytes + new_bytes <= limits.bytes {
        return Ok(());
    }
    if index.files() == 0 {
        return Err(CheckpointFailure::OverLimit {
            files: new_files,
            bytes: new_bytes,
        });
    }
    for file in std::mem::take(&mut sorted.store) {
        if !is_new(&file) {
            sorted.store.push(file);
        } else if files < limits.files && bytes + file.bytes <= limits.bytes {
            files += 1;
            bytes += file.bytes;
            sorted.store.push(file);
        } else {
            sorted.left_out.push(LeftOut {
                path: file.path,
                reason: LeftOutReason::StoreFull,
            });
        }
    }
    Ok(())
}
