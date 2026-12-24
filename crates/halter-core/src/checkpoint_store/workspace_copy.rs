//! Copies the workspace into the store group by group, so that nobody waits for all of it.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::below_paths::{NewlyListed, list_group};
use crate::checkpoint_store::changed_files::{
    ToSnapshot, changed_note, hidden_as_listed, last_snapshot, objects_at_most,
    take_snapshot_of_changes,
};
use crate::checkpoint_store::fast_import::{Contents, NewSnapshot, OBJECTS_FOR_A_PACK, import};
use crate::checkpoint_store::file_ledger::{FileLedger, FileLook};
use crate::checkpoint_store::index_file::IndexFile;
use crate::checkpoint_store::not_known::{NotKnown, lies_at_or_in};
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::{
    SnapshotProgress, StoredSnapshot, failure, last_id, program_reference,
};
use crate::checkpoint_store::snapshot_note::{FileModes, SnapshotNote};
use crate::checkpoint_store::sorting::{Coverage, SnapshotLimits, Sorted, sort_paths};
use crate::checkpoint_store::store_folder::remove_leftovers;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::stored_files::store_files;
use crate::checkpoint_store::stored_tree::StoredTree;
use crate::checkpoint_store::tidying::{cannot_pack, note_packing, remove_half_packs};
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// The id of a folder with nothing in it, which git knows in every store.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// What is enough for one group. The files that lie in one folder are never split, so a group can
/// have more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupSize {
    /// How many files.
    pub files: usize,
    /// How many bytes in them.
    pub bytes: u64,
}

impl GroupSize {
    /// 5,000 files or 64 MiB. Commands wait for the store while a group is copied, so it takes a
    /// fraction of a second.
    pub const DEFAULT: GroupSize = GroupSize {
        files: 5_000,
        bytes: 64 * 1024 * 1024,
    };
}

/// What one more group brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CopiedGroup {
    /// How many files and links it holds.
    pub files: usize,
    /// How many of the files were read, since the store did not have them as they are.
    pub read: usize,
    /// Whether every folder of the workspace has been looked at.
    pub is_whole: bool,
}

/// The copy that one running program makes of the workspace.
///
/// It is a snapshot like a session's, whose note names the folders that nobody has looked at yet.
/// It starts with none of the workspace in each program, since any file can have changed while
/// none ran. What an earlier one stored is not read again while the file looks the same, also when
/// that one was killed.
pub struct WorkspaceCopy {
    program: String,
    coverage: Coverage,
    enough: GroupSize,
    ledger: FileLedger,
}

/// The files of a group that the store did not have, each with how it looked and the id of its
/// contents.
type ReadFiles = Vec<(WorkspacePath, FileLook, String)>;

impl WorkspaceCopy {
    /// The copy of the program `program` in the store in the folder `store`, made in groups that
    /// are `enough`.
    ///
    /// What is covered is decided as for [`take_snapshot`](super::snapshot::take_snapshot), except
    /// that there is no limit on the number of files or on their bytes together.
    pub fn new(store: &Path, program: &str, coverage: &Coverage, enough: GroupSize) -> Self {
        WorkspaceCopy {
            program: program.to_owned(),
            coverage: Coverage {
                limits: SnapshotLimits {
                    files: u64::MAX,
                    bytes: u64::MAX,
                    ..coverage.limits
                },
                hidden: coverage.hidden.clone(),
            },
            enough,
            ledger: FileLedger::new(store),
        }
    }

    /// Adds the next group of files. The first one starts at the workspace's top folder. Once the
    /// copy is whole, this does nothing.
    ///
    /// It does not see a change in a folder where the copy has been. Whoever knows of one takes a
    /// snapshot of it on top of the copy.
    ///
    /// The caller holds the store's lock. Killed or failed at any point, it leaves the copy as it
    /// was before the call.
    pub fn add_group(
        &mut self,
        git: &WorkspaceGit,
        now: Timestamp,
    ) -> Result<CopiedGroup, CheckpointFailure> {
        let store = git.store_git().store();
        let reference = program_reference(&self.program)?;
        remove_leftovers(store)?;
        remove_half_packs(store).map_err(|error| cannot_pack(&error))?;
        let mut reader = ObjectReader::start(git.store_git())?;
        let last = last_snapshot(store, &reference, &mut reader)?;
        let note = last.as_ref().map(StoredSnapshot::note).transpose()?;
        if note.as_ref().is_some_and(|note| note.not_known.is_empty()) {
            return Ok(CopiedGroup {
                is_whole: true,
                ..CopiedGroup::default()
            });
        }
        self.ledger.catch_up().map_err(|error| no_ledger(&error))?;
        let group = self.next_group(git, note.as_ref(), &mut reader)?;
        if objects_at_most(&[].into(), &group.sorted.store) > OBJECTS_FOR_A_PACK {
            note_packing(store).map_err(|error| cannot_pack(&error))?;
        }
        let before = Before {
            reference: &reference,
            parent: last.as_ref().map(|last| last.id.as_str()),
            tree: last.as_ref().map_or(EMPTY_TREE, |last| last.tree.as_str()),
            note,
        };
        let stored = self.store(git, &before, &group, now);
        let stored = match stored {
            Err(_) if self.names_lost_contents(git.store_git(), &group.sorted)? => {
                self.ledger
                    .forget_all()
                    .map_err(|error| no_ledger(&error))?;
                self.store(git, &before, &group, now)
            }
            stored => stored,
        };
        let (files, read) = stored?;
        let copied = CopiedGroup {
            files,
            read: read.len(),
            is_whole: group.not_known.is_empty(),
        };
        self.ledger
            .add(read, now)
            .map_err(|error| no_ledger(&error))?;
        Ok(copied)
    }

    /// Lists the next group and decides what is stored of it.
    fn next_group(
        &self,
        git: &WorkspaceGit,
        note: Option<&SnapshotNote>,
        reader: &mut ObjectReader<'_>,
    ) -> Result<Group, CheckpointFailure> {
        let mut nothing_stored = StoredTree::new(reader, EMPTY_TREE);
        let folders = note.map(|note| note.not_known.places().to_vec());
        let NewlyListed { listing, folders } =
            list_group(git, folders, &mut nothing_stored, self.enough)?;
        let mut hidden = self.coverage.hidden.clone();
        if git.ignores_letter_case() {
            // Each group names them, so they are always spelled in one way.
            for path in &mut hidden {
                let spelled = nothing_stored.spelled_as_stored(path, git.workspace())?;
                *path = spelled.last().unwrap_or(path).clone();
            }
            hidden = hidden_as_listed(git.workspace(), &hidden, &listing);
        }
        hidden.sort();
        let is_hidden = |path: &WorkspacePath| lies_at_or_in(path, &hidden).is_some();
        let not_known = folders.into_iter().filter(|path| !is_hidden(path));
        let not_known: Vec<_> = not_known.collect();
        // What was looked at early is known with the rest of its folder now.
        let known = note.map_or(&[][..], |note| note.not_known.known());
        let not_known = NotKnown::new(&not_known, known);
        let coverage = Coverage {
            limits: self.coverage.limits,
            hidden,
        };
        let sorted = sort_paths(git.workspace(), listing, &IndexFile::default(), &coverage)?;
        Ok(Group { sorted, not_known })
    }

    /// Stores the group on top of the copy as it was `before`. Returns how many files it holds, and
    /// those that were read.
    fn store(
        &self,
        git: &WorkspaceGit,
        before: &Before<'_>,
        group: &Group,
        now: Timestamp,
    ) -> Result<(usize, ReadFiles), CheckpointFailure> {
        import(git.store_git(), |import| {
            let limit = self.coverage.limits.file_bytes;
            let files = &group.sorted.store;
            let stored = store_files(import, git, files, limit, Some(&self.ledger), &mut |_| ())?;
            let note = before.note.clone().unwrap_or_else(|| SnapshotNote {
                left_out: Vec::new(),
                unnamed: 0,
                not_known: NotKnown::default(),
                modes: FileModes::from_most(stored.modes.iter().map(|(_, mode)| *mode)),
                repository: None,
            });
            let left_out = [&group.sorted.left_out[..], &stored.left_out].concat();
            // The hidden paths are named again by each group.
            let named: BTreeSet<_> = left_out.iter().map(|entry| entry.path.clone()).collect();
            let is_named_again = |path: &WorkspacePath| named.contains(path);
            let mut note = changed_note(
                note,
                is_named_again,
                left_out,
                &stored.modes,
                git.workspace(),
            );
            note.not_known.clone_from(&group.not_known);
            import.write(&NewSnapshot {
                reference: before.reference,
                parent: before.parent,
                tree: before.tree,
                removed: &[].into(),
                files: &stored.files,
                message: &serde_json::to_string(&note)?,
                taken: now,
            })?;
            let contents: Vec<Contents> = stored
                .read
                .iter()
                .map(|(at, _)| stored.files[*at].contents.clone())
                .collect();
            let ids = import.ids_of(&contents)?;
            let read = stored.read.iter().zip(ids);
            let read = read.map(|((at, look), id)| (stored.files[*at].path.clone(), *look, id));
            Ok((stored.files.len(), read.collect()))
        })
    }

    /// Whether the ledger names contents for one of the group's files that the store no longer has,
    /// or has damaged. A damaged object with a file of its own is removed, since git would not
    /// store the same contents again beside it.
    fn names_lost_contents(
        &self,
        store: &StoreGit,
        group: &Sorted,
    ) -> Result<bool, CheckpointFailure> {
        let mut reader = ObjectReader::start(store)?;
        let mut is_lost = false;
        for file in &group.store {
            let Some(id) = self.ledger.last_contents_of(&file.path) else {
                continue;
            };
            let mut found = reader.read(&id);
            if found.is_err() {
                // Git may have ended for a reason of its own, and it reads nothing after an error.
                reader = ObjectReader::start(store)?;
                found = reader.read(&id);
            }
            if found.is_err() {
                remove_own_file(store, &id)?;
                reader = ObjectReader::start(store)?;
            }
            is_lost |= !matches!(found, Ok(Some(_)));
        }
        Ok(is_lost)
    }
}

/// Removes the file that holds only the object `id`, if there is one.
fn remove_own_file(store: &StoreGit, id: &str) -> Result<(), CheckpointFailure> {
    let (folder, name) = id.split_at(2);
    let file = store.store().join("objects").join(folder).join(name);
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(failure(&format!(
            "removing a damaged object failed: {error}"
        ))),
        _ => Ok(()),
    }
}

/// Takes a snapshot for the session `session` that holds the copy of the running program
/// `program`, with what the workspace holds now at the `paths` it looks at, and makes it that copy.
/// Returns its id.
///
/// `progress` hears how far it is when many files changed.
///
/// Returns none when there is no copy yet. It also returns none when a change at one of `paths` can
/// change what is ignored in the whole workspace, and then the copy starts anew.
///
/// All else is as [`take_snapshot_of_changes`] says. Killed or failed at any point, it can be
/// called again with the same paths.
pub fn take_snapshot_on_copy(
    git: &WorkspaceGit,
    (session, program): (&str, &str),
    paths: &ToSnapshot,
    coverage: &Coverage,
    now: Timestamp,
    progress: &mut dyn FnMut(SnapshotProgress),
) -> Result<Option<String>, CheckpointFailure> {
    let reference = program_reference(program)?;
    let store = git.store_git().store();
    let Some(copy) = last_id(store, &reference)? else {
        return Ok(None);
    };
    let place = store.join(&reference);
    let cannot = |error: io::Error| failure(&format!("moving the copy on failed: {error}"));
    let taken = take_snapshot_of_changes(git, session, &copy, paths, coverage, now, progress)?;
    match &taken {
        Some(id) => set_reference(&place, id).map_err(cannot)?,
        None => fs::remove_file(&place).map_err(cannot)?,
    }
    Ok(taken)
}

/// Has the reference in the file `place` name `id`, as git does it.
fn set_reference(place: &Path, id: &str) -> io::Result<()> {
    // Git never takes a file with this ending for a reference, and one that is left is removed
    // before the next snapshot.
    let new = place.with_extension("lock");
    let mut file = File::create(&new)?;
    writeln!(file, "{id}")?;
    file.sync_all()?;
    fs::rename(&new, place)
}

/// The files to store in one more group.
struct Group {
    sorted: Sorted,
    /// The folders that are still to be looked at after it.
    not_known: NotKnown,
}

/// The copy before one more group.
struct Before<'a> {
    reference: &'a str,
    parent: Option<&'a str>,
    tree: &'a str,
    /// None before the first group.
    note: Option<SnapshotNote>,
}

fn no_ledger(error: &io::Error) -> CheckpointFailure {
    failure(&format!("keeping what files looked like failed: {error}"))
}
