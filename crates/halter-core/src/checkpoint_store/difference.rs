//! Tells which paths differ between two snapshots, and where only what they cover differs.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::snapshot_note::SnapshotNote;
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
    /// Where a change cannot be told.
    #[serde(flatten)]
    pub untold: Untold,
    /// What the earlier snapshot did not know.
    #[serde(default, skip_serializing_if = "NotKnown::is_empty")]
    pub not_known_before: NotKnown,
}

/// Where nobody can tell what changed between two snapshots. Elsewhere, what is not among the
/// changes stayed as it was, also in a place that one of the two did not know: each session's later
/// snapshots say what changed in one, so until then it is as a later one finds it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Untold {
    /// Where something may have changed that the earlier snapshot did not know.
    #[serde(default, skip_serializing_if = "NotKnown::is_empty")]
    pub changed_unknown: NotKnown,
    /// What each of the two did not know, when the later one no longer knew something that the
    /// earlier one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forgotten: Option<Forgotten>,
}

/// What two snapshots did not know, of which the later one knew less.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forgotten {
    before: NotKnown,
    after: NotKnown,
}

impl Untold {
    /// Between a snapshot that did not know `before` and a later one that did not know `after`,
    /// with something changed in `changed_unknown`.
    pub(crate) fn new(changed_unknown: NotKnown, before: &NotKnown, after: &NotKnown) -> Untold {
        let forgotten = Forgotten {
            before: before.clone(),
            after: after.clone(),
        };
        let is_one = forgotten.places().next().is_some();
        Untold {
            changed_unknown,
            forgotten: is_one.then_some(forgotten),
        }
    }

    /// Whether every change is told.
    pub fn is_empty(&self) -> bool {
        self.changed_unknown.is_empty() && self.forgotten.is_none()
    }

    /// Whether `path` can have changed without anyone knowing.
    pub fn holds(&self, path: &WorkspacePath) -> bool {
        self.changed_unknown.holds(path) || self.has_forgotten(path)
    }

    /// Whether the earlier snapshot knew `path` and the later one did not.
    pub(crate) fn has_forgotten(&self, path: &WorkspacePath) -> bool {
        self.forgotten
            .as_ref()
            .is_some_and(|it| it.after.holds(path) && !it.before.holds(path))
    }

    /// The files and folders in which something can have changed.
    pub(crate) fn places(&self) -> impl Iterator<Item = &WorkspacePath> {
        let forgotten = self.forgotten.iter().flat_map(Forgotten::places);
        self.changed_unknown.places().iter().chain(forgotten)
    }
}

impl Forgotten {
    fn places(&self) -> impl Iterator<Item = &WorkspacePath> {
        let after = self.after.places().iter();
        let after = after.filter(|place| !self.before.holds(place));
        let known = self.before.known().iter();
        after.chain(known.filter(|path| self.after.holds(path)))
    }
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

/// What differs in each of `pairs` of snapshots of one session. None for a pair of which the store
/// no longer has both. Nothing differs between two that are the same one.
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
        let not_known_before = before.not_known.clone();
        if pair.before == pair.after {
            return Ok(Some(Difference {
                not_known_before,
                ..Difference::default()
            }));
        }
        let changed_unknown = changed_unknown_between(pair, before, after, &mut reader)?;
        let untold = Untold::new(changed_unknown, &before.not_known, &after.not_known);
        let listed = git.command().map(|mut command| {
            command
                .args(["diff-tree", "-r", "-z", "--raw", "--no-renames"])
                .args([&pair.before, &pair.after]);
            command
        });
        let listed = output_of("comparing two snapshots", listed)?;
        let changes = changes_in(&listed, before, after)
            .ok_or_else(|| failure("comparing two snapshots failed: git's answer is not a list"))?;
        Ok(Some(Difference {
            changes,
            untold,
            not_known_before,
        }))
    });
    changes.collect()
}

/// How many snapshots may lie between two before nobody looks through all of them. Each has a note
/// that names every file it leaves out.
const LOOKED_THROUGH: usize = 5;

/// Where something may have changed between the snapshots of `pair`, in what the earlier one did
/// not know. That is all of it when the later one does not go on from the earlier one, does so
/// through more than [`LOOKED_THROUGH`] others or through one that knew more, whose changes since
/// then no note names.
fn changed_unknown_between(
    pair: &SnapshotPair,
    before: &SnapshotNote,
    after: &SnapshotNote,
    reader: &mut ObjectReader<'_>,
) -> Result<NotKnown, CheckpointFailure> {
    if before.not_known.is_empty() {
        return Ok(NotKnown::default());
    }
    let mut changed = after.changed_unknown.clone();
    let mut id = pair.after.clone();
    for _ in 0..=LOOKED_THROUGH {
        let snapshot = reader.read_snapshot(&id)?;
        let Some(parent) = snapshot.and_then(|snapshot| snapshot.parent) else {
            break;
        };
        if parent == pair.before {
            // One in between can have known less than the earlier one.
            return Ok(changed.and(&before.not_known));
        }
        let Some(note) = reader.read_note(&parent)? else {
            break;
        };
        if note.not_known.and(&before.not_known) != before.not_known {
            break;
        }
        changed = changed.or(&note.changed_unknown);
        id = parent;
    }
    Ok(before.not_known.clone())
}

/// The changes in what `git diff-tree` printed, of the paths that both snapshots knew: for each
/// path a line with both modes and both ids, a zero byte, the path and another zero byte. None
/// when it is anything else.
fn changes_in(
    listed: &[u8],
    before: &SnapshotNote,
    after: &SnapshotNote,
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
        if before.not_known.holds(&path) || after.not_known.holds(&path) {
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
            not_known: NotKnown::new(
                &not_known.iter().map(|name| path(name)).collect::<Vec<_>>(),
                &[],
            ),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        let (before, after) = (note(&["a", "b/c"]), note(&["a/x", "a-b", "b"]));
        let not_known = before.not_known.or(&after.not_known);
        assert_eq!(not_known.places(), ["a", "a-b", "b"].map(path));
        let line = ":000000 100644 0000 1111 A";
        let listed = ["a", "a/x", "ab", "b/c/d"].map(|name| format!("{line}\0{name}\0"));
        let changes = changes_in(listed.concat().as_bytes(), &before, &after);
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
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        let listed = b":100644 160000 1111 2222 T\0lib\0";
        let changes = changes_in(listed, &note, &note).unwrap();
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
            changes_in(b":100644 170000 1 2 T\0lib\0", &note, &note),
            None
        );
    }
}
