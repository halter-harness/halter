//! Finds the user's own repository around a workspace, and the parts of it Halter reads.
//!
//! The store is a git folder of its own, so git would miss the user's ignore files that lie
//! above the workspace or in the user's git folder. Halter names those places to git instead.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The most of a pointer file that is read. Git's own hold one path.
const POINTER_BYTES: u64 = 8_192;

/// Where a repository keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFolders {
    /// The folder with this working copy's own files, such as `HEAD` and the index.
    pub own: PathBuf,
    /// The folder with what all its working copies share, such as the branches. For most
    /// repositories it is the same one.
    pub shared: PathBuf,
}

/// The top folder of the repository `workspace` lies in: itself or the nearest folder above it
/// that has a git folder. None when it lies in no repository.
pub fn repository_top(workspace: &Path) -> Option<&Path> {
    workspace
        .ancestors()
        .find(|folder| git_folders(folder).own.join("HEAD").is_file())
}

/// The git folders of the repository with the top folder `top`. In a linked worktree or a
/// submodule `.git` is a file that names the first, and that can name the second in turn.
pub fn git_folders(top: &Path) -> GitFolders {
    let dot_git = top.join(".git");
    let own = match pointed_at(&dot_git, "gitdir: ") {
        Some(named) => top.join(named),
        None => dot_git,
    };
    let shared = match pointed_at(&own.join("commondir"), "") {
        Some(named) => own.join(named),
        None => own.clone(),
    };
    GitFolders { own, shared }
}

/// The ignore file that the repository with the top folder `top` keeps for itself,
/// `info/exclude` in its git folder. None when it has none.
///
/// Anything but a file there also gives none: git would wait for a writer on a named pipe.
pub fn exclude_file(top: &Path) -> Option<PathBuf> {
    let file = git_folders(top).shared.join("info/exclude");
    file.is_file().then_some(file)
}

/// The path a pointer file holds after `prefix`, or none when `file` is not such a file.
fn pointed_at(file: &Path, prefix: &str) -> Option<PathBuf> {
    // Checked first, so a named pipe put there is never opened, which would wait for a writer.
    if !fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(file)
        .ok()?
        .take(POINTER_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let mut named = bytes.strip_prefix(prefix.as_bytes())?;
    while let [rest @ .., b'\r' | b'\n'] = named {
        named = rest;
    }
    (!named.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(named)))
}
