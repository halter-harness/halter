//! Knows the workspace's files that have another name somewhere. A change through a name outside the
//! workspace or in a folder of git's own is told of nowhere, so each snapshot looks at these.

use std::fs::Metadata;
use std::io;
use std::path::Path;

use jiff::Timestamp;

use crate::checkpoint_store::file_ledger::{FileLedger, FileLook, NO_CONTENTS};
use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::stored_tree::StoredTree;
use crate::checkpoint_store::workspace_files::Seen;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// The store's file with these files.
const LINKED_FILE: &str = "linked-files";

/// The files that had another name when they were last stored or at some time before, each with how
/// it looked and what it held. The caller holds the store's lock for every call.
pub(crate) struct LinkedFiles {
    files: FileLedger,
}

impl LinkedFiles {
    /// Those in the store in the folder `store`.
    pub(crate) fn new(store: &Path) -> LinkedFiles {
        LinkedFiles {
            files: FileLedger::in_file(store, LINKED_FILE),
        }
    }

    /// Reads what has been added since the last call.
    pub(crate) fn catch_up(&mut self) -> io::Result<()> {
        self.files.catch_up()
    }

    /// Whether the file at `path` is one of them, once it was `seen` there.
    pub(crate) fn holds(&self, path: &WorkspacePath, seen: &Seen) -> bool {
        seen.has_other_names || self.files.last_look_of(path).is_some()
    }

    /// Adds files that are about to be stored, each with its look and the id of its contents, as
    /// they were read at `now` or later.
    pub(crate) fn add(
        &mut self,
        files: impl IntoIterator<Item = (WorkspacePath, FileLook, String)>,
        now: Timestamp,
    ) -> io::Result<()> {
        // One that can have changed since it was read, with the same look, is looked at once more.
        let files = files.into_iter().map(|(path, look, id)| {
            let is_settled = look.is_settled(now);
            let id = if is_settled {
                id
            } else {
                NO_CONTENTS.to_owned()
            };
            (path, look, id)
        });
        self.files.add(files.collect(), Timestamp::MAX)
    }

    /// Those that may hold something else in the `workspace` than in the snapshot `stored`, except
    /// where that one does `not_known` what is there. It costs a look at each of the files on the
    /// disk.
    pub(crate) fn changed(
        &mut self,
        workspace: &Path,
        stored: &mut StoredTree<'_, '_>,
        not_known: &NotKnown,
    ) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        let cannot = |error| failure(&format!("reading the list of linked files failed: {error}"));
        self.files.catch_up().map_err(cannot)?;
        let mut changed = Vec::new();
        for (path, _) in self.files.looks() {
            // Whoever took the file away under this name was told of.
            let found = workspace.join(path.as_path()).symlink_metadata();
            let Some(found) = found.ok().filter(Metadata::is_file) else {
                continue;
            };
            let holds = self.files.contents_of(path, &FileLook::of(&found));
            let is_the_same = holds.is_some() && holds == stored.contents_at(path)?;
            if !is_the_same && !not_known.holds(path) {
                changed.push(path.clone());
            }
        }
        Ok(changed)
    }
}
