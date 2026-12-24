//! Tells which paths differ between two snapshots, and where only what they cover differs.

use std::collections::{BTreeSet, HashMap};
use std::iter;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::snapshot_note::{SnapshotNote, lies_at_or_in};
use crate::checkpoint_store::store_git::{StoreGit, output_of};
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// Two snapshots to compare, by their ids.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SnapshotPair {
    /// The earlier one.
    pub before: String,
    /// The later one.
    pub after: String,
}

/// One path that is not the same in two snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathChange {
    /// The path.
    pub path: WorkspacePath,
    /// What the earlier snapshot says is there.
    pub before: AtPath,
    /// What the later one says.
    pub after: AtPath,
}

/// What differs between two snapshots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Difference {
    /// The paths that both snapshots knew and that are not the same, sorted by path.
    pub changes: Vec<PathChange>,
    /// The files and folders that one of the two did not know yet, sorted, with none in another.
    /// What changed there cannot be told.
    pub not_known: Vec<WorkspacePath>,
}

/// What a snapshot says is at a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum AtPath {
    /// A file.
    File {
        /// The id of its contents in the store.
        contents: String,
        /// Its permission bits.
        mode: u32,
    },
    /// A symbolic link.
    Link {
        /// The id of its target in the store.
        target: String,
    },
    /// A folder with a git repository of its own, whose files the snapshot does not hold. A
    /// snapshot leaves such a folder out, so this is only what became one while it was taken.
    Repository,
    /// Nothing.
    Nothing,
    /// The snapshot does not cover the path, so it cannot tell.
    NotCovered,
}

/// What differs in each of `pairs`. None for a pair of which the store no longer has both
/// snapshots. Two that are the same one still tell what it did not know.
///
/// A path is said to be created or deleted only when both snapshots cover it. A renamed file is
/// one deleted and one created. Two changes are not told: one of permission bits alone, unless
/// it decides whether the file can be executed, and one of a path that neither snapshot holds.
pub(crate) fn compare(
    git: &StoreGit,
    pairs: &[SnapshotPair],
) -> Result<Vec<Option<Difference>>, CheckpointFailure> {
    let mut reader = ObjectReader::start(git)?;
    // The pairs of a session share most of their snapshots.
    let mut notes: HashMap<&str, Option<SnapshotNote>> = HashMap::new();
    for id in pairs.iter().flat_map(|pair| [&pair.before, &pair.after]) {
        if !notes.contains_key(id.as_str()) {
            notes.insert(id, reader.read_note(id)?);
        }
    }
    let changes = pairs.iter().map(|pair| {
        let note = |id: &String| notes.get(id.as_str()).and_then(Option::as_ref);
        let (Some(before), Some(after)) = (note(&pair.before), note(&pair.after)) else {
            return Ok(None);
        };
        let not_known = in_either(&before.not_known, &after.not_known);
        if pair.before == pair.after {
            let changes = Vec::new();
            return Ok(Some(Difference { changes, not_known }));
        }
        let listed = git.command().map(|mut command| {
            command
                .args(["diff-tree", "-r", "-z", "--raw", "--no-renames"])
                .args([&pair.before, &pair.after]);
            command
        });
        let listed = output_of("comparing two snapshots", listed)?;
        let changes = changes_in(&listed, before, after, &not_known)
            .ok_or_else(|| failure("comparing two snapshots failed: git's answer is not a list"))?;
        Ok(Some(Difference { changes, not_known }))
    });
    changes.collect()
}

/// The places in one of two lists, sorted, with none in another.
pub(crate) fn in_either(one: &[WorkspacePath], other: &[WorkspacePath]) -> Vec<WorkspacePath> {
    let all: BTreeSet<&WorkspacePath> = one.iter().chain(other).collect();
    let mut places: Vec<WorkspacePath> = Vec::new();
    for place in all {
        // What sorts between a folder and a path in it can be a name of its own, such as `a-b`
        // between `a` and `a/b`.
        let folders = iter::successors(place.folder(), WorkspacePath::folder);
        if !folders
            .into_iter()
            .any(|folder| places.binary_search(&folder).is_ok())
        {
            places.push(place.clone());
        }
    }
    places
}

/// The changes outside `not_known` in what `git diff-tree` printed: for each path a line with both
/// modes and both ids, a zero byte, the path and another zero byte. None when it is anything else.
fn changes_in(
    listed: &[u8],
    before: &SnapshotNote,
    after: &SnapshotNote,
    not_known: &[WorkspacePath],
) -> Option<Vec<PathChange>> {
    let mut fields = listed.split(|&byte| byte == 0);
    let mut changes = Vec::new();
    loop {
        let about = fields.next()?;
        if about.is_empty() {
            return Some(changes);
        }
        let path = WorkspacePath::new(fields.next()?)?;
        let about = std::str::from_utf8(about).ok()?.strip_prefix(':')?;
        let [old_mode, new_mode, old_id, new_id, _] =
            about.split(' ').collect::<Vec<_>>().try_into().ok()?;
        if lies_at_or_in(&path, not_known).is_some() {
            continue;
        }
        changes.push(PathChange {
            before: at_path(&path, old_mode, old_id, before)?,
            after: at_path(&path, new_mode, new_id, after)?,
            path,
        });
    }
}

/// What a snapshot with this `note` says is at `path`, where git gives `mode` and `id`. None
/// when git gives a mode it does not have.
fn at_path(path: &WorkspacePath, mode: &str, id: &str, note: &SnapshotNote) -> Option<AtPath> {
    let file = |can_execute| AtPath::File {
        contents: id.to_owned(),
        mode: note.modes.of(path, can_execute),
    };
    Some(match mode {
        "100644" => file(false),
        "100755" => file(true),
        "120000" => AtPath::Link {
            target: id.to_owned(),
        },
        "160000" => AtPath::Repository,
        "000000" if note.may_leave_out(path) => AtPath::NotCovered,
        "000000" => AtPath::Nothing,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::snapshot_note::FileModes;

    #[test]
    fn what_one_snapshot_did_not_know_is_no_change() {
        let path = |name: &str| WorkspacePath::new(name).unwrap();
        let note = |not_known: &[&str]| SnapshotNote {
            left_out: Vec::new(),
            unnamed: 0,
            not_known: not_known.iter().map(|name| path(name)).collect(),
            modes: FileModes::new(0o644),
            repository: None,
        };
        let (before, after) = (note(&["a", "b/c"]), note(&["a/x", "a-b", "b"]));
        let not_known = in_either(&before.not_known, &after.not_known);
        assert_eq!(not_known, ["a", "a-b", "b"].map(path));
        let line = ":000000 100644 0000 1111 A";
        let listed = ["a", "a/x", "ab", "b/c/d"].map(|name| format!("{line}\0{name}\0"));
        let changes = changes_in(listed.concat().as_bytes(), &before, &after, &not_known);
        let told: Vec<_> = changes
            .unwrap()
            .into_iter()
            .map(|change| change.path)
            .collect();
        assert_eq!(told, [path("ab")]);
        assert!(before.may_leave_out(&path("b/c/d")) && !before.may_leave_out(&path("b/x")));
    }

    #[test]
    fn what_became_a_repository_during_the_snapshot_is_told() {
        let note = SnapshotNote {
            left_out: Vec::new(),
            unnamed: 0,
            not_known: Vec::new(),
            modes: FileModes::new(0o644),
            repository: None,
        };
        let listed = b":100644 160000 1111 2222 T\0lib\0";
        let changes = changes_in(listed, &note, &note, &[]).unwrap();
        let expected = PathChange {
            path: WorkspacePath::new(b"lib").unwrap(),
            before: AtPath::File {
                contents: "1111".to_owned(),
                mode: 0o644,
            },
            after: AtPath::Repository,
        };
        assert_eq!(changes, [expected]);
        assert_eq!(
            changes_in(b":100644 170000 1 2 T\0lib\0", &note, &note, &[]),
            None
        );
    }
}
