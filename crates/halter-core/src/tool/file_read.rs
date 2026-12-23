//! Reads one whole file that the model named, where the session's commands run.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use serde::{Deserialize, Serialize};

/// The largest file that is read, in bytes.
pub const LARGEST_FILE: u64 = 50 * 1024 * 1024;

/// The file to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRequest {
    /// The folder a relative path starts from.
    pub workspace: PathBuf,
    /// The path.
    pub path: PathBuf,
}

/// Reads the file `request` names, with links followed.
///
/// Fails with the reason, in words that follow a colon, when it can't be opened, when it is
/// anything but a regular file, and when it is larger than [`LARGEST_FILE`]. A named pipe with
/// nobody at its other end fails as well, and holds nothing up.
pub fn read_file(request: &FileRequest) -> Result<Vec<u8>, String> {
    read_opened(open_to_read(&request.workspace.join(&request.path))?)
}

/// Opens the regular file at `path`, or says why not as `read_file` does.
pub(crate) fn open_to_read(path: &Path) -> Result<File, String> {
    let file = File::options()
        .read(true)
        .custom_flags(OFlag::O_NONBLOCK.bits())
        .open(path)
        .map_err(as_text)?;
    // Of the opened file, so that nothing can take its place after this look.
    let details = file.metadata().map_err(as_text)?;
    if details.is_dir() {
        return Err("it is a folder".to_owned());
    }
    if !details.is_file() {
        return Err("it is not a regular file".to_owned());
    }
    Ok(file)
}

/// The bytes of an opened file, or why there are none, as `read_file` says it.
pub(crate) fn read_opened(file: File) -> Result<Vec<u8>, String> {
    read_up_to(file, LARGEST_FILE)
}

fn read_up_to(file: File, most: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    // It can grow while it is read.
    file.take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(as_text)?;
    if bytes.len() as u64 > most {
        return Err(format!("it is over {} MiB", most / 1024 / 1024));
    }
    Ok(bytes)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "it stands where an error is turned into another"
)]
fn as_text(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "there is no such file".to_owned(),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn the_largest_file_has_fifty_mebibytes() {
        let name = format!("halter-largest-file-test-{}", std::process::id());
        let request = FileRequest {
            workspace: std::env::temp_dir(),
            path: name.into(),
        };
        let path = request.workspace.join(&request.path);
        let file = File::create(&path).unwrap();
        // Nothing is written, so it takes no room on the disk.
        file.set_len(50 * MIB).unwrap();
        let at = read_file(&request).map(|bytes| bytes.len());
        file.set_len(50 * MIB + 1).unwrap();
        let past = read_file(&request);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(at, Ok(50 * 1024 * 1024));
        assert_eq!(past, Err("it is over 50 MiB".to_owned()));
    }

    #[test]
    fn a_file_is_read_up_to_the_limit_and_refused_one_byte_past_it() {
        let name = format!("halter-file-read-test-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, [&[b'a'; 1024].repeat(1024)[..], b"b"].concat()).unwrap();
        let (at, past) = (
            read_up_to(open_to_read(&path).unwrap(), MIB + 1),
            read_up_to(open_to_read(&path).unwrap(), MIB),
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(at.map(|bytes| bytes.len()), Ok(1024 * 1024 + 1));
        assert_eq!(past, Err("it is over 1 MiB".to_owned()));
    }
}
