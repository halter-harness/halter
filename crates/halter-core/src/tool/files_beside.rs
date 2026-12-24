//! Tells whether a file beside the script files of a questioned command changed while the question
//! was open and a background job ran, so that an answer doesn't cover a file that a job swapped.

use std::fs::{self, File, Metadata};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use serde::{Deserialize, Serialize};

use super::script_read::{ScriptRequest, may_write, read_one, real_paths, shown_path};
use crate::sha256::sha256_hex_read;

/// A file, a folder or a link beside a script file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileBeside {
    /// Relative to the workspace when inside it, absolute otherwise. A folder's ends in `/`.
    pub path: String,
    /// When its content or details last changed, in seconds and nanoseconds since 1970.
    pub changed_at: (i64, i64),
    /// The SHA-256 of a regular file's bytes, or none for anything else, for a file that did not
    /// change in the session, for one that can't be read and for one past [`MOST_BYTES_HASHED`].
    pub sha256: Option<String>,
}

/// The most bytes read in one look, over all files beside the scripts. A file past it is known by
/// the time of its last change alone.
pub const MOST_BYTES_HASHED: u64 = 64 * 1024 * 1024;

/// What lies beside the script files that `request` names, in order of path: each regular file,
/// folder and link that a command could have written, the script files among them.
///
/// A file that changed at or after the time in `request` comes with the hash of its bytes, since a
/// program that keeps a file mapped can write to it again without a new time of change. Git's own folder is left out: no job can write there, and Git itself changes
/// it when the user asks for a status. Fails with the reason when a script file can't be read, as
/// `read_scripts` does. A folder that can't be listed gives nothing.
pub fn files_beside(request: &ScriptRequest) -> Result<Vec<FileBeside>, String> {
    let (workspace, writable) = real_paths(request);
    let mut folders: Vec<PathBuf> = Vec::new();
    for named in &request.paths {
        if let Some((_, folder)) = read_one(&workspace, named, writable.as_deref())?
            && !folders.contains(&folder)
        {
            folders.push(folder);
        }
    }
    let mut paths: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|entries| entries.filter_map(Result::ok))
        .map(|entry| entry.path())
        .filter(|path| !path.ends_with(".git") && may_write(path, writable.as_deref()))
        .collect();
    paths.sort();
    let mut bytes_left = MOST_BYTES_HASHED;
    Ok(paths
        .iter()
        .filter_map(|path| {
            look_at(path, request.changed_since, &mut bytes_left)
                .and_then(|look| Some(named(shown_path(&workspace, path)?, look)))
        })
        .collect())
}

/// The path of the first file in `now` that is not in `before` as it is now, or none when nothing
/// changed. One that is gone doesn't count, since a program can't load it.
pub(crate) fn changed_since<'a>(before: &[FileBeside], now: &'a [FileBeside]) -> Option<&'a str> {
    let is_as_before = |now: &FileBeside| {
        before.iter().any(|before| {
            before.path == now.path
                && match (&before.sha256, &now.sha256) {
                    (Some(before), Some(now)) => before == now,
                    _ => before.changed_at == now.changed_at,
                }
        })
    };
    now.iter()
        .find(|now| !is_as_before(now))
        .map(|changed| changed.path.as_str())
}

/// One entry of a folder: its details and the hash of its bytes.
type Look = (Metadata, Option<String>);

fn look_at(path: &Path, since: (i64, i64), bytes_left: &mut u64) -> Option<Look> {
    let details = fs::symlink_metadata(path).ok()?;
    if !(details.is_file() || details.is_dir() || details.is_symlink()) {
        return None;
    }
    let sha256 = if details.is_file() && changed_at(&details) >= since {
        hash_of(path, bytes_left)
    } else {
        None
    };
    Some((details, sha256))
}

/// The hash of the file at `path`, when it is no larger than `bytes_left`, from which its size is
/// taken.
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
    let (sha256, size) = sha256_hex_read(std::io::Read::take(file, *bytes_left)).ok()?;
    *bytes_left -= size;
    Some(sha256)
}

fn named(path: String, (details, sha256): Look) -> FileBeside {
    FileBeside {
        path: if details.is_dir() {
            format!("{path}/")
        } else {
            path
        },
        changed_at: changed_at(&details),
        sha256,
    }
}

fn changed_at(details: &Metadata) -> (i64, i64) {
    (details.ctime(), details.ctime_nsec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256::sha256_hex;

    fn file(path: &str, second: i64, sha256: Option<&str>) -> FileBeside {
        FileBeside {
            path: path.to_owned(),
            changed_at: (second, 0),
            sha256: sha256.map(str::to_owned),
        }
    }

    #[test]
    fn a_file_counts_as_changed_by_its_bytes_and_without_them_by_its_time() {
        let before = [
            file("lib/", 5, None),
            file("log", 5, None),
            file("util.sh", 5, Some("aa")),
        ];
        let after = |now: FileBeside| changed_since(&before, &[now]).map(str::to_owned);
        assert_eq!(changed_since(&before, &before), None);
        // Written anew with the same bytes.
        assert_eq!(after(file("util.sh", 6, Some("aa"))), None);
        // New bytes and an old time, as a write to a mapped file can leave them.
        let swapped = after(file("util.sh", 5, Some("bb")));
        assert_eq!(swapped.as_deref(), Some("util.sh"));
        assert_eq!(after(file("lib/", 6, None)).as_deref(), Some("lib/"));
        // Too large to be read the first time.
        assert_eq!(after(file("log", 6, Some("cc"))).as_deref(), Some("log"));
        let new = after(file("json.py", 1, Some("aa")));
        assert_eq!(new.as_deref(), Some("json.py"));
        assert_eq!(changed_since(&before, &[]), None);
    }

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
