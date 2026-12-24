//! Closes the files a process inherited open, so the commands it starts cannot reach them.

use std::fs::{self, File, OpenOptions};
use std::ops::Range;
use std::os::fd::RawFd;

use nix::errno::Errno;
use nix::sys::resource::{Resource, getrlimit};

/// The highest file number tried when the open files cannot be listed and the system sets no
/// lower limit. Trying every possible number would take minutes at an unlimited limit.
const MOST_FILES_TRIED: RawFd = 65_536;

/// Closes every file this process has open beyond the standard three, but those in `keep`.
///
/// Whatever started Halter may have left files open without marking them to close, and every
/// program Halter starts would get them, a sandboxed command included. Call it before this
/// process opens any file of its own that it means to keep. When `/dev/fd` cannot be listed,
/// as in a container with no `/proc`, every number up to the open-file limit is closed instead.
pub(crate) fn close_inherited(keep: &[RawFd]) -> Result<(), String> {
    let numbers: Vec<RawFd> = match fs::read_dir("/dev/fd") {
        Ok(listed) => listed
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .collect(),
        Err(_) => every_possible_number().collect(),
    };
    for number in numbers {
        if number > 2 && !keep.contains(&number) {
            // The listing's own file is closed already, and EBADF says so, as it does for
            // each number that was never open.
            match nix::unistd::close(number) {
                Ok(()) | Err(Errno::EBADF) => {}
                Err(error) => return Err(format!("cannot close file {number}: {error}")),
            }
        }
    }
    Ok(())
}

/// Opens the pipe that Halter passed at file number `number` again, as a file that no started
/// program inherits, and closes the inherited one. So nothing that runs in the sandbox is given a
/// pipe on which it could speak for the program that started it.
pub(crate) fn take_pipe(number: RawFd, options: &OpenOptions) -> Result<File, String> {
    let pipe = options
        .open(format!("/dev/fd/{number}"))
        .map_err(|error| format!("cannot open pipe {number}: {error}"))?;
    nix::unistd::close(number).map_err(|error| format!("cannot close pipe {number}: {error}"))?;
    Ok(pipe)
}

/// Takes the status pipe that Halter passed at file number `number`, as [`take_pipe`] does.
pub(crate) fn take_status_pipe(number: RawFd) -> Result<File, String> {
    take_pipe(number, OpenOptions::new().write(true))
}

/// Every file number this process could have open, from the first after the standard three.
fn every_possible_number() -> Range<RawFd> {
    let limit = getrlimit(Resource::RLIMIT_NOFILE).map_or(MOST_FILES_TRIED, |(soft, _)| {
        RawFd::try_from(soft).map_or(MOST_FILES_TRIED, |soft| soft.min(MOST_FILES_TRIED))
    });
    3..limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_possible_number_stays_under_the_open_file_limit() {
        let numbers = every_possible_number();
        let (soft, _) = getrlimit(Resource::RLIMIT_NOFILE).unwrap();
        assert_eq!(numbers.start, 3);
        assert!(numbers.end > 3);
        assert!(u64::try_from(numbers.end).unwrap() <= soft);
    }
}
