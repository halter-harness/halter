//! Finds the stored paths that a disk may take for the same name as another path.

use std::collections::{HashMap, HashSet};

use crate::checkpoint_store::object_reader::is_object_id;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_git::{StoreGit, output_of};
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// For each of `paths`, the paths in `snapshot` that are not among them and may differ from it
/// only in letter case or in how a character is written.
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
    let asked: HashSet<&[u8]> = paths.iter().map(WorkspacePath::as_bytes).collect();
    let mut alike: HashMap<Vec<u8>, Vec<WorkspacePath>> = paths
        .iter()
        .map(|path| (loose_spelling(path.as_bytes()), Vec::new()))
        .collect();
    for name in listed.split(|&byte| byte == 0) {
        if let Some(found) = alike.get_mut(&loose_spelling(name))
            && !asked.contains(name)
        {
            found.extend(WorkspacePath::new(name));
        }
    }
    let others_like = |path: &WorkspacePath| alike[&loose_spelling(path.as_bytes())].clone();
    Ok(paths.iter().map(others_like).collect())
}

/// The characters outside ASCII that a disk may take for ASCII ones, in any letter case. No
/// other character is spelled in ASCII alone.
const LIKE_ASCII: [(char, &str); 13] = [
    ('\u{37e}', ";"),
    ('\u{1fef}', "`"),
    ('\u{212a}', "k"),
    ('\u{17f}', "s"),
    ('\u{df}', "ss"),
    ('\u{1e9e}', "ss"),
    ('\u{fb00}', "ff"),
    ('\u{fb01}', "fi"),
    ('\u{fb02}', "fl"),
    ('\u{fb03}', "ffi"),
    ('\u{fb04}', "ffl"),
    ('\u{fb05}', "st"),
    ('\u{fb06}', "st"),
];

/// A spelling that two paths share when a disk may take them for one.
///
/// An accented letter can be one character or a letter with a mark after it, and so can a sign
/// such as `\u{2260}`. Telling which characters those are takes a table of all of Unicode, so in a
/// folder or file name with any such character everything that can carry a mark is left out, and
/// only the rest has to be the same.
pub(crate) fn loose_spelling(path: &[u8]) -> Vec<u8> {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    let parts: Vec<Vec<u8>> = path.split(|&byte| byte == b'/').map(loose_part).collect();
    parts.join(&b'/')
}

/// As [`loose_spelling`], of one folder or file name.
pub(crate) fn loose_part(name: &[u8]) -> Vec<u8> {
    let mut plain = String::from_utf8_lossy(name).into_owned();
    for (character, spelled) in LIKE_ASCII {
        plain = plain.replace(character, spelled);
    }
    if plain.is_ascii() {
        return plain.to_ascii_lowercase().into_bytes();
    }
    let carries_no_mark = |byte: &u8| {
        byte.is_ascii() && !byte.is_ascii_alphabetic() && !matches!(byte, b'<' | b'=' | b'>')
    };
    plain.bytes().filter(carries_no_mark).collect()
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
        // A Kelvin sign is a K, and one sign can be a plain one with a stroke through it.
        assert!(same("K.txt", "\u{212a}.txt"));
        assert!(same("STRASSE", "stra\u{df}e"));
        assert!(same("a\u{2260}b", "a=\u{338}b"));
        // Only the part of a path with such a character is compared loosely.
        assert!(!same("caf\u{e9}/abc.ts", "caf\u{e9}/abd.ts"));
        assert!(same("caf\u{e9}/Abc.ts", "cafe\u{301}/abc.ts"));
        assert!(!same("a.txt", "a_txt"));
    }
}
