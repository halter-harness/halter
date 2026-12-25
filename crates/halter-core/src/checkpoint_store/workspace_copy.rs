//! Copies the workspace into the store group by group, so that nobody waits for all of it.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::ops::RangeInclusive;
use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::below_paths::{NewlyListed, list_group};
use crate::checkpoint_store::changed_files::{
    ToSnapshot, changed_note, hidden_as_listed, last_snapshot, objects_at_most,
    take_snapshot_of_changes,
};
use crate::checkpoint_store::fast_import::{Contents, NewSnapshot, OBJECTS_FOR_A_PACK, import};
use crate::checkpoint_store::file_ledger::FileLedger;
use crate::checkpoint_store::file_names::FileNames;
use crate::checkpoint_store::index_file::IndexFile;
use crate::checkpoint_store::large_folders::store_large_folders;
use crate::checkpoint_store::linked_files::LinkedFiles;
use crate::checkpoint_store::not_known::{NotKnown, lies_at_or_in};
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::snapshot::{
    SnapshotProgress, StoredSnapshot, failure, program_reference,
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

/// How long one group should take. A command waits for the store while a group is copied, and a
/// person does not notice this long. Shorter ones would spend much of their time on starting git.
const ONE_GROUP_TAKES: Duration = Duration::from_millis(60);

/// The fewest and the most files that are enough for one group, however fast the disk is.
const FILES_IN_A_GROUP: RangeInclusive<usize> = 400..=5_000;

/// How many bytes are enough for a group, for each file that would be.
const BYTES_A_FILE: u64 = 13 * 1024;

impl GroupSize {
    /// The size of the first group, when nobody knows yet how fast this machine is.
    pub const FIRST: GroupSize = GroupSize::of(1_000);

    const fn of(files: usize) -> GroupSize {
        GroupSize {
            files,
            bytes: files as u64 * BYTES_A_FILE,
        }
    }

    /// The size for the next group, when one of this size `took` so long.
    pub(crate) fn after(self, took: Duration) -> GroupSize {
        let files = self.files as u128 * ONE_GROUP_TAKES.as_micros() / took.as_micros().max(1);
        // One slow or fast group says little of the next.
        let files = files.clamp(self.files as u128 / 4, self.files as u128 * 2);
        let files = usize::try_from(files).unwrap_or(usize::MAX);
        let (fewest, most) = FILES_IN_A_GROUP.into_inner();
        GroupSize::of(files.clamp(fewest, most))
    }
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
    file_names: FileNames,
    linked_files: LinkedFiles,
}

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
            file_names: FileNames::new(store),
            linked_files: LinkedFiles::new(store),
        }
    }

    /// Makes the next groups as large as `enough`.
    pub(crate) fn go_on_with(&mut self, enough: GroupSize) {
        self.enough = enough;
    }

    /// Adds the next group of files. The first one starts at the workspace's top folder. Once the
    /// copy is whole, this does nothing.
    ///
    /// When the ignore rules outside the workspace have changed since the first group, the copy
    /// starts over with this one.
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
        // Rules that change while the group is listed are other ones to the next call.
        let rules = git.outside_rules();
        let mut last = last_snapshot(store, &reference, &mut reader)?;
        let mut note = last.as_ref().map(StoredSnapshot::note).transpose()?;
        if let Some(note_of_last) = &note
            && note_of_last.outside_rules.as_ref() != Some(&rules)
        {
            fs::remove_file(store.join(&reference)).map_err(|error| no_new_copy(&error))?;
            (last, note) = (None, None);
        }
        if note.as_ref().is_some_and(|note| note.not_known.is_empty()) {
            return Ok(CopiedGroup {
                is_whole: true,
                ..CopiedGroup::default()
            });
        }
        self.ledger.catch_up().map_err(|error| no_ledger(&error))?;
        self.linked_files
            .catch_up()
            .map_err(|error| no_ledger(&error))?;
        let group = self.next_group(git, note.as_ref(), &mut reader)?;
        if objects_at_most(&[].into(), &group.sorted.store) > OBJECTS_FOR_A_PACK {
            note_packing(store).map_err(|error| cannot_pack(&error))?;
        }
        let before = Before {
            reference: &reference,
            parent: last.as_ref().map(|last| last.id.as_str()),
            tree: last.as_ref().map_or(EMPTY_TREE, |last| last.tree.as_str()),
            note,
            rules,
        };
        let mut tree = StoredTree::new(&mut reader, before.tree);
        let stored = self.store(git, &before, &mut tree, &group, now);
        let (files, read) = match stored {
            Ok(stored) => stored,
            Err(failure) => {
                let gone = self.lost_contents(git.store_git(), &group.sorted)?;
                if gone.is_empty() {
                    return Err(failure);
                }
                self.ledger
                    .forget_contents_of(gone)
                    .map_err(|error| no_ledger(&error))?;
                self.store(git, &before, &mut tree, &group, now)?
            }
        };
        let is_whole = group.not_known.is_empty();
        if is_whole {
            self.file_names
                .drop_spare(git.workspace(), &self.ledger)
                .map_err(|error| no_ledger(&error))?;
        }
        Ok(CopiedGroup {
            files,
            read,
            is_whole,
        })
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
    /// how many of those were read.
    fn store(
        &mut self,
        git: &WorkspaceGit,
        before: &Before<'_>,
        tree: &mut StoredTree<'_, '_>,
        group: &Group,
        now: Timestamp,
    ) -> Result<(usize, usize), CheckpointFailure> {
        import(git.store_git(), |import| {
            let limit = self.coverage.limits.file_bytes;
            let files = &group.sorted.store;
            let stored = store_files(import, git, files, limit, Some(&self.ledger), &mut |_| ())?;
            let note = before.note.clone().unwrap_or_else(|| SnapshotNote {
                left_out: Vec::new(),
                unnamed: 0,
                not_known: NotKnown::default(),
                not_watched: 0,
                changed_unknown: NotKnown::default(),
                modes: FileModes::from_most(stored.modes.iter().map(|(_, mode)| *mode)),
                repository: None,
                outside_rules: Some(before.rules.clone()),
            });
            let left_out = [&group.sorted.left_out[..], &stored.left_out].concat();
            stored.add_linked(&mut self.linked_files, import, now)?;
            self.file_names
                .add_copied(git.workspace(), stored.seen, &left_out, now)?;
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
            let contents: Vec<Contents> = stored
                .read
                .iter()
                .map(|(at, _)| stored.files[*at].contents.clone())
                .collect();
            let ids = import.ids_of(&contents)?;
            let read = stored.read.iter().zip(ids);
            let read = read.map(|((at, look), id)| (stored.files[*at].path.clone(), *look, id));
            // This comes before the group counts. A Halter that is killed in between names contents
            // here that the store does not get, which the next one notices. The other way round,
            // names of the group's files would be missing for good.
            self.ledger.add(read.collect(), now)?;
            let removed = BTreeSet::new();
            let large_folders =
                store_large_folders(git.store_git(), import, tree, &removed, &stored.files)?;
            import.write(&NewSnapshot {
                reference: before.reference,
                parent: before.parent,
                tree: before.tree,
                removed: &removed,
                large_folders: &large_folders,
                files: &stored.files,
                message: &serde_json::to_string(&note)?,
                taken: now,
            })?;
            Ok((stored.files.len(), stored.read.len()))
        })
    }

    /// Those of the group's files for which the ledger names contents that the store does not have,
    /// or has damaged. A damaged object with a file of its own is removed, since git would not
    /// store the same contents again beside it.
    fn lost_contents(
        &self,
        store: &StoreGit,
        group: &Sorted,
    ) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        let mut reader = ObjectReader::start(store)?;
        let mut lost = Vec::new();
        for file in &group.store {
            let Some(id) = self.ledger.last_contents_of(&file.path) else {
                continue;
            };
            let mut found = reader.ask_for(&id);
            if found.is_err() {
                // Git may have ended for a reason of its own.
                reader = ObjectReader::start(store)?;
                found = reader.ask_for(&id);
            }
            if found.is_err() {
                reader = ObjectReader::start(store)?;
            }
            if !matches!(found, Ok(Some(_))) {
                remove_own_file(store, &id)?;
                lost.push(file.path.clone());
            }
        }
        Ok(lost)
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
/// Returns none when there is no copy yet. It also returns none when a change at one of `paths`
/// can change what is ignored in the whole workspace, or the rules outside it changed, and then
/// the copy starts anew.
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
    let mut reader = ObjectReader::start(git.store_git())?;
    let Some(copy) = last_snapshot(store, &reference, &mut reader)? else {
        return Ok(None);
    };
    let place = store.join(&reference);
    let taken = if has_todays_rules(&copy.note()?, git) {
        take_snapshot_of_changes(git, session, &copy.id, paths, coverage, now, progress)?
    } else {
        None
    };
    let cannot = |error: io::Error| failure(&format!("moving the copy on failed: {error}"));
    match &taken {
        Some(id) => set_reference(&place, id).map_err(cannot)?,
        None => fs::remove_file(&place).map_err(|error| no_new_copy(&error))?,
    }
    Ok(taken)
}

/// Whether the ignore rules outside the workspace are those that held when the copy with this
/// `note` began.
fn has_todays_rules(note: &SnapshotNote, git: &WorkspaceGit) -> bool {
    note.outside_rules == Some(git.outside_rules())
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
    /// What tells the ignore rules outside the workspace from others.
    rules: String,
}

fn no_new_copy(error: &io::Error) -> CheckpointFailure {
    failure(&format!("starting a new copy failed: {error}"))
}

fn no_ledger(error: &io::Error) -> CheckpointFailure {
    failure(&format!("keeping what files looked like failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_grows_or_shrinks_towards_the_time_it_should_take() {
        let after = |files, millis| {
            let next = GroupSize::of(files).after(Duration::from_millis(millis));
            assert_eq!(next.bytes, next.files as u64 * 13 * 1024);
            next.files
        };
        assert_eq!(after(1_000, 60), 1_000);
        assert_eq!(after(1_000, 100), 600);
        assert_eq!(after(1_000, 40), 1_500);
        // One group moves it only so far.
        assert_eq!(after(4_000, 8_000), 1_000);
        assert_eq!(after(1_000, 0), 2_000);
        assert_eq!(after(4_000, 1), 5_000);
        assert_eq!(after(600, 8_000), 400);
    }
}
