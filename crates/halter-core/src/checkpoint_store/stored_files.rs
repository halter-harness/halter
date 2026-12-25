//! Gives the workspace's files to git for one snapshot.

use std::io;

use jiff::Timestamp;

use crate::checkpoint_store::fast_import::{Contents, FastImport, StoredAs, StoredFile};
use crate::checkpoint_store::file_ledger::{FileLedger, FileLook};
use crate::checkpoint_store::linked_files::LinkedFiles;
use crate::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason};
use crate::checkpoint_store::sorting::ToStore;
use crate::checkpoint_store::workspace_files::{Found, Seen, WorkspaceFiles};
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::workspace_path::WorkspacePath;

/// What became of the files that were to be stored.
#[derive(Default)]
pub(crate) struct StoredFiles {
    pub(crate) files: Vec<StoredFile>,
    /// The permission bits of each that is no link.
    pub(crate) modes: Vec<(WorkspacePath, u32)>,
    pub(crate) left_out: Vec<LeftOut>,
    /// The files among them that were read, by their places in `files`, each with how it looked.
    pub(crate) read: Vec<(usize, FileLook)>,
    /// What the disk said of each that is no link.
    pub(crate) seen: Vec<(WorkspacePath, Seen)>,
}

/// After how many files somebody hears how far the storing is.
const TOLD_EVERY: usize = 100;

/// Stores what `files` hold now. One that has vanished since it was listed is passed over, and one
/// that looks as it does in the `ledger` is not read. `done` hears how many are done, now and then
/// and first before any is.
pub(crate) fn store_files(
    import: &mut FastImport,
    git: &WorkspaceGit,
    files: &[ToStore],
    limit: u64,
    ledger: Option<&FileLedger>,
    done: &mut dyn FnMut(usize),
) -> io::Result<StoredFiles> {
    let mut stored = StoredFiles::default();
    let workspace = WorkspaceFiles::open(git.workspace())?;
    for (at, ToStore { path, mode, .. }) in files.iter().enumerate() {
        if at % TOLD_EVERY == 0 {
            done(at);
        }
        let is_link = mode.is_none();
        if is_refused_name(path, is_link) {
            stored.leave_out(path, LeftOutReason::GitName);
            continue;
        }
        if !is_link && let Some((id, seen)) = ledger.and_then(|it| unchanged(it, &workspace, path))
        {
            stored.add_file(path, seen, Contents::Stored(id));
            continue;
        }
        let found = if is_link {
            workspace.read_link(path)
        } else {
            workspace.read_file(path, limit)
        };
        match found {
            Found::Gone => {}
            Found::LeftOut(reason) => stored.leave_out(path, reason),
            Found::Link(target) => stored.files.push(StoredFile {
                path: path.clone(),
                stored_as: StoredAs::Link,
                contents: import.store(&target)?,
            }),
            Found::File { bytes, seen } => {
                stored.read.push((stored.files.len(), seen.look));
                stored.add_file(path, seen, import.store(&bytes)?);
            }
        }
    }
    Ok(stored)
}

impl StoredFiles {
    /// Adds those that have or had other names to `linked`. They were read at `now` or later.
    pub(crate) fn add_linked(
        &self,
        linked: &mut LinkedFiles,
        import: &mut FastImport,
        now: Timestamp,
    ) -> io::Result<()> {
        let files = self.files.iter();
        let files = files.filter(|file| file.stored_as != StoredAs::Link);
        let with_other_names = files
            .zip(&self.seen)
            .filter(|(_, (path, seen))| linked.holds(path, seen));
        let (contents, seen): (Vec<Contents>, Vec<_>) = with_other_names
            .map(|(file, seen)| (file.contents.clone(), seen))
            .unzip();
        let ids = import.ids_of(&contents)?;
        let files = seen.into_iter().zip(ids);
        linked.add(
            files.map(|((path, seen), id)| (path.clone(), seen.look, id)),
            now,
        )
    }

    fn add_file(&mut self, path: &WorkspacePath, seen: Seen, contents: Contents) {
        // Git takes a file for a program when its owner may execute it.
        let is_program = seen.mode & 0o100 != 0;
        self.modes.push((path.clone(), seen.mode));
        self.seen.push((path.clone(), seen));
        self.files.push(StoredFile {
            path: path.clone(),
            stored_as: if is_program {
                StoredAs::Program
            } else {
                StoredAs::File
            },
            contents,
        });
    }

    fn leave_out(&mut self, path: &WorkspacePath, reason: LeftOutReason) {
        let path = path.clone();
        self.left_out.push(LeftOut { path, reason });
    }
}

/// The id of what the file at `path` holds and what the disk says of it, when the `ledger` knows
/// it as it looks now.
pub(crate) fn unchanged(
    ledger: &FileLedger,
    workspace: &WorkspaceFiles,
    path: &WorkspacePath,
) -> Option<(String, Seen)> {
    // Most of a first copy's files are not in it, and need no look for that.
    ledger.last_contents_of(path)?;
    let seen = workspace.look_at(path)?;
    Some((ledger.contents_of(path, &seen.look)?, seen))
}

/// Whether git takes no path with a name like this one's: its own folder's in any letter case,
/// or a link with a folder or itself in the place of its file about submodules.
fn is_refused_name(path: &WorkspacePath, is_link: bool) -> bool {
    path.parts().any(|part| {
        part.eq_ignore_ascii_case(".git") || (is_link && part.eq_ignore_ascii_case(".gitmodules"))
    })
}
