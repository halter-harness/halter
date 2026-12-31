//! Reads the script files a questioned command runs, where its commands run, so that the
//! answer to the question can be tied to the bytes each file held.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use nix::fcntl::OFlag;
use nix::unistd::{AccessFlags, access};
use serde::{Deserialize, Serialize};

use crate::approval::ScriptFile;
use crate::sandbox::stand_in::is_empty_stand_in_folder;
use crate::sha256::sha256_hex_read;
use crate::unchanged_file::read_unchanged;

/// The script files to read, with what every read needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptRequest {
    /// The folder a relative path starts from.
    pub workspace: PathBuf,
    /// The paths as the command names them.
    pub paths: Vec<String>,
    /// The folders a command may write in, or none when the operating system's own
    /// permissions say where it may write.
    pub writable: Option<Vec<PathBuf>>,
    /// The session's start, in seconds and nanoseconds since 1970: a file beside a script
    /// that changed at or after it is listed.
    pub changed_since: (i64, i64),
}

/// The script files read, and the files beside them that changed in the session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadScripts {
    /// Each script file, once, in the order the paths named it.
    pub files: Vec<ReadScript>,
    /// Up to [`CHANGED_BESIDE`] other files and folders in the script files' folders that
    /// changed in the session, shown as a script's path is, a folder's with a `/` after it, in
    /// order of path.
    pub changed_beside: Vec<String>,
    /// How many more changed beside them than are listed.
    pub more_changed_beside: u64,
}

/// A script file as it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadScript {
    /// Where the path led, with no links in it: relative to the workspace when inside it,
    /// absolute otherwise.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
    /// The SHA-256 of its bytes, in lowercase hex.
    pub sha256: String,
    /// When its content or details last changed, in seconds and nanoseconds since 1970. No
    /// command can set this back.
    pub changed_at: (i64, i64),
}

/// The most files beside the script files listed. An ordinary import loads a module from the
/// script's own folder, so one planted there runs too.
pub const CHANGED_BESIDE: usize = 5;

/// The largest script file read, in bytes. A larger one is not checked, so its call is not
/// run.
pub const LARGEST_SCRIPT: u64 = 64 * 1024 * 1024;

/// Reads each path in `request` that leads to a regular file in a folder a command may write.
///
/// A path that leads nowhere, to something other than a regular file or a named pipe, or to a file
/// a command could not have written gives nothing. Two paths that lead to the same file give it
/// once. Fails with the reason when a file that may count can't be read whole: it can't be opened,
/// it is a named pipe, whose content nobody can look at before it runs, its path is not UTF-8, it
/// is larger than [`LARGEST_SCRIPT`], or its path starts with `~`, which bash would expand to a
/// home folder this read does not know.
///
/// A file beside a script counts when it is a regular file, a folder or a named pipe, not itself a
/// link, that a command could have written. A folder changes when an entry is made in it, so a
/// package planted beside a script shows as its folder. An empty `.git` or `.halter` of the workspace
/// is the sandbox's own and doesn't count. A folder that can't be listed lists nothing, since what it
/// holds is shown, not checked.
pub fn read_scripts(request: &ScriptRequest) -> Result<ReadScripts, String> {
    let workspace = fs::canonicalize(&request.workspace).unwrap_or(request.workspace.clone());
    let writable: Option<Vec<PathBuf>> = request.writable.as_ref().map(|folders| {
        folders
            .iter()
            .map(|folder| fs::canonicalize(folder).unwrap_or(folder.clone()))
            .collect()
    });
    let mut files: Vec<ReadScript> = Vec::new();
    let mut folders: Vec<PathBuf> = Vec::new();
    for named in &request.paths {
        let Some((script, folder)) = read_one(&workspace, named, writable.as_deref())? else {
            continue;
        };
        if !files.iter().any(|known| known.path == script.path) {
            files.push(script);
        }
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let mut changed_beside: Vec<String> = folders
        .iter()
        .flat_map(|folder| changed_in(folder, request.changed_since, writable.as_deref()))
        .filter(|(path, _)| !is_empty_stand_in_folder(&workspace, path))
        .filter_map(|(path, is_folder)| {
            let shown = shown_path(&workspace, &path)?;
            Some(if is_folder {
                format!("{shown}/")
            } else {
                shown
            })
        })
        .filter(|path| !files.iter().any(|script| &script.path == path))
        .collect();
    changed_beside.sort();
    changed_beside.dedup();
    let more = changed_beside.split_off(CHANGED_BESIDE.min(changed_beside.len()));
    Ok(ReadScripts {
        files,
        changed_beside,
        more_changed_beside: u64::try_from(more.len()).unwrap_or(u64::MAX),
    })
}

/// The files, folders and named pipes in `folder`, not links, that changed at or after `since` and
/// that a command could have written, each a path and whether it is a folder.
fn changed_in(
    folder: &Path,
    since: (i64, i64),
    writable: Option<&[PathBuf]>,
) -> Vec<(PathBuf, bool)> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter_map(|path| {
            let details = fs::symlink_metadata(&path).ok()?;
            let changed = (details.ctime(), details.ctime_nsec()) >= since;
            let kind = details.file_type();
            // A device is a stand-in of the sandbox, since no command can make one.
            let kind_counts = kind.is_file() || kind.is_dir() || kind.is_fifo();
            (changed && kind_counts && may_write(&path, writable))
                .then_some((path, details.is_dir()))
        })
        .collect()
}

fn read_one(
    workspace: &Path,
    named: &str,
    writable: Option<&[PathBuf]>,
) -> Result<Option<(ReadScript, PathBuf)>, String> {
    if named.starts_with('~') {
        return Err(format!("{named} starts with ~"));
    }
    let path = match fs::canonicalize(workspace.join(named)) {
        Ok(path) => path,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(format!("{named}: {error}")),
    };
    if !may_write(&path, writable) {
        return Ok(None);
    }
    let Some(shown) = shown_path(workspace, &path) else {
        return Err(format!("the path of {named} is not UTF-8"));
    };
    let unread = |error: io::Error| format!("{shown}: {error}");
    // Its type is known before it is opened, so a named pipe is never opened.
    let kind = fs::metadata(&path).map_err(unread)?.file_type();
    if kind.is_fifo() {
        return Err(format!("{shown} is a named pipe"));
    }
    if !kind.is_file() {
        return Ok(None);
    }
    let file = File::options()
        .read(true)
        .custom_flags((OFlag::O_NONBLOCK | OFlag::O_NOFOLLOW).bits())
        .open(&path)
        .map_err(unread)?;
    let details = file.metadata().map_err(unread)?;
    if !details.is_file() {
        return Err(format!("{shown} was replaced while it was read"));
    }
    if details.len() > LARGEST_SCRIPT {
        return Err(format!("{shown} is larger than 64 MiB"));
    }
    let (sha256, size) = sha256_hex_read(file.take(LARGEST_SCRIPT + 1)).map_err(unread)?;
    if size > LARGEST_SCRIPT {
        return Err(format!("{shown} is larger than 64 MiB"));
    }
    let folder = path.parent().map_or(path.clone(), Path::to_path_buf);
    let script = ReadScript {
        path: shown,
        size,
        sha256,
        changed_at: (details.ctime(), details.ctime_nsec()),
    };
    Ok(Some((script, folder)))
}

/// The bytes of `file`, at its path from `workspace`, when they are still those the question
/// showed: the same size and the same SHA-256. Anything else gives none: a file that changed,
/// is gone, is no longer a regular file or can't be read.
///
/// This reads in the calling process, outside any sandbox. Bytes that match the hash are the
/// bytes the sandboxed read saw, so a link swapped in to a file the sandbox hides gives none.
pub fn read_as_shown(workspace: &Path, file: &ScriptFile) -> Option<Vec<u8>> {
    read_unchanged(&workspace.join(&file.path), file.size, &file.sha256)
}

/// Whether a command could write the file at `path`: inside one of `writable`, or with no
/// folders given, when the operating system lets this process write it or its folder.
fn may_write(path: &Path, writable: Option<&[PathBuf]>) -> bool {
    match writable {
        Some(folders) => folders.iter().any(|folder| path.starts_with(folder)),
        None => {
            access(path, AccessFlags::W_OK).is_ok()
                || path
                    .parent()
                    .is_some_and(|folder| access(folder, AccessFlags::W_OK).is_ok())
        }
    }
}

/// `path` relative to `workspace` when inside it, absolute otherwise, or none when it is not
/// UTF-8.
fn shown_path(workspace: &Path, path: &Path) -> Option<String> {
    let shown = path.strip_prefix(workspace).unwrap_or(path);
    shown.to_str().map(str::to_owned)
}
