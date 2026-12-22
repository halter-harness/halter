//! Finds the stored paths that a disk may take for the same name as another path.

use std::collections::HashMap;

use crate::checkpoint_store::object_reader::is_object_id;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_git::{StoreGit, output_of};
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// For each of `paths`, the other paths in `snapshot` that may differ from it only in letter
/// case or in how an accent is written.
///
/// It names every such path and can name more, so a caller has to look at the disk before it
/// takes two names for one file.
pub(crate) fn names_alike(
    git: &StoreGit,
    snapshot: &str,
    paths: &[WorkspacePath],
) -> Result<Vec<Vec<WorkspacePath>>, CheckpointFailure> {
    let job = "listing a snapshot's files";
    if !is_object_id(snapshot) {
        return Err(failure(&format!("{job} failed: it has no usable id")));
    }
    let listed = git.command().map(|mut command| {
        command.args(["ls-tree", "-r", "-z", "--name-only", snapshot]);
        command
    });
    let listed = output_of(job, listed)?;
    let mut alike: HashMap<Vec<u8>, Vec<WorkspacePath>> = paths
        .iter()
        .map(|path| (loose_spelling(path.as_bytes()), Vec::new()))
        .collect();
    for name in listed.split(|&byte| byte == 0) {
        if let Some(found) = alike.get_mut(&loose_spelling(name)) {
            found.extend(WorkspacePath::new(name));
        }
    }
    let others_like = |path: &WorkspacePath| {
        let found = &alike[&loose_spelling(path.as_bytes())];
        found
            .iter()
            .filter(|other| *other != path)
            .cloned()
            .collect()
    };
    Ok(paths.iter().map(others_like).collect())
}

/// A spelling that two names share when a disk may take them for one.
///
/// An accented letter can be one character or a letter with a mark after it. Telling which
/// letters those are takes a table of all of Unicode, so in a name with any such character every
/// letter is left out, and only the rest has to be the same.
fn loose_spelling(name: &[u8]) -> Vec<u8> {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    let is_told_apart = |byte: &u8| byte.is_ascii() && !byte.is_ascii_alphabetic();
    name.iter().copied().filter(is_told_apart).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_disk_may_take_for_one_have_the_same_spelling() {
        let same = |one: &str, other: &str| {
            loose_spelling(one.as_bytes()) == loose_spelling(other.as_bytes())
        };
        assert!(same("src/Readme.md", "SRC/README.md"));
        assert!(same("caf\u{e9}-1.txt", "CAFE\u{301}-1.txt"));
        assert!(!same("caf\u{e9}-1.txt", "caf\u{e9}-2.txt"));
        assert!(!same("a.txt", "b.txt"));
        assert!(!same("a.txt", "a_txt"));
    }
}
