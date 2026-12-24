//! Tells whether something beside the script files of a questioned command changed while the
//! question was open and a background job ran, so that an answer doesn't cover a file that a job
//! swapped.

use std::fs::{self, File, Metadata};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use serde::Serialize;

use super::script_read::{ScriptRequest, may_write, read_one, real_paths};
use crate::sha256::{sha256_hex, sha256_hex_read};

/// The most bytes read in one look, over all files beside the scripts, the smallest first. A file
/// past it is known by the time of its last change alone.
pub const MOST_BYTES_HASHED: u64 = 64 * 1024 * 1024;

/// The SHA-256 over what lies in the folders of the script files that `request` names. It is
/// another one once an entry there that a command could have written is new, gone or changed.
///
/// A file that changed at or after the time in `request` counts with its bytes, since a program that
/// keeps a file mapped can write to it again without a new time of change. Every other entry, a
/// folder, a link or a named pipe among them, counts with that time. Git's own folder is left out:
/// no job can write there, and Git itself changes it when the user asks for a status.
///
/// Fails with the reason when a script file can't be read, as `read_scripts` does. A folder that
/// can't be listed counts as empty.
pub fn beside_sha256(request: &ScriptRequest) -> Result<String, String> {
    let (workspace, writable) = real_paths(request);
    let mut paths: Vec<PathBuf> = Vec::new();
    for named in &request.paths {
        if let Some((_, folder)) = read_one(&workspace, named, writable.as_deref())? {
            paths.extend(entries_of(&folder));
        }
    }
    paths.retain(|path| !path.ends_with(".git") && may_write(path, writable.as_deref()));
    let mut entries: Vec<(PathBuf, Metadata)> = paths
        .into_iter()
        .filter_map(|path| {
            let details = fs::symlink_metadata(&path).ok()?;
            Some((path, details))
        })
        .collect();
    entries.sort_by(|(path, details), (other_path, other)| {
        (details.len(), path).cmp(&(other.len(), other_path))
    });
    let mut bytes_left = MOST_BYTES_HASHED;
    let states: Vec<State> = entries
        .iter()
        .map(|(path, details)| state_of(path, details, request.changed_since, &mut bytes_left))
        .collect();
    let bytes = serde_json::to_vec(&states).map_err(|error| error.to_string())?;
    Ok(sha256_hex(&bytes))
}

fn entries_of(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).map_or_else(
        |_| Vec::new(),
        |entries| entries.filter_map(Result::ok).map(|e| e.path()).collect(),
    )
}

/// An entry of a folder as far as a change of it matters.
#[derive(Serialize)]
struct State<'a> {
    path: &'a [u8],
    /// Its kind and its permissions.
    mode: u32,
    content: Content,
}

#[derive(Serialize)]
enum Content {
    /// The SHA-256 of a file's bytes.
    Bytes(String),
    /// When it last changed, in seconds and nanoseconds since 1970.
    ChangedAt(i64, i64),
}

fn state_of<'a>(
    path: &'a Path,
    details: &Metadata,
    since: (i64, i64),
    bytes_left: &mut u64,
) -> State<'a> {
    let changed_at = (details.ctime(), details.ctime_nsec());
    let sha256 = if details.is_file() && changed_at >= since {
        hash_of(path, bytes_left)
    } else {
        None
    };
    State {
        path: path.as_os_str().as_bytes(),
        mode: details.mode(),
        content: sha256.map_or(
            Content::ChangedAt(changed_at.0, changed_at.1),
            Content::Bytes,
        ),
    }
}

/// The hash of the file at `path`, when it is no larger than `bytes_left`, from which its size is
/// taken. None when it is larger or can't be read.
fn hash_of(path: &Path, bytes_left: &mut u64) -> Option<String> {
    let file = File::options()
        .read(true)
        .custom_flags((OFlag::O_NONBLOCK | OFlag::O_NOFOLLOW).bits())
        .open(path)
        .ok()?;
    let details = file.metadata().ok()?;
    if !details.is_file() || details.len() > *bytes_left {
        return None;
    }
    let (sha256, size) = sha256_hex_read(file.take(*bytes_left)).ok()?;
    *bytes_left -= size;
    Some(sha256)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_bytes_hold_for_all_files_together() {
        let path = std::env::temp_dir().join(format!("halter-hash-of-{}", std::process::id()));
        fs::write(&path, "true\n").unwrap();
        let mut bytes_left = 9;
        let hashes = [(); 2].map(|()| hash_of(&path, &mut bytes_left));
        fs::remove_file(&path).unwrap();
        assert_eq!(hashes, [Some(sha256_hex(b"true\n")), None]);
    }
}
