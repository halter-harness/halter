//! Reads a file of the workspace for the screen, without waiting and only when it is small.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use nix::fcntl::OFlag;

/// The most bytes a file may hold to be read. A larger one isn't worth the time on the screen.
pub(crate) const LARGEST_FILE: u64 = 4 * 1024 * 1024;

/// The file's text, or none when it can't be read, isn't a regular file or UTF-8, or is too big to
/// be worth it.
///
/// A command can leave something else in a file's place. A plain open of a named pipe would wait
/// for its writer, and a read of a link to the terminal would take the user's keys.
pub(crate) fn read_small_file(path: &Path) -> Option<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlag::O_NONBLOCK | OFlag::O_NOCTTY).bits())
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    // One byte past the limit is read, so a file that grew past it is caught.
    file.take(LARGEST_FILE + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= LARGEST_FILE).then_some(text)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::fd::AsFd;

    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};

    use super::*;

    #[test]
    fn a_link_to_the_terminal_in_place_of_a_file_leaves_what_is_typed() {
        let link = std::env::temp_dir().join(format!("halter-terminal-{}", std::process::id()));
        let pty = nix::pty::openpty(None, None).unwrap();
        let terminal = nix::unistd::ttyname(&pty.slave).unwrap();
        std::os::unix::fs::symlink(terminal, &link).unwrap();
        std::fs::File::from(pty.master.try_clone().unwrap())
            .write_all(b"no\n")
            .unwrap();
        let is_typed = || {
            let mut ready = [PollFd::new(pty.slave.as_fd(), PollFlags::POLLIN)];
            poll(&mut ready, PollTimeout::from(1_000_u16)).unwrap() == 1
        };
        assert!(is_typed());

        assert_eq!(read_small_file(&link), None);
        assert!(is_typed(), "the line that was typed is still there to read");
        std::fs::remove_file(link).unwrap();
    }
}
