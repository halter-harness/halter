//! What a snapshot says about itself beside its files: what it leaves out, the permission bits
//! git does not keep, and where the user's own repository stood.

use std::collections::BTreeMap;
use std::iter;

use serde::{Deserialize, Serialize};

use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::repository_state::RepositoryState;
use crate::workspace_path::WorkspacePath;

/// The note of one snapshot, kept as JSON in its commit's message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotNote {
    /// The paths the snapshot does not cover, sorted.
    pub left_out: Vec<LeftOut>,
    /// How many more there are than `left_out` names. Above zero, a path the snapshot does not
    /// hold may be one of them.
    pub unnamed: u64,
    /// Where nobody had looked yet. The snapshot tells nothing of it.
    #[serde(flatten)]
    pub not_known: NotKnown,
    /// How many of those files and folders the system can't watch. The others are copied later.
    #[serde(default, skip_serializing_if = "is_none_of_them")]
    pub not_watched: u64,
    /// Where something may have changed since the session's last snapshot before this one, in what
    /// that one did not know. Elsewhere, what a snapshot does not know is as a later one finds it.
    #[serde(default, skip_serializing_if = "NotKnown::is_empty")]
    pub changed_unknown: NotKnown,
    /// The permission bits of the stored files.
    pub modes: FileModes,
    /// Where the user's repository stood, or none when the workspace lies in none.
    pub repository: Option<RepositoryState>,
    /// What tells the ignore rules outside the workspace from others, in a snapshot on a program's
    /// copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_rules: Option<String>,
}

impl SnapshotNote {
    /// Whether the snapshot may leave out a path it does not hold, so that the path being
    /// missing from it says nothing.
    pub fn may_leave_out(&self, path: &WorkspacePath) -> bool {
        let reason = |path: &WorkspacePath| {
            let found = self.left_out.binary_search_by(|entry| entry.path.cmp(path));
            found.ok().map(|at| &self.left_out[at].reason)
        };
        self.unnamed > 0
            || self.not_known.holds(path)
            || reason(path).is_some()
            || iter::successors(path.folder(), WorkspacePath::folder)
                .any(|folder| reason(&folder).is_some_and(LeftOutReason::can_be_a_folders))
    }

    /// Whether the snapshot leaves `path` out by name, or a folder above it.
    pub(crate) fn names_above(&self, path: &WorkspacePath) -> bool {
        iter::successors(Some(path.clone()), WorkspacePath::folder).any(|path| {
            let found = self
                .left_out
                .binary_search_by(|entry| entry.path.cmp(&path));
            found.is_ok()
        })
    }

    /// Adds what a `later` snapshot leaves out in the places that this one did not know, and from
    /// then on counts as not known only what neither knew.
    pub(crate) fn learn(&mut self, later: SnapshotNote) {
        let is_new = |path: &WorkspacePath| self.not_known.holds(path);
        let new = later.left_out.into_iter().filter(|it| is_new(&it.path));
        let new: Vec<_> = new.collect();
        self.left_out.extend(new);
        self.left_out.sort();
        self.unnamed = self.unnamed.max(later.unnamed);
        self.not_known = self.not_known.and(&later.not_known);
    }

    /// Whether something could not be read that is `folder` or lies in it.
    pub(crate) fn names_unreadable_in(&self, folder: &WorkspacePath) -> bool {
        let unreadable = |entry: &LeftOut| entry.reason == LeftOutReason::Unreadable;
        let is_one = |entry: &LeftOut| unreadable(entry) && entry.path.is_in(folder);
        self.unnamed > 0 || self.left_out.iter().any(is_one)
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_none_of_them(not_watched: &u64) -> bool {
    *not_watched == 0
}

/// One path a snapshot does not cover.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LeftOut {
    /// The file or folder. Nothing below a folder is covered either.
    pub path: WorkspacePath,
    /// Why.
    #[serde(flatten)]
    pub reason: LeftOutReason,
}

/// Why a snapshot does not cover a path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum LeftOutReason {
    /// A folder the workspace's ignore rules name.
    IgnoredFolder,
    /// A file an ignore rule names, while the user's policy leaves all of those out.
    IgnoredFile,
    /// A file over the size limit.
    TooBig {
        /// Its size.
        bytes: u64,
        /// When its contents last changed, in nanoseconds since 1970. With the size it shows
        /// that the file changed.
        modified: i64,
    },
    /// A file or folder that cannot be read.
    Unreadable,
    /// A folder that is a git repository of its own.
    NestedRepository,
    /// A named pipe, a socket or a device where a stored file was. Git lists no others.
    Special,
    /// A path the session's rules hide from every command.
    Hidden,
    /// A file whose name git keeps for itself, such as one in a folder named `.GIT`.
    GitName,
    /// A file that would take the store past its limit on the whole workspace.
    StoreFull,
}

impl LeftOutReason {
    /// Whether it can be the reason for a folder, below which nothing is covered. Nothing is
    /// below a file.
    fn can_be_a_folders(&self) -> bool {
        match self {
            LeftOutReason::IgnoredFolder
            | LeftOutReason::Unreadable
            | LeftOutReason::NestedRepository
            | LeftOutReason::Hidden => true,
            LeftOutReason::IgnoredFile
            | LeftOutReason::TooBig { .. }
            | LeftOutReason::Special
            | LeftOutReason::GitName
            | LeftOutReason::StoreFull => false,
        }
    }
}

/// The permission bits of the files a store holds.
///
/// Git keeps only whether a file can be executed. The bits that most files share are held once,
/// and those of every other file beside its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileModes {
    usual: u32,
    others: BTreeMap<WorkspacePath, u32>,
}

/// The bits that let someone execute a file.
const EXECUTE: u32 = 0o111;

impl FileModes {
    /// The bits of no file, with `usual` for a file that cannot be executed.
    pub fn new(usual: u32) -> FileModes {
        FileModes {
            usual: usual & !EXECUTE,
            others: BTreeMap::new(),
        }
    }

    /// As [`FileModes::new`], with the usual bits those that most of `modes` have.
    pub(crate) fn from_most(modes: impl Iterator<Item = u32>) -> FileModes {
        let mut counts = BTreeMap::new();
        for mode in modes {
            *counts.entry(mode & !EXECUTE).or_insert(0_u64) += 1;
        }
        let most = counts.into_iter().max_by_key(|(_, count)| *count);
        FileModes::new(most.map_or(0o644, |(mode, _)| mode))
    }

    /// The bits of the stored file at `path`, which git holds as one that can be executed or
    /// as one that cannot.
    pub fn of(&self, path: &WorkspacePath, can_execute: bool) -> u32 {
        self.others
            .get(path)
            .copied()
            .unwrap_or_else(|| self.usual_for(can_execute))
    }

    /// Keeps the bits of a file that is about to be stored.
    pub(crate) fn keep(&mut self, path: &WorkspacePath, mode: u32) {
        // Git takes a file for one that can be executed when its owner may.
        if mode == self.usual_for(mode & 0o100 != 0) {
            self.others.remove(path);
        } else {
            self.others.insert(path.clone(), mode);
        }
    }

    /// Forgets the bits of a file that is no longer stored.
    pub(crate) fn forget(&mut self, path: &WorkspacePath) {
        self.others.remove(path);
    }

    /// Forgets the bits of every file whose path `is_gone` picks.
    pub(crate) fn forget_all(&mut self, is_gone: impl Fn(&WorkspacePath) -> bool) {
        self.others.retain(|path, _| !is_gone(path));
    }

    /// Everyone who may read a file that can be executed may execute it.
    fn usual_for(&self, can_execute: bool) -> u32 {
        if can_execute {
            self.usual | (self.usual & 0o444) >> 2
        } else {
            self.usual
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> WorkspacePath {
        WorkspacePath::new(text).unwrap()
    }

    #[test]
    fn the_usual_bits_are_those_most_files_have() {
        let modes = [0o644, 0o600, 0o700, 0o600].into_iter();
        let private = FileModes::from_most(modes);
        assert_eq!(private, FileModes::new(0o600));
        // One that can be executed can be by those who may read it.
        assert_eq!(private.of(&path("run"), true), 0o700);
        assert_eq!(FileModes::from_most([].into_iter()), FileModes::new(0o644));
    }

    #[test]
    fn a_file_with_bits_of_its_own_keeps_them_until_it_goes_or_changes() {
        let mut modes = FileModes::new(0o664);
        assert_eq!(modes.of(&path("a"), false), 0o664);
        assert_eq!(modes.of(&path("a"), true), 0o775);
        modes.keep(&path("key"), 0o600);
        modes.keep(&path("run"), 0o700);
        assert_eq!(modes.of(&path("key"), false), 0o600);
        assert_eq!(modes.of(&path("run"), true), 0o700);
        modes.keep(&path("key"), 0o664);
        modes.keep(&path("run"), 0o775);
        assert_eq!(modes, FileModes::new(0o664));
        modes.keep(&path("key"), 0o600);
        modes.forget(&path("key"));
        assert_eq!(modes, FileModes::new(0o664));
    }

    #[test]
    fn only_a_folder_that_is_left_out_leaves_out_what_is_below_it() {
        let left_out = |path: &str, reason| LeftOut {
            path: WorkspacePath::new(path).unwrap(),
            reason,
        };
        let big = LeftOutReason::TooBig {
            bytes: 1,
            modified: 0,
        };
        let note = SnapshotNote {
            left_out: vec![
                left_out("build", LeftOutReason::IgnoredFolder),
                left_out("data", big),
            ],
            unnamed: 0,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        let leaves_out = |text: &str| note.may_leave_out(&path(text));
        assert!(leaves_out("build") && leaves_out("build/deep/x"));
        assert!(leaves_out("data") && !leaves_out("data/a.txt"));
        assert!(!leaves_out("other"));
        // Any path may be one of those that the list has no room for.
        let unnamed = 1;
        assert!(SnapshotNote { unnamed, ..note }.may_leave_out(&path("other")));
    }

    #[test]
    fn only_a_folder_with_something_unreadable_in_it_is_named_as_such() {
        let left_out = |text: &str, reason| LeftOut {
            path: path(text),
            reason,
        };
        let note = SnapshotNote {
            left_out: vec![
                left_out("closed/deep", LeftOutReason::Unreadable),
                left_out("open/build", LeftOutReason::IgnoredFolder),
            ],
            unnamed: 0,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        assert!(note.names_unreadable_in(&path("closed")));
        assert!(!note.names_unreadable_in(&path("open")));
        // Any path may be one of those that the list has no room for.
        let unnamed = 1;
        assert!(SnapshotNote { unnamed, ..note }.names_unreadable_in(&path("open")));
    }

    #[test]
    fn a_note_reads_back_from_its_json() {
        let mut modes = FileModes::new(0o644);
        modes.keep(&WorkspacePath::new(b"k\xff".to_vec()).unwrap(), 0o600);
        let note = SnapshotNote {
            left_out: vec![
                LeftOut {
                    path: path("build"),
                    reason: LeftOutReason::IgnoredFolder,
                },
                LeftOut {
                    path: path("data.bin"),
                    reason: LeftOutReason::TooBig {
                        bytes: 12_582_912,
                        modified: 1_700_000_000_000_000_000,
                    },
                },
            ],
            unnamed: 0,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes,
            repository: None,
            outside_rules: None,
        };
        let json = serde_json::to_string(&note).unwrap();
        assert!(!json.contains('\n'));
        assert_eq!(serde_json::from_str::<SnapshotNote>(&json).unwrap(), note);
    }
}
