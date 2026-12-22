//! What a snapshot says about itself beside its files: what it leaves out, the permission bits
//! git does not keep, and where the user's own repository stood.

use std::collections::BTreeMap;
use std::iter;

use serde::{Deserialize, Serialize};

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
    /// The permission bits of the stored files.
    pub modes: FileModes,
    /// Where the user's repository stood, or none when the workspace lies in none.
    pub repository: Option<RepositoryState>,
}

impl SnapshotNote {
    /// Whether the snapshot may leave out a path it does not hold, so that the path being
    /// missing from it says nothing.
    pub fn may_leave_out(&self, path: &WorkspacePath) -> bool {
        let named = |path: &WorkspacePath| {
            let found = self.left_out.binary_search_by(|entry| entry.path.cmp(path));
            found.is_ok()
        };
        self.unnamed > 0
            || iter::successors(Some(path.clone()), WorkspacePath::folder).any(|path| named(&path))
    }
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
            modes,
            repository: None,
        };
        let json = serde_json::to_string(&note).unwrap();
        assert!(!json.contains('\n'));
        assert_eq!(serde_json::from_str::<SnapshotNote>(&json).unwrap(), note);
    }
}
