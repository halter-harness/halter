//! Reads the script files a questioned command runs, where its commands run, so that the
//! answer to the question can be tied to the bytes each file held.

use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use nix::unistd::{AccessFlags, access};
use serde::{Deserialize, Serialize};

use crate::sha256::sha256_hex_read;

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

/// Reads each path in `request` that leads to a regular file in a folder a command may write.
///
/// A path that leads nowhere, to something other than a regular file, or to a file a command
/// could not have written gives nothing, and neither does one that cannot be read. Two paths
/// that lead to the same file give it once.
pub fn read_scripts(request: &ScriptRequest) -> Vec<ReadScript> {
    let workspace = fs::canonicalize(&request.workspace).unwrap_or(request.workspace.clone());
    let writable: Option<Vec<PathBuf>> = request.writable.as_ref().map(|folders| {
        folders
            .iter()
            .map(|folder| fs::canonicalize(folder).unwrap_or(folder.clone()))
            .collect()
    });
    let mut read: Vec<ReadScript> = Vec::new();
    for named in &request.paths {
        let Some(script) = read_one(&workspace, named, writable.as_deref()) else {
            continue;
        };
        if !read.iter().any(|known| known.path == script.path) {
            read.push(script);
        }
    }
    read
}

fn read_one(workspace: &Path, named: &str, writable: Option<&[PathBuf]>) -> Option<ReadScript> {
    let path = fs::canonicalize(workspace.join(named)).ok()?;
    let may_write = match writable {
        Some(folders) => folders.iter().any(|folder| path.starts_with(folder)),
        None => path
            .parent()
            .is_some_and(|folder| access(folder, AccessFlags::W_OK).is_ok()),
    };
    if !may_write {
        return None;
    }
    let file = File::open(&path).ok()?;
    let details = file.metadata().ok()?;
    if !details.is_file() {
        return None;
    }
    let (sha256, size) = sha256_hex_read(&file).ok()?;
    let shown = match path.strip_prefix(workspace) {
        Ok(inside) => inside.to_str()?.to_owned(),
        Err(_) => path.to_str()?.to_owned(),
    };
    Some(ReadScript {
        path: shown,
        size,
        sha256,
        changed_at: (details.ctime(), details.ctime_nsec()),
    })
}
