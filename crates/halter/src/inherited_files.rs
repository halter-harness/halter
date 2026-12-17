//! Closes the files a process inherited open, so the commands it starts cannot reach them.

use std::fs;
use std::os::fd::RawFd;

use nix::errno::Errno;

/// Closes every file this process has open beyond the standard three, but those in `keep`.
///
/// Whatever started Halter may have left files open without marking them to close, and every
/// program Halter starts would get them, a sandboxed command included. Call it before this
/// process opens any file of its own that it means to keep.
pub(crate) fn close_inherited(keep: &[RawFd]) -> Result<(), String> {
    let listed =
        fs::read_dir("/dev/fd").map_err(|error| format!("cannot list the open files: {error}"))?;
    let numbers: Vec<RawFd> = listed
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    for number in numbers {
        if number > 2 && !keep.contains(&number) {
            // The listing's own file is closed already, and EBADF says so.
            match nix::unistd::close(number) {
                Ok(()) | Err(Errno::EBADF) => {}
                Err(error) => return Err(format!("cannot close file {number}: {error}")),
            }
        }
    }
    Ok(())
}
