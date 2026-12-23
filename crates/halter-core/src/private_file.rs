//! Replaces a file that only the user may read, whole or not at all.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;

/// Writes `bytes` to `path`, readable by the user alone, making its folder when missing.
///
/// The whole file is written to `beside`, a path in the same folder that no other process uses
/// now, and then takes the place of the old one. What a killed Halter left at `beside` is removed. A kill part way or a full disk leaves the old
/// file. Only when the very last step fails, the flush of the folder, is the new one there, and a
/// power cut may undo it.
pub(crate) fn replace_private_file(path: &Path, beside: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().unwrap_or(path);
    make_private_folder(folder)?;
    write_new(beside, bytes)
        .and_then(|()| fs::rename(beside, path))
        .inspect_err(|_| {
            // The first failure is the one to report, and only the user can read what is left.
            let _ = fs::remove_file(beside);
        })?;
    // Without this a power cut could bring back what the user took away.
    File::open(folder)?.sync_all()
}

/// Makes `folder` and those above it where they are missing, for the user alone.
pub(crate) fn make_private_folder(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Writes `bytes` to a file only the user can read, and waits until the disk has them.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // One that is there already would keep the rights and the owner it has.
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        Ok(()) | Err(_) => {}
    }
    let mut file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
