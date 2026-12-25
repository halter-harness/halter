//! Takes a snapshot by storing only what is at a few paths, on top of an earlier snapshot.

use std::collections::BTreeSet;
use std::fs;
use std::iter::successors;
use std::path::Path;

use jiff::Timestamp;
use nix::unistd::{AccessFlags, access};
use serde::{Deserialize, Serialize};

use crate::checkpoint_store::below_paths::{BelowPaths, lies_in, list_below, outside_gits_own};
use crate::checkpoint_store::fast_import::{NewSnapshot, OBJECTS_FOR_A_PACK, import};
use crate::checkpoint_store::file_ledger::FileLook;
use crate::checkpoint_store::file_names::{Beside, FileNames};
use crate::checkpoint_store::index_file::IndexFile;
use crate::checkpoint_store::index_update::next_batch;
use crate::checkpoint_store::large_folders::store_large_folders;
use crate::checkpoint_store::letter_case::same_file;
use crate::checkpoint_store::linked_files::LinkedFiles;
use crate::checkpoint_store::listing::Listing;
use crate::checkpoint_store::names_alike::loose_spelling;
use crate::checkpoint_store::not_known::{NotKnown, lies_at_or_in};
use crate::checkpoint_store::object_reader::ObjectReader;
use crate::checkpoint_store::repository_state::repository_state;
use crate::checkpoint_store::snapshot::{
    REUSED_FOR, SnapshotProgress, StoredSnapshot, failure, last_id, name_left_out,
    session_reference,
};
use crate::checkpoint_store::snapshot_note::{LeftOut, LeftOutReason, SnapshotNote};
use crate::checkpoint_store::sorting::{Coverage, SnapshotLimits, Sorted, ToStore, sort_paths};
use crate::checkpoint_store::store_folder::{PROGRAM_REFERENCES, remove_leftovers};
use crate::checkpoint_store::store_git::output_of;
use crate::checkpoint_store::stored_files::store_files;
use crate::checkpoint_store::stored_tree::StoredTree;
use crate::checkpoint_store::tidying::{cannot_pack, note_packing, remove_half_packs};
use crate::checkpoint_store::user_repository::repository_top;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// What a snapshot of changes looks at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToSnapshot {
    /// Where something may have changed. Each stands for all below it too.
    pub changed: Vec<WorkspacePath>,
    /// Folders whose own permissions may have changed. What is in one is looked at only when it
    /// could not be read before or cannot be now.
    pub permissions: Vec<WorkspacePath>,
    /// Files that the snapshot tells of even where nobody has looked yet, such as one that is
    /// about to be edited. One that is not there is known to be missing. A folder is passed over.
    pub wanted: Vec<WorkspacePath>,
    /// Folders in which a change is never told of. The snapshot does not know them, except for the
    /// files that were wanted in one, which are looked at each time.
    pub never_told: Vec<WorkspacePath>,
    /// Where something may have changed since the session's own last snapshot. None when that
    /// cannot be told, as when it is from another run of Halter. It decides only what the snapshot
    /// says of places that its last one did not know.
    pub since_last: Option<Vec<WorkspacePath>>,
    /// Whether anything else can have changed too. Then only a snapshot of the whole workspace will
    /// do.
    pub lost_track: bool,
}

/// Takes a snapshot for the session `session` that holds what `base` holds, except at the changed
/// and the wanted paths and below them, where it holds what the workspace holds now. Returns its
/// id. Returns none when only a snapshot of the whole workspace will do: the caller lost track of
/// what changed, no reference in the store leads to the snapshot `base` any more, or a change at one
/// of the paths can change what is ignored in the whole workspace.
///
/// A folder that `base` does not know stays not known, except for the wanted files in it. Later
/// snapshots on this one go on to know those, and look at them again when they or a folder above
/// them changed.
///
/// Its note also tells where something may have changed since the session's last snapshot in what
/// that one did not know.
///
/// It costs time for what is at the paths and not for the rest of the workspace, which it does not
/// look at. So a change at a path that is not among them is missed. Only the other names of a file
/// that is or was at one of them are looked at too, as far as a copy or an earlier call came by
/// them. So is each file that had another name when it was last stored, since a change through one
/// outside the workspace, or in a folder of git's own, is told of nowhere. Of a file that gets its
/// first such name later, a change through that name is missed. A name in a folder that is left out counts from when its file is known under another one.
/// An ignore file among them stands for the folder it lies in. `base` has to be taken with
/// the same limits, and while the same rules outside the workspace held.
///
/// What is covered and what is left out is decided as for
/// [`take_snapshot`](super::snapshot::take_snapshot) in an empty store, except that there is no
/// limit on the number of files or on their bytes together. The session's last snapshot is
/// returned again on the same terms.
///
/// When many files changed, `progress` hears how far the snapshot is, the first time before any
/// file is stored.
///
/// The caller holds the store's lock. Killed or failed at any point, it leaves the earlier
/// snapshots whole and the session with its last one, and can be called again with the same
/// paths.
pub fn take_snapshot_of_changes(
    git: &WorkspaceGit,
    session: &str,
    base: &str,
    paths: &ToSnapshot,
    coverage: &Coverage,
    now: Timestamp,
    progress: &mut dyn FnMut(SnapshotProgress),
) -> Result<Option<String>, CheckpointFailure> {
    if paths.lost_track {
        return Ok(None);
    }
    let reference = session_reference(session)?;
    let store = git.store_git().store();
    remove_leftovers(store)?;
    remove_half_packs(store).map_err(|error| cannot_pack(&error))?;
    let mut reader = ObjectReader::start(git.store_git())?;
    let last = last_snapshot(store, &reference, &mut reader)?;
    let Some(base) = whole_base(git, base, last.as_ref(), &mut reader)? else {
        return Ok(None);
    };
    let mut note = base.note()?;
    let never_told = leave_unwatched(git, &paths.never_told, &mut note);
    let mut stored = StoredTree::new(&mut reader, &base.tree);
    let (mut file_names, mut linked_files) = (FileNames::new(store), LinkedFiles::new(store));
    let Told {
        changed: told,
        linked,
        changed_unknown,
    } = all_told(
        git,
        paths,
        &never_told,
        &note,
        last.as_ref(),
        (&mut file_names, &mut linked_files),
        &mut stored,
    )?;
    let Some(paths_changed) = all_that_changes(git, told.iter(), &paths.permissions, &note) else {
        return Ok(None);
    };
    let hidden = &coverage.hidden;
    let mut to_add = files_at(git, &paths.wanted, &mut stored)?;
    let ToLookAt {
        mut paths,
        noted_as,
    } = paths_to_look_at(git, &paths_changed, &note, hidden, &mut stored)?;
    let known = note.not_known.known();
    let not_known = NotKnown::new(note.not_known.places(), known.iter().chain(&to_add));
    // A change of a folder that is not known can be one of a known path in it.
    let changed = paths.iter().filter_map(|path| outside_gits_own(git, path));
    let changed: BTreeSet<_> = changed.chain(never_told.iter().cloned()).collect();
    to_add.extend(known.iter().filter(|path| lies_in(path, &changed)).cloned());
    paths.retain(|path| {
        let folder = path.folder();
        !not_known.holds(path) || !folder.is_some_and(|folder| not_known.holds(&folder))
    });
    paths.extend(to_add);
    let BelowPaths {
        roots,
        listing,
        not_known,
    } = list_below(git, &paths, &not_known, &mut stored)?;
    let sorted = sort_listed(git, listing, coverage)?;
    if objects_at_most(&roots, &sorted.store) > OBJECTS_FOR_A_PACK {
        note_packing(store).map_err(|error| cannot_pack(&error))?;
    }
    let (files, limit) = (sorted.store.len(), coverage.limits.file_bytes);
    let is_long = next_batch(&sorted.store) < files;
    let mut report = |stored| {
        if is_long {
            progress(SnapshotProgress { stored, files });
        }
    };
    import(git.store_git(), |import| {
        let new = store_files(import, git, &sorted.store, limit, None, &mut report)?;
        new.add_linked(&mut linked_files, import, now)?;
        let left_out = [sorted.left_out, new.left_out].concat();
        file_names.add(git.workspace(), linked, new.seen, &left_out)?;
        let is_looked_at = |path: &WorkspacePath| {
            roots.contains(path) || lies_in(path, &roots) || noted_as.contains(path)
        };
        let mut note = changed_note(note, is_looked_at, left_out, &new.modes, git.workspace());
        note.not_known = not_known;
        note.changed_unknown = changed_unknown;
        let message = serde_json::to_string(&note)?;
        let large_folders =
            store_large_folders(git.store_git(), import, &mut stored, &roots, &new.files)?;
        let written = import.write(&NewSnapshot {
            reference: &reference,
            parent: last.as_ref().map(|last| last.id.as_str()),
            tree: &base.tree,
            removed: &roots,
            large_folders: &large_folders,
            files: &new.files,
            free_name: &stored.free_name(&new.files)?,
            message: &message,
            taken: now,
        })?;
        if let Some(last) = last
            && last.tree == written.tree
            && last.message == message
            // Such a snapshot tells of the time before it, so it cannot also stand for later.
            && note.changed_unknown.is_empty()
            && now.duration_since(last.taken) < REUSED_FOR
        {
            import.go_back(&reference, &last.id)?;
            return Ok(Some(last.id));
        }
        Ok(Some(written.id))
    })
}

/// Adds to what a snapshot with this `note` does not know those of the paths `never_told` at which it
/// could hold something, and returns them.
fn leave_unwatched(
    git: &WorkspaceGit,
    never_told: &[WorkspacePath],
    note: &mut SnapshotNote,
) -> Vec<WorkspacePath> {
    let never_told = could_be_held(git, never_told, note);
    let places = note.not_known.places().iter().chain(&never_told);
    note.not_known = NotKnown::new(places, note.not_known.known());
    note.not_watched = NotKnown::new(&never_told, &[]).places().len() as u64;
    never_told
}

/// Those of the paths `never_told` at which a snapshot with this `note` could hold something. What
/// it leaves out and what is git's own is in none.
fn could_be_held(
    git: &WorkspaceGit,
    never_told: &[WorkspacePath],
    note: &SnapshotNote,
) -> Vec<WorkspacePath> {
    let could_be = |path: &&WorkspacePath| {
        outside_gits_own(git, path).as_ref() == Some(*path) && !note.names_above(path)
    };
    never_told.iter().filter(could_be).cloned().collect()
}

/// What there is to know of the changes before a snapshot looks at them.
struct Told {
    /// The changed paths, those among them that nobody told of too.
    changed: Vec<WorkspacePath>,
    /// The changed files with other names, for [`FileNames::add`].
    linked: Vec<(WorkspacePath, FileLook)>,
    /// Where something may have changed since the session's last snapshot in what that one did not
    /// know.
    changed_unknown: NotKnown,
}

/// Adds to the changes in `paths` those that show only under another name of a file. The snapshot
/// goes on from one with this `note` that is `stored`, and `last` is the session's last one.
fn all_told(
    git: &WorkspaceGit,
    paths: &ToSnapshot,
    never_told: &[WorkspacePath],
    note: &SnapshotNote,
    last: Option<&StoredSnapshot>,
    (file_names, linked_files): (&mut FileNames, &mut LinkedFiles),
    stored: &mut StoredTree<'_, '_>,
) -> Result<Told, CheckpointFailure> {
    // One whose note cannot be read can be compared with no other, so nothing is told of it.
    let last_note = last.and_then(|last| last.note().ok());
    let not_known_last = last_note.map_or_default(|last| last.not_known);
    let elsewhere = linked_files.changed(git.workspace(), stored, &note.not_known)?;
    // Another session's snapshot can have taken in some of what this session has not seen yet.
    let since = paths.since_last.iter().flatten();
    let since = since.filter(|_| !not_known_last.is_empty());
    let with_names = paths.changed.iter().chain(&elsewhere).chain(since);
    let with_names: Vec<_> = with_names.cloned().collect();
    let Beside { others, linked } = file_names
        .beside(git, &with_names, &note.not_known)
        .map_err(|error| failure(&format!("keeping the names of files failed: {error}")))?;
    let since_last = paths.since_last.as_ref().map(|since| {
        let untold = others.iter().chain(&elsewhere);
        since.iter().chain(untold).chain(never_told)
    });
    let changed_unknown = changed_unknown(git, not_known_last, since_last, stored)?;
    let changed = paths.changed.iter().chain(&elsewhere).chain(&others);
    Ok(Told {
        changed: changed.cloned().collect(),
        linked,
        changed_unknown,
    })
}

/// How many places a note names as changed before anyone knew them. Of more it names the folders
/// that were not known instead.
const NAMED_CHANGED: usize = 1_000;

/// Where something may have changed since the session's last snapshot, in what that one did not
/// know, which is `not_known`. `changed` are the changes since then, or none when nobody can tell
/// them.
fn changed_unknown<'a>(
    git: &WorkspaceGit,
    not_known: NotKnown,
    changed: Option<impl Iterator<Item = &'a WorkspacePath>>,
    stored: &mut StoredTree<'_, '_>,
) -> Result<NotKnown, CheckpointFailure> {
    let Some(changed) = changed.filter(|_| !not_known.is_empty()) else {
        return Ok(not_known);
    };
    let mut told = BTreeSet::new();
    for path in changed {
        if git.ignores_letter_case() {
            told.extend(stored.spelled_as_stored(path, git.workspace())?);
        } else {
            told.insert(path.clone());
        }
    }
    // A change of a folder can be one of all that is in it.
    let places = not_known
        .places()
        .iter()
        .filter(|place| lies_in(place, &told));
    let inside = told.iter().filter(|path| not_known.holds(path));
    let found = NotKnown::new(places.chain(inside), not_known.known());
    if found.places().len() <= NAMED_CHANGED {
        return Ok(found);
    }
    let place_of = |path| lies_at_or_in(path, not_known.places());
    let places: BTreeSet<_> = found.places().iter().filter_map(place_of).collect();
    Ok(NotKnown::new(places, not_known.known()))
}

/// Decides what is stored of the files that a look at a part of the workspace listed.
fn sort_listed(
    git: &WorkspaceGit,
    listing: Listing,
    coverage: &Coverage,
) -> Result<Sorted, CheckpointFailure> {
    let hidden = &coverage.hidden;
    let everything = Coverage {
        // The whole workspace is never counted here, so these two limits cannot be held to.
        limits: SnapshotLimits {
            files: u64::MAX,
            bytes: u64::MAX,
            ..coverage.limits
        },
        hidden: if git.ignores_letter_case() {
            hidden_as_listed(git.workspace(), hidden, &listing)
        } else {
            hidden.clone()
        },
    };
    let nothing_stored = IndexFile::default();
    sort_paths(git.workspace(), listing, &nothing_stored, &everything)
}

/// The session's last snapshot, or none when it has none. A reference to one that the store lost is
/// taken away, since git moves no reference on from it.
pub(crate) fn last_snapshot(
    store: &Path,
    reference: &str,
    reader: &mut ObjectReader<'_>,
) -> Result<Option<StoredSnapshot>, CheckpointFailure> {
    let Some(id) = last_id(store, reference)? else {
        return Ok(None);
    };
    let last = reader.read_snapshot(&id)?;
    if last.is_none() {
        fs::remove_file(store.join(reference)).map_err(|error| {
            failure(&format!(
                "forgetting a snapshot that is gone failed: {error}"
            ))
        })?;
    }
    Ok(last)
}

/// The snapshot `base`, or none when the store may have lost a part of it. `last` is the session's
/// last one, which is whole.
fn whole_base(
    git: &WorkspaceGit,
    base: &str,
    last: Option<&StoredSnapshot>,
    reader: &mut ObjectReader<'_>,
) -> Result<Option<StoredSnapshot>, CheckpointFailure> {
    let is_last = last.is_some_and(|last| last.id == base);
    let base = reader.read_snapshot(base)?;
    Ok(base.filter(|base| is_last || is_held(git, &base.id)))
}

/// Whether a reference leads to the snapshot `id`. Of any other the tidying may have removed a part,
/// also when the snapshot itself can still be read. False when git cannot tell, and then a snapshot
/// of the whole workspace is right too.
fn is_held(git: &WorkspaceGit, id: &str) -> bool {
    // Git goes through the notes of all snapshots, which takes long when they name many folders.
    if is_a_copy(git.store_git().store(), id) {
        return true;
    }
    let listed = git.store_git().command().map(|mut command| {
        command.args(["for-each-ref", "--count=1", "--contains", id]);
        command
    });
    output_of("looking for a snapshot's session", listed).is_ok_and(|listed| !listed.is_empty())
}

/// Whether the snapshot `id` is the copy of a running program.
fn is_a_copy(store: &Path, id: &str) -> bool {
    let copies = fs::read_dir(store.join(PROGRAM_REFERENCES));
    copies.into_iter().flatten().flatten().any(|copy| {
        let name = fs::read_to_string(copy.path());
        name.is_ok_and(|name| name.trim_end() == id)
    })
}

/// The paths at and below which the changes can change what a snapshot holds: those that were `told`
/// and the folders among `permissions` that opened or closed since the one with this `note`. A
/// folder of git's own always counts as one, since no note names it. None when that is the whole
/// workspace.
fn all_that_changes<'a>(
    git: &WorkspaceGit,
    told: impl Iterator<Item = &'a WorkspacePath>,
    permissions: &'a [WorkspacePath],
    note: &SnapshotNote,
) -> Option<BTreeSet<WorkspacePath>> {
    // The disk can know a folder that was not readable by other letters now.
    let ignores_letter_case = git.ignores_letter_case();
    let left_out = note.left_out.iter().filter(|_| ignores_letter_case);
    let left_out = left_out.flat_map(|entry| with_those_above(&entry.path));
    let left_out: BTreeSet<Vec<u8>> = left_out.collect();
    let is_left_out_like =
        |folder: &WorkspacePath| left_out.contains(&loose_spelling(folder.as_bytes()));
    let opened_or_closed = permissions.iter().filter(|folder| {
        let place = git.workspace().join(folder.as_path());
        let is_open = access(&place, AccessFlags::R_OK | AccessFlags::X_OK).is_ok();
        let is_gits_own = outside_gits_own(git, folder).as_ref() != Some(*folder);
        !is_open || is_gits_own || note.names_unreadable_in(folder) || is_left_out_like(folder)
    });
    let paths = told.chain(opened_or_closed);
    paths.map(|path| what_it_changes(git, path, note)).collect()
}

/// The path at and below which a change at `path` can change what a snapshot holds: the folder of
/// an ignore file, and any other path itself. None when that is the whole workspace.
fn what_it_changes(
    git: &WorkspaceGit,
    path: &WorkspacePath,
    note: &SnapshotNote,
) -> Option<WorkspacePath> {
    /// The files that say which ignore rules hold in the workspace, and the folders on the way.
    const TOP_RULES: [&str; 4] = [".git", ".git/info", ".git/info/exclude", ".git/commondir"];
    let is = |name: &[u8], other: &str| {
        name == other.as_bytes()
            || (git.ignores_letter_case() && name.eq_ignore_ascii_case(other.as_bytes()))
    };
    // A sandbox makes a file in the place of a `.git` that is not there and takes it away again,
    // which changes no rule.
    let has_other_rules = || note.outside_rules != Some(git.outside_rules());
    if TOP_RULES.iter().any(|rules| is(path.as_bytes(), rules)) && has_other_rules() {
        return None;
    }
    if is(path.as_bytes(), ".git/HEAD") && !is_as_much_a_repository(git.workspace(), note) {
        return None;
    }
    if is(path.name().as_encoded_bytes(), ".gitignore") {
        return path.folder();
    }
    Some(path.clone())
}

/// Whether the workspace is the top of a repository and was so at the snapshot with this `note`.
/// False also when that is not known, since the note can be about a repository further up.
fn is_as_much_a_repository(workspace: &Path, note: &SnapshotNote) -> bool {
    let is_one_above = workspace.parent().and_then(repository_top).is_some();
    note.repository.is_some() && !is_one_above && repository_top(workspace).is_some()
}

/// Those of `paths` that are no folder now, each spelled as the store spells it.
fn files_at(
    git: &WorkspaceGit,
    paths: &[WorkspacePath],
    stored: &mut StoredTree<'_, '_>,
) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
    let mut files = Vec::new();
    for path in paths {
        let found = git.workspace().join(path.as_path()).symlink_metadata();
        if found.is_ok_and(|found| found.is_dir()) {
            continue;
        }
        if git.ignores_letter_case() {
            files.extend(stored.spelled_as_stored(path, git.workspace())?);
        } else {
            files.push(path.clone());
        }
    }
    Ok(files)
}

/// The paths a snapshot has to look at.
#[derive(Default)]
struct ToLookAt {
    /// Each spelled as the store spells it.
    paths: BTreeSet<WorkspacePath>,
    /// The spellings of some of them in the earlier snapshot's note, when the disk ignores letter
    /// case.
    noted_as: BTreeSet<WorkspacePath>,
}

/// The paths that `changed` and those whose cover can have changed without a change of theirs.
fn paths_to_look_at(
    git: &WorkspaceGit,
    changed: &BTreeSet<WorkspacePath>,
    note: &SnapshotNote,
    hidden: &[WorkspacePath],
    stored: &mut StoredTree<'_, '_>,
) -> Result<ToLookAt, CheckpointFailure> {
    // Another session can hide other paths than this one.
    let was_hidden = note.left_out.iter();
    let was_hidden = was_hidden.filter(|entry| entry.reason == LeftOutReason::Hidden);
    let was_hidden = was_hidden.map(|entry| &entry.path);
    let paths = changed.iter().chain(hidden).chain(was_hidden.clone());
    if !git.ignores_letter_case() {
        return Ok(ToLookAt {
            paths: paths.cloned().collect(),
            noted_as: BTreeSet::new(),
        });
    }
    let noted_as: BTreeSet<_> = was_hidden
        .chain(left_out_like(note, changed))
        .cloned()
        .collect();
    let mut spelled = BTreeSet::new();
    for path in paths.chain(&noted_as) {
        spelled.extend(stored.spelled_as_stored(path, git.workspace())?);
    }
    Ok(ToLookAt {
        paths: spelled,
        noted_as,
    })
}

/// The loose spellings of `path` and of the folders above it.
fn with_those_above(path: &WorkspacePath) -> Vec<Vec<u8>> {
    successors(Some(path.clone()), WorkspacePath::folder)
        .map(|path| loose_spelling(path.as_bytes()))
        .collect()
}

/// The paths left out of an earlier snapshot that may lie at, above or below one of the `changed`
/// on a disk that ignores letter case. The disk cannot tell it of one that is gone.
fn left_out_like<'a>(
    note: &'a SnapshotNote,
    changed: &BTreeSet<WorkspacePath>,
) -> impl Iterator<Item = &'a WorkspacePath> {
    let loose = |path: &WorkspacePath| loose_spelling(path.as_bytes());
    let told: BTreeSet<Vec<u8>> = changed.iter().map(loose).collect();
    let above: BTreeSet<Vec<u8>> = changed.iter().flat_map(with_those_above).collect();
    let paths = note.left_out.iter().map(|entry| &entry.path);
    paths.filter(move |path| {
        above.contains(&loose(path)) || with_those_above(path).iter().any(|it| told.contains(it))
    })
}

/// The `hidden` paths, each under every name that it has in `listing`, which can be another one on
/// a disk that ignores letter case.
pub(crate) fn hidden_as_listed(
    workspace: &Path,
    hidden: &[WorkspacePath],
    listing: &Listing,
) -> Vec<WorkspacePath> {
    let mut left: Vec<_> = hidden
        .iter()
        .map(|path| (loose_spelling(path.as_bytes()), path, false))
        .collect();
    let place = |path: &WorkspacePath| workspace.join(path.as_path());
    let mut looked_at = BTreeSet::new();
    let mut found = Vec::new();
    let listed = [
        &listing.changed,
        &listing.ignored_files,
        &listing.ignored_folders,
        &listing.nested,
        &listing.unreadable,
    ];
    for path in listed.into_iter().flatten() {
        for path in successors(Some(path.clone()), WorkspacePath::folder) {
            // Those above a known path are known too.
            if !looked_at.insert(path.clone()) {
                break;
            }
            let loose = loose_spelling(path.as_bytes());
            for (spelling, hidden, is_listed) in &mut left {
                if *spelling == loose && same_file(&place(&path), &place(hidden)) == Some(true) {
                    *is_listed = true;
                    found.push(path.clone());
                }
            }
        }
    }
    let unlisted = left.into_iter().filter(|(_, _, is_listed)| !is_listed);
    found.extend(unlisted.map(|(_, path, _)| path.clone()));
    found
}

/// The most objects git gets for a snapshot: each file, each folder with a change below it, and the
/// snapshot itself.
pub(crate) fn objects_at_most(roots: &BTreeSet<WorkspacePath>, files: &[ToStore]) -> usize {
    let mut folders = BTreeSet::new();
    for path in files.iter().map(|file| &file.path).chain(roots) {
        let above = successors(path.folder(), WorkspacePath::folder);
        // Those above a known folder are known too.
        for folder in above {
            if !folders.insert(folder) {
                break;
            }
        }
    }
    let top_and_snapshot = 2;
    files.len() + folders.len() + top_and_snapshot
}

/// The note of an earlier snapshot, brought up to date for every path that `is_looked_at` picks.
///
/// Which paths the earlier one counted without a name is not known. So a count above zero never
/// goes down, and one of them that is looked at again is not counted twice.
pub(crate) fn changed_note(
    note: SnapshotNote,
    is_looked_at: impl Fn(&WorkspacePath) -> bool,
    left_out: Vec<LeftOut>,
    stored_modes: &[(WorkspacePath, u32)],
    workspace: &Path,
) -> SnapshotNote {
    let mut modes = note.modes;
    modes.forget_all(&is_looked_at);
    for (path, mode) in stored_modes {
        modes.keep(path, *mode);
    }
    // The paths the note has no name for sort after those it has, so only one that sorts there too
    // can be counted already.
    let last_named = note.left_out.last().map(|entry| entry.path.clone());
    let elsewhere = note.left_out.into_iter();
    let elsewhere = elsewhere.filter(|entry| !is_looked_at(&entry.path));
    let (left_out, no_room) = name_left_out(elsewhere.chain(left_out).collect());
    let is_new = |entry: &&LeftOut| last_named.as_ref().is_some_and(|last| entry.path <= *last);
    let new = no_room.iter().filter(is_new).count() as u64;
    let maybe_counted = no_room.len() as u64 - new;
    SnapshotNote {
        left_out,
        unnamed: new + note.unnamed.max(maybe_counted),
        not_known: note.not_known,
        not_watched: note.not_watched,
        // It is about the snapshot that the note comes from.
        changed_unknown: NotKnown::default(),
        modes,
        repository: repository_state(workspace),
        outside_rules: note.outside_rules,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkpoint_store::snapshot_note::FileModes;

    #[test]
    fn a_snapshot_gives_git_each_file_and_every_folder_above_a_change() {
        let path = |path: &str| WorkspacePath::new(path).unwrap();
        let files = ["a/b/one", "a/b/two"].map(|file| ToStore {
            path: path(file),
            mode: None,
            bytes: 1,
        });
        // The files, `a`, `a/b`, `c`, the workspace's own folder and the snapshot.
        assert_eq!(objects_at_most(&[path("c/gone")].into(), &files), 7);
        assert_eq!(objects_at_most(&[path("a/b/gone")].into(), &[]), 4);
    }

    #[test]
    fn a_hidden_path_is_found_under_the_name_it_is_listed_with() {
        let work = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("hidden-as-listed-{}", std::process::id()));
        fs::create_dir_all(work.join("folder")).unwrap();
        for name in ["folder/key", "folder/keys", "folder/other"] {
            fs::write(work.join(name), "").unwrap();
        }
        // On a disk that ignores letter case the two are one name from the start.
        #[cfg(target_os = "linux")]
        {
            fs::hard_link(work.join("folder/key"), work.join("folder/KEY")).unwrap();
            fs::write(work.join("folder/OTHER"), "").unwrap();
        }
        let paths = |names: &[&str]| -> Vec<_> {
            let paths = names.iter().map(|name| WorkspacePath::new(*name).unwrap());
            paths.collect()
        };
        let listing = Listing {
            changed: paths(&["folder/key", "folder/keys"]),
            ..Listing::default()
        };
        let found = |hidden: &[&str]| hidden_as_listed(&work, &paths(hidden), &listing);
        assert_eq!(
            found(&["folder/KEY", "gone"]),
            paths(&["folder/key", "gone"])
        );
        assert_eq!(found(&["folder"]), paths(&["folder"]));
        #[cfg(target_os = "linux")]
        {
            let listing = Listing {
                ignored_files: paths(&["folder/other"]),
                ..Listing::default()
            };
            let hidden = paths(&["folder/OTHER"]);
            assert_eq!(hidden_as_listed(&work, &hidden, &listing), hidden);
        }
        fs::remove_dir_all(&work).unwrap();
    }

    #[test]
    fn what_was_left_out_under_a_like_name_is_looked_at_again() {
        let path = |name: &str| WorkspacePath::new(name).unwrap();
        let names = ["A/Big/x", "B/deep", "C", "a/b", "d", "e/f"];
        let left_out = names.map(|name| LeftOut {
            path: path(name),
            reason: LeftOutReason::Unreadable,
        });
        let note = SnapshotNote {
            left_out: left_out.into(),
            unnamed: 0,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        let changed = ["a/big", "b/DEEP", "c/x/y"].map(path).into();
        let like: Vec<_> = left_out_like(&note, &changed).cloned().collect();
        assert_eq!(like, ["A/Big/x", "B/deep", "C"].map(path));
    }

    #[test]
    fn a_path_without_room_for_its_name_is_counted_once() {
        let path = |name: &str| WorkspacePath::new(name).unwrap();
        let shut = |name: String| LeftOut {
            path: path(&name),
            reason: LeftOutReason::Unreadable,
        };
        let changed = |note: SnapshotNote, root: &str, names: Vec<String>| {
            let left_out = names.into_iter().map(shut).collect();
            let is_below = |it: &WorkspacePath| it.folder() == Some(path(root));
            changed_note(note, is_below, left_out, &[], Path::new("/"))
        };
        let named = |folder: &str, count: usize| -> Vec<String> {
            (0..count)
                .map(|number| format!("{folder}/{number:05}"))
                .collect()
        };
        let empty = SnapshotNote {
            left_out: Vec::new(),
            unnamed: 0,
            not_known: NotKnown::default(),
            not_watched: 0,
            changed_unknown: NotKnown::default(),
            modes: FileModes::new(0o644),
            repository: None,
            outside_rules: None,
        };
        let full = changed(empty, "m", named("m", 10_000));
        assert_eq!(full.unnamed, 0);
        let first = changed(full, "z", named("z", 5));
        assert_eq!((first.left_out.len(), first.unnamed), (10_000, 5));
        let same = changed(first.clone(), "z", named("z", 5));
        assert_eq!(same, first);
        // Four more take the place of the last four that had a name.
        let more = changed(first, "a", named("a", 4));
        assert_eq!((more.left_out.len(), more.unnamed), (10_000, 9));
    }
}
