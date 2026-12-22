//! Reads where the user's own repository stands, from its files alone. No git command runs in
//! it.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::object_reader::is_object_id;
use crate::checkpoint_store::user_repository::{git_folders, repository_top};
use crate::sha256::sha256_hex;

/// The most of one reference file that is read. Git's own hold one id or one name.
const REFERENCE_BYTES: u64 = 4_096;

/// How many bytes of the index's end hold the checksum git writes there.
const CHECKSUM_BYTES: i64 = 20;

/// Where a repository stands: enough to say that it moved, and never enough to move it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryState {
    /// The branch that is checked out, or none when a commit is.
    pub branch: Option<String>,
    /// The commit that is checked out, or none when the branch has none yet or its reference
    /// is kept in a form Halter does not read.
    pub commit: Option<String>,
    /// A hash that changes when something is staged.
    pub index: Option<String>,
    /// One hash over every branch, tag and stash with the commit each names. In a repository
    /// that keeps them in git's table form, it is over the list of its table files, which
    /// changes with each of them, and the branch and the commit are not known.
    pub references: String,
    /// The same hash without the branch that is checked out, so a new commit on it leaves this
    /// as it was.
    pub other_references: String,
}

/// Where the repository that holds `workspace` stands, or none when no repository does.
///
/// What cannot be read is left out, so this never fails a snapshot.
pub(crate) fn repository_state(workspace: &Path) -> Option<RepositoryState> {
    let folders = git_folders(repository_top(workspace)?);
    let index = index_checksum(&folders.own.join("index"));
    if let Some(tables) = read_short(&folders.own.join("reftable/tables.list")) {
        let references = sha256_hex(tables.as_bytes());
        // Its `HEAD` names a branch that does not exist, for programs that look for the file.
        return Some(RepositoryState {
            branch: None,
            commit: None,
            index,
            other_references: references.clone(),
            references,
        });
    }
    let mut references = references_in(&folders.shared);
    let all = hash_of(&references);
    let head = read_short(&folders.own.join("HEAD")).unwrap_or_default();
    let (branch, commit) = match head.strip_prefix("ref: ") {
        Some(name) => {
            let commit = references.remove(name);
            let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
            (Some(branch.to_owned()), commit)
        }
        None => (None, Some(head).filter(|head| is_object_id(head))),
    };
    Some(RepositoryState {
        branch,
        commit,
        index,
        references: all,
        other_references: hash_of(&references),
    })
}

/// One hash over `references`, each a name with the commit it names.
fn hash_of(references: &BTreeMap<String, String>) -> String {
    let listed: Vec<String> = references
        .iter()
        .map(|(name, commit)| format!("{commit} {name}"))
        .collect();
    sha256_hex(listed.join("\n").as_bytes())
}

/// Every branch, tag and stash of the git folder `shared`, with the commit it names. A file of
/// its own counts before a line in the packed list, as it does for git.
fn references_in(shared: &Path) -> BTreeMap<String, String> {
    let packed = match fs::metadata(shared.join("packed-refs")) {
        Ok(found) if found.is_file() => {
            fs::read_to_string(shared.join("packed-refs")).unwrap_or_default()
        }
        _ => String::new(),
    };
    // A command can write the list, and what stands for a commit is shown to the user and to the
    // model. So it has to be an id.
    let mut references: BTreeMap<String, String> = packed
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(commit, name)| is_object_id(commit) && is_the_users(name))
        .map(|(commit, name)| (name.to_owned(), commit.to_owned()))
        .collect();
    let mut folders = vec![PathBuf::from("refs/heads"), PathBuf::from("refs/tags")];
    let mut files = vec![PathBuf::from("refs/stash")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(shared.join(&folder)).into_iter().flatten() {
            let Ok(entry) = entry else { continue };
            let inside = folder.join(entry.file_name());
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(inside);
            } else {
                files.push(inside);
            }
        }
    }
    for file in files {
        // A link in the reference's place can lead to any file, whose text must not end up in a
        // snapshot's note.
        if let Some(commit) = read_short(&shared.join(&file)).filter(|text| is_object_id(text)) {
            references.insert(file.to_string_lossy().into_owned(), commit);
        }
    }
    references
}

/// Whether a reference is one the user made, and not a copy of another repository's.
fn is_the_users(name: &str) -> bool {
    name.starts_with("refs/heads/") || name.starts_with("refs/tags/") || name == "refs/stash"
}

/// The first bytes of a short text file, trimmed. None when it is not a file that holds text.
fn read_short(file: &Path) -> Option<String> {
    // Checked first, so a named pipe put there is never opened, which would wait for a writer.
    if !fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    File::open(file)
        .ok()?
        .take(REFERENCE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    Some(text.trim_end().to_owned())
}

/// A hash of the checksum at the end of an index file. It is hashed again since a link in the
/// index's place can lead to any file, whose last bytes must not end up in a snapshot's note.
fn index_checksum(file: &Path) -> Option<String> {
    if !fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut index = File::open(file).ok()?;
    index.seek(SeekFrom::End(-CHECKSUM_BYTES)).ok()?;
    let mut checksum = Vec::new();
    index.read_to_end(&mut checksum).ok()?;
    Some(sha256_hex(&checksum))
}
