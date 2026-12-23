//! The file in Halter's home folder that holds the stored keys, readable by the user alone.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::KeyStoreError;
use crate::private_file::replace_private_file;

/// The rights that anyone but the owner has.
const RIGHTS_OF_OTHERS: u32 = 0o077;

/// Where the key file of the Halter whose home folder is `home` lies, when it has one.
pub(super) fn key_file(home: &Path) -> PathBuf {
    home.join("keys.json")
}

/// Where a new key file is written before it takes the place of the old one.
fn file_beside(home: &Path) -> PathBuf {
    home.join("keys.json.new")
}

/// The files in `home` that hold keys, the one a kill left behind included. A file that can't be
/// looked at counts.
pub(super) fn files_with_keys(home: &Path) -> Vec<PathBuf> {
    let files = [key_file(home), file_beside(home)];
    let is_there = |file: &PathBuf| match fs::symlink_metadata(file) {
        Ok(_) => true,
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    };
    files.into_iter().filter(is_there).collect()
}

/// What the key file in `home` holds, or none when there is no file.
pub(super) fn read(home: &Path) -> Result<Option<Vec<u8>>, KeyStoreError> {
    let path = key_file(home);
    let unreadable = |error: io::Error| KeyStoreError::Unreadable {
        place: path.display().to_string(),
        problem: error.to_string(),
    };
    match fs::symlink_metadata(&path) {
        Ok(found) if found.is_symlink() => return Err(KeyStoreError::IsALink(path)),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(error)),
    }
    let mut file = File::open(&path).map_err(unreadable)?;
    let mode = file.metadata().map_err(unreadable)?.permissions().mode();
    if mode & RIGHTS_OF_OTHERS != 0 {
        return Err(KeyStoreError::OpenToOthers(path));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(unreadable)?;
    Ok(Some(bytes))
}

/// Replaces the key file in `home`, whole or not at all. Only the holder of the store's lock
/// calls it, so the file beside it has one name, and one that a kill left is removed.
pub(super) fn write(home: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_private_file(&key_file(home), &file_beside(home), bytes)
}
