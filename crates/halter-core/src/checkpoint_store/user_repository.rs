//! Finds the ignore file that the user's own repository keeps in its git folder.
//!
//! The store is a git folder of its own, so git would look for this file there and miss the
//! user's. Halter names the user's file to git instead.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// The most of a pointer file that is read. Git's own hold one path.
const POINTER_BYTES: u64 = 8_192;

/// The ignore file that the repository with the top folder `top` keeps for itself,
/// `info/exclude` in its git folder. None when it has none.
///
/// Anything but a file there also gives none: git would wait for a writer on a named pipe.
pub fn exclude_file(top: &Path) -> Option<PathBuf> {
    let git_folder = git_folder(top);
    let shared = match pointed_at(&git_folder.join("commondir"), "") {
        Some(named) => git_folder.join(named),
        None => git_folder,
    };
    let file = shared.join("info/exclude");
    file.is_file().then_some(file)
}

/// The git folder of the repository with the top folder `top`. In a linked worktree or a
/// submodule `.git` is a file that names it, and it can name a shared one in turn.
fn git_folder(top: &Path) -> PathBuf {
    let dot_git = top.join(".git");
    match pointed_at(&dot_git, "gitdir: ") {
        Some(named) => top.join(named),
        None => dot_git,
    }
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
