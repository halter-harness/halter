//! The way from Halter to the socket of the program that runs a model, short enough for the system.

use std::fs::File;
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(target_os = "macos")]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The longest path of a Unix socket, in bytes, on macOS and on Linux. The system's own limit
/// counts the zero byte after it.
const LONGEST: usize = if cfg!(target_os = "macos") { 103 } else { 107 };

/// Whether the system takes `path` as the path of a Unix socket.
pub(crate) fn is_short_enough(path: &Path) -> bool {
    path.as_os_str().len() <= LONGEST
}

/// A path to a socket that the system takes, however long the socket's own path is. It leads there
/// as long as this value is kept, also when a folder on the way is moved.
#[derive(Debug)]
pub struct ModelSocket {
    path: PathBuf,
    /// The path goes through the open folder.
    _folder: Option<File>,
}

impl ModelSocket {
    /// The way to the socket `name` in `folder`. The folder has to be there, and the socket can come
    /// later.
    pub(crate) fn in_folder(folder: &Path, name: &str) -> io::Result<ModelSocket> {
        let path = folder.join(name);
        if is_short_enough(&path) {
            return Ok(ModelSocket {
                path,
                _folder: None,
            });
        }
        let folder = File::open(folder)?;
        Ok(ModelSocket {
            path: short_path(&folder)?.join(name),
            _folder: Some(folder),
        })
    }

    /// The path to connect to.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Linux shows a process its own open files, and a path can go on from there.
#[cfg(target_os = "linux")]
#[expect(clippy::unnecessary_wraps, reason = "macOS has to look at the folder")]
fn short_path(folder: &File) -> io::Result<PathBuf> {
    let number = folder.as_raw_fd().to_string();
    Ok(Path::new("/proc/self/fd").join(number))
}

/// macOS finds a folder by the numbers of its disk and of itself.
#[cfg(target_os = "macos")]
fn short_path(folder: &File) -> io::Result<PathBuf> {
    let found = folder.metadata()?;
    let numbers = [found.dev(), found.ino()].map(|number| number.to_string());
    Ok(Path::new("/.vol").join(numbers.join("/")))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::net::{UnixListener, UnixStream};

    use super::*;

    #[test]
    fn a_socket_is_reached_however_long_its_path_is() {
        let name = format!("halter-model-socket-{}", std::process::id());
        let top = std::env::temp_dir().join(name);
        let near = top.join("near");
        fs::create_dir_all(&near).unwrap();
        // Bound while its path is short, since the system takes no long one here either.
        let _listener = UnixListener::bind(near.join("s")).unwrap();
        let short = ModelSocket::in_folder(&near, "s").unwrap();
        assert_eq!(short.path(), near.join("s"));
        UnixStream::connect(short.path()).unwrap();

        let deep = top.join("d".repeat(120));
        fs::rename(&near, &deep).unwrap();
        assert!(UnixStream::connect(deep.join("s")).is_err());
        let reached = ModelSocket::in_folder(&deep, "s").unwrap();
        let connected = UnixStream::connect(reached.path());
        fs::remove_dir_all(&top).unwrap();
        connected.unwrap();
    }
}
