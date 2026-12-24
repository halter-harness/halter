//! Finds the folders that Git would take for a repository's own, wherever a command may write.
//!
//! Such a folder is mostly called `.git`, and a file of that name can lead to one with any name.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::WatchedPlaces;
use super::state::read_plain_file;

const GIT_FOLDER: &str = ".git";

/// The file that points Git at the folder with the settings and hooks that worktrees share.
const COMMON_FOLDER_FILE: &str = "commondir";

/// The folders in a repository's own that hold those of its submodules and linked worktrees.
const HOLD_MORE: [&str; 2] = ["modules", "worktrees"];

/// A folder's identity on its disk, which it keeps when it is moved there.
pub(crate) type FolderId = (u64, u64);

/// A folder that Git would read settings and hooks from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitFolder {
    pub(crate) path: PathBuf,
    pub(crate) id: FolderId,
}

/// Every folder with settings and hooks in the workspace, which is the current folder, and in the
/// other places of `places`. The workspace's own `.git` is left out, since the sandbox closes it.
///
/// No link to a folder is followed, but for a `.git` that is one. A folder that can't be listed for
/// want of permission is opened to its owner for the moment.
pub(crate) fn git_folders(workspace: &Path, places: &WatchedPlaces) -> Vec<GitFolder> {
    let own = fs::metadata(workspace.join(GIT_FOLDER)).ok();
    let mut found = Found {
        places,
        seen: own.iter().map(id_of).collect(),
        folders: Vec::new(),
    };
    let mut to_list: Vec<PathBuf> = places.also_searched.clone();
    to_list.push(workspace.to_owned());
    while let Some(folder) = to_list.pop() {
        // A folder that is gone or out of reach holds nothing that a command made.
        let Ok(names) = names_in(&folder) else {
            continue;
        };
        let is_workspace = folder == workspace;
        if !is_workspace && looks_like_git_folder(&names) {
            found.add(folder.clone());
            // Git takes no path through a `.git` for a part of a project, so no more than these
            // can count. A folder with another name can hold more of the project.
            if folder.file_name().is_some_and(is_git_name) {
                to_list.extend(HOLD_MORE.iter().map(|name| folder.join(name)));
                continue;
            }
        }
        for entry in names {
            let path = folder.join(&entry.name);
            let is_git = is_git_name(&entry.name);
            if is_git && is_workspace {
                continue;
            }
            if entry.is_folder {
                to_list.push(path);
            } else if is_git {
                found.add_named_by(&path, &folder);
            }
        }
    }
    found.folders
}

/// Whether a disk that takes capitals for small letters could find `name` when Git asks for `.git`.
pub(crate) fn is_git_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(GIT_FOLDER)
}

fn id_of(metadata: &Metadata) -> FolderId {
    (metadata.dev(), metadata.ino())
}

struct Found<'a> {
    places: &'a WatchedPlaces,
    seen: BTreeSet<FolderId>,
    folders: Vec<GitFolder>,
}

impl Found<'_> {
    /// Adds the folder at `path`, and the one that its `commondir` file names.
    fn add(&mut self, path: PathBuf) {
        let mut next = Some(path);
        while let Some(path) = next.take() {
            let Ok(metadata) = fs::metadata(&path) else {
                return;
            };
            let id = id_of(&metadata);
            if !metadata.is_dir() || !self.seen.insert(id) {
                return;
            }
            next = pointed_at(&path.join(COMMON_FOLDER_FILE), "", &path)
                .and_then(|named| self.in_reach(&named));
            self.folders.push(GitFolder { path, id });
        }
    }

    /// Adds the folder that `dot_git`, a `.git` in `folder` that is a file or a link, leads to.
    fn add_named_by(&mut self, dot_git: &Path, folder: &Path) {
        let named = pointed_at(dot_git, "gitdir: ", folder);
        if let Some(real) = self.in_reach(&named.unwrap_or_else(|| dot_git.to_owned())) {
            self.add(real);
        }
    }

    /// The real path of `path` when a command can write there. What lies elsewhere is the user's.
    fn in_reach(&self, path: &Path) -> Option<PathBuf> {
        let real = path.canonicalize().ok()?;
        let lies_in = |folders: &[PathBuf]| folders.iter().any(|folder| real.starts_with(folder));
        (lies_in(&self.places.writable) && !lies_in(&self.places.closed)).then_some(real)
    }
}

/// The path that the pointer file at `file` names after `start`, taken from `folder`.
fn pointed_at(file: &Path, start: &str, folder: &Path) -> Option<PathBuf> {
    let mut named = read_plain_file(file).ok()?;
    named.drain(..named.starts_with(start.as_bytes()).then_some(start.len())?);
    while named.last().is_some_and(|byte| b"\r\n".contains(byte)) {
        named.pop();
    }
    (!named.is_empty()).then(|| folder.join(OsString::from_vec(named)))
}

struct Entry {
    name: OsString,
    is_folder: bool,
}

/// Whether Git could take a folder that holds `names` for a repository's own. It asks for more, and
/// a command can add that later.
fn looks_like_git_folder(names: &[Entry]) -> bool {
    let holds = |name: &str| {
        names
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(name))
    };
    holds("HEAD") && (holds("objects") || holds(COMMON_FOLDER_FILE))
}

fn names_in(folder: &Path) -> io::Result<Vec<Entry>> {
    match list(folder) {
        // Git can enter a folder that nobody may list.
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            let mode = fs::symlink_metadata(folder)?.permissions().mode();
            fs::set_permissions(folder, Permissions::from_mode(mode | 0o700))?;
            let names = list(folder);
            fs::set_permissions(folder, Permissions::from_mode(mode))?;
            names
        }
        listed => listed,
    }
}

fn list(folder: &Path) -> io::Result<Vec<Entry>> {
    fs::read_dir(folder)?
        .map(|entry| {
            let entry = entry?;
            Ok(Entry {
                is_folder: entry.file_type()?.is_dir(),
                name: entry.file_name(),
            })
        })
        .collect()
}
