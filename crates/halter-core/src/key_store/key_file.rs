//! The file in Halter's home folder that holds the stored keys, readable by the user alone.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::KeyStoreError;
use crate::private_file::replace_private_file;

/// The rights that anyone but the owner has.
const RIGHTS_OF_OTHERS: u32 = 0o077;

/// Where the key file of the Halter whose home folder is `home` lies, when it has one.
pub fn key_file(home: &Path) -> PathBuf {
    home.join("keys.json")
}

/// What the key file in `home` holds, or none when there is no file.
pub(super) fn read(home: &Path) -> Result<Option<Vec<u8>>, KeyStoreError> {
    let path = key_file(home);
    let unreadable = |error: io::Error| KeyStoreError::Unreadable {
        place: path.display().to_string(),
        problem: error.to_string(),
    };
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(error)),
    };
    let mode = file.metadata().map_err(unreadable)?.permissions().mode();
    if mode & RIGHTS_OF_OTHERS != 0 {
        return Err(KeyStoreError::OpenToOthers(path));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(unreadable)?;
    Ok(Some(bytes))
}

/// Replaces the key file in `home`, whole or not at all. Only the holder of the store's lock
/// calls it, so the file beside it has one name, and one that a kill left is written over.
pub(super) fn write(home: &Path, bytes: &[u8]) -> io::Result<()> {
    let path = key_file(home);
    replace_private_file(&path, &path.with_extension("json.new"), bytes)
}
