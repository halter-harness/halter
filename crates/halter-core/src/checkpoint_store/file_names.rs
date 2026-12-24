//! Finds the other names of a changed file that has more than one, since a change through one name is
//! told of that name only.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, Metadata};
use std::io;
use std::iter::successors;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use jiff::Timestamp;

use crate::checkpoint_store::below_paths::lies_in;
use crate::checkpoint_store::file_ledger::{FileLedger, FileLook, NO_CONTENTS, SPARE_ENTRIES};
use crate::checkpoint_store::names_alike::loose_spelling;
use crate::checkpoint_store::not_known::NotKnown;
use crate::checkpoint_store::snapshot_note::LeftOut;
use crate::checkpoint_store::workspace_files::Seen;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::workspace_path::WorkspacePath;

/// The store's file with the names.
const NAMES_FILE: &str = "file-names";

/// The names of files that the store's ledger of read files can miss, those of files with more than
/// one name, and those of files that were left out.
///
/// It can hold names that are out of date, so each is checked on the disk before it counts. A name
/// that leads to a new file stays known with the earlier ones too, since whoever finds the new one
/// first may not be the one who is told of the change. The caller holds the store's lock for every
/// call.
pub(crate) struct FileNames {
    names: FileLedger,
}

/// What [`FileNames::beside`] found.
pub(crate) struct Beside {
    /// The other names of the changed files.
    pub(crate) others: BTreeSet<WorkspacePath>,
    /// The changed files that have or may have such other names now, for [`FileNames::add`].
    pub(crate) linked: Vec<(WorkspacePath, FileLook)>,
}

impl FileNames {
    /// The names in the store in the folder `store`.
    pub(crate) fn new(store: &Path) -> FileNames {
        FileNames {
            names: FileLedger::in_file(store, NAMES_FILE),
        }
    }

    /// Adds the names of the files that one more group of a copy stored at `now`, and of those that
    /// it `left_out` of the `workspace`.
    pub(crate) fn add_copied(
        &mut self,
        workspace: &Path,
        stored: Vec<(WorkspacePath, Seen)>,
        left_out: &[LeftOut],
        now: Timestamp,
    ) -> io::Result<()> {
        // The ledger of read files has each other one, and is only slower to read.
        let missed = stored
            .into_iter()
            .filter(|(_, seen)| seen.has_other_names || !seen.look.is_settled(now));
        self.add(workspace, Vec::new(), missed, left_out)
    }

    /// Adds the names of files that are `linked` or that a snapshot `stored`, and of those that it
    /// `left_out` of the `workspace`.
    pub(crate) fn add(
        &mut self,
        workspace: &Path,
        linked: Vec<(WorkspacePath, FileLook)>,
        stored: impl IntoIterator<Item = (WorkspacePath, Seen)>,
        left_out: &[LeftOut],
    ) -> io::Result<()> {
        let stored = stored.into_iter().map(|(path, seen)| (path, seen.look));
        // A change through a name that such a file gets later can make it fit.
        let left_out = left_out.iter().filter_map(|LeftOut { path, .. }| {
            let found = workspace.join(path.as_path()).symlink_metadata().ok()?;
            found
                .is_file()
                .then(|| (path.clone(), FileLook::of(&found)))
        });
        let names: Vec<_> = linked.into_iter().chain(stored).chain(left_out).collect();
        if names.is_empty() {
            return Ok(());
        }
        self.names.catch_up()?;
        let is_new = |(path, look): &(WorkspacePath, FileLook)| {
            let known = self.names.last_look_of(path);
            known.is_none_or(|known| known.number() != look.number())
        };
        let new = names.into_iter().filter(is_new);
        let new = new.map(|(path, look)| (path, look, NO_CONTENTS.to_owned()));
        let new = new.collect();
        // Which file a name leads to holds however short ago the file changed.
        self.names.append(new, Timestamp::MAX)
    }

    /// Drops the names that tell nothing, once they are many: those that lead nowhere or to another
    /// file, and those that `read_files`, the store's ledger of read files, has too. A name stays
    /// while the file that it led to is there under another known one.
    pub(crate) fn drop_spare(
        &mut self,
        workspace: &Path,
        read_files: &FileLedger,
    ) -> io::Result<()> {
        self.names.catch_up()?;
        if self.names.all_looks().count() <= SPARE_ENTRIES {
            return Ok(());
        }
        let leads_to = |path: &WorkspacePath, look: &FileLook| {
            file_at(workspace, path).filter(|found| found.ino() == look.number())
        };
        let mut needed = Vec::new();
        let mut elsewhere = Vec::new();
        for (path, look) in self.names.all_looks() {
            let Some(found) = leads_to(path, look) else {
                elsewhere.push((path.clone(), *look));
                continue;
            };
            let read = read_files.last_look_of(path);
            let is_read = read.is_some_and(|read| read.number() == look.number());
            if found.nlink() > 1 || !is_read {
                needed.push((path.clone(), *look));
            }
        }
        let numbers: HashSet<u64> = elsewhere.iter().map(|(_, look)| look.number()).collect();
        let known = self.names.all_looks().chain(read_files.looks());
        let still_there = known
            .filter(|(_, look)| numbers.contains(&look.number()))
            .filter(|(path, look)| leads_to(path, look).is_some());
        let still_there: HashSet<u64> = still_there.map(|(_, look)| look.number()).collect();
        elsewhere.retain(|(_, look)| still_there.contains(&look.number()));
        // Of two entries for one path the later one holds.
        elsewhere.extend(needed);
        self.names.keep_only(elsewhere)
    }

    /// Finds the other names in the workspace of the files that are or were at or below the
    /// `changed` paths, when nobody has looked yet at what is `not_known`. It looks at everything
    /// below those paths. A changed file that has other names now costs a look through the store's
    /// ledger of read files too.
    pub(crate) fn beside(
        &mut self,
        git: &WorkspaceGit,
        changed: &[WorkspacePath],
        not_known: &NotKnown,
    ) -> io::Result<Beside> {
        self.names.catch_up()?;
        let workspace = git.workspace();
        let changed: BTreeSet<WorkspacePath> = changed.iter().cloned().collect();
        let changed_like = changed.iter().filter(|_| git.ignores_letter_case());
        let changed_like = changed_like.map(|path| loose_spelling(path.as_bytes()));
        let changed_like: BTreeSet<Vec<u8>> = changed_like.collect();
        let mut linked = Vec::new();
        for path in changed.iter().filter(|path| !lies_in(path, &changed)) {
            if lies_in_folders(workspace, path) {
                linked.extend(linked_below(workspace, path));
            }
        }
        let was_changed = |(path, _): &(&WorkspacePath, &FileLook)| {
            is_told(path, &changed) || is_told_like(path, &changed_like)
        };
        let earlier = self.names.all_looks().filter(was_changed);
        let numbers = earlier.map(|(_, look)| look.number());
        let numbers: BTreeSet<u64> = numbers
            .chain(linked.iter().map(|(_, look)| look.number()))
            .collect();
        let is_other = |(path, look): &(&WorkspacePath, &FileLook)| {
            numbers.contains(&look.number())
                && !is_told(path, &changed)
                && file_at(workspace, path).is_some_and(|found| found.ino() == look.number())
        };
        let named = |(path, look): (&WorkspacePath, &FileLook)| (path.clone(), look.number());
        let others = self.names.looks().filter(is_other);
        let mut others: BTreeMap<_, _> = others.map(named).collect();
        if !linked.is_empty() {
            let mut read_files = FileLedger::new(git.store_git().store());
            read_files.catch_up()?;
            others.extend(read_files.looks().filter(is_other).map(named));
        }
        let numbers: BTreeSet<u64> = others.values().copied().collect();
        // Most linked files are those of builds and package managers, which lead to nothing that a
        // snapshot holds. Where nobody has looked yet, that is not known.
        linked.retain(|(path, look)| numbers.contains(&look.number()) || not_known.holds(path));
        Ok(Beside {
            others: others.into_keys().collect(),
            linked,
        })
    }
}

/// Whether `path` is one of the `changed` paths or lies in one.
fn is_told(path: &WorkspacePath, changed: &BTreeSet<WorkspacePath>) -> bool {
    changed.contains(path) || lies_in(path, changed)
}

/// Whether a disk that ignores letter case may take `path` for one of the changed paths or for one
/// that lies in one, by the loose spellings of those. The disk cannot tell it of one that is gone.
fn is_told_like(path: &WorkspacePath, changed_like: &BTreeSet<Vec<u8>>) -> bool {
    if changed_like.is_empty() {
        return false;
    }
    let spelled = loose_spelling(path.as_bytes());
    let ends = spelled
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'/');
    let mut ends = ends.map(|(at, _)| at).chain([spelled.len()]);
    ends.any(|end| changed_like.contains(&spelled[..end]))
}

/// Whether `path` lies in folders only, none of which is a link that leads somewhere else.
fn lies_in_folders(workspace: &Path, path: &WorkspacePath) -> bool {
    successors(path.folder(), WorkspacePath::folder).all(|folder| {
        let found = workspace.join(folder.as_path()).symlink_metadata();
        found.is_ok_and(|found| found.is_dir())
    })
}

/// The file at `path`, or none when something else is there or nothing.
fn file_at(workspace: &Path, path: &WorkspacePath) -> Option<Metadata> {
    let found = workspace.join(path.as_path()).symlink_metadata().ok()?;
    found.is_file().then_some(found)
}

/// The files at or below `path` that have more than one name. What cannot be read is passed over,
/// as the snapshot passes over it.
fn linked_below(workspace: &Path, path: &WorkspacePath) -> Vec<(WorkspacePath, FileLook)> {
    let mut linked = Vec::new();
    let mut paths = vec![path.clone()];
    while let Some(path) = paths.pop() {
        let place = workspace.join(path.as_path());
        let Ok(found) = place.symlink_metadata() else {
            continue;
        };
        if found.is_file() && found.nlink() > 1 {
            linked.push((path, FileLook::of(&found)));
        } else if found.is_dir() {
            let entries = fs::read_dir(place).into_iter().flatten().flatten();
            paths
                .extend(entries.map(|entry| WorkspacePath::below(Some(&path), &entry.file_name())));
        }
    }
    linked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_known_with_its_first_file_after_any_number_of_new_ones() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("many-files-{}", std::process::id()));
        fs::create_dir_all(&root).expect("the scratch folder is writable");
        let look = |name: &str| {
            fs::write(root.join(name), name).unwrap();
            FileLook::of(&fs::metadata(root.join(name)).unwrap())
        };
        let (first, even, odd) = (look("first"), look("even"), look("odd"));
        let path = WorkspacePath::new("saved").expect("the name is sound");
        let mut names = FileNames::new(&root);
        let mut add = |looks: Vec<FileLook>| {
            let linked = looks.into_iter().map(|look| (path.clone(), look)).collect();
            names.add(&root, linked, [], &[]).unwrap();
        };
        add(vec![first]);
        add([even, odd].repeat(SPARE_ENTRIES));
        let mut later = FileNames::new(&root);
        later.names.catch_up().unwrap();
        for names in [&names, &later] {
            let mut known = names.names.all_looks();
            assert!(known.any(|(_, look)| look.number() == first.number()));
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn many_names_that_tell_nothing_are_dropped() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("spare-names-{}", std::process::id()));
        fs::create_dir_all(&root).expect("the scratch folder is writable");
        let path = |name: &str| WorkspacePath::new(name).expect("the name is sound");
        let look = |name: &str| FileLook::of(&fs::metadata(root.join(name)).unwrap());
        for name in ["read", "not read", "linked", "gone", "replaced", "other"] {
            fs::write(root.join(name), name).unwrap();
        }
        fs::hard_link(root.join("linked"), root.join("second")).unwrap();
        fs::hard_link(root.join("gone"), root.join("of gone")).unwrap();
        fs::hard_link(root.join("replaced"), root.join("of replaced")).unwrap();
        let mut read_files = FileLedger::new(&root);
        read_files.catch_up().unwrap();
        let read = ["read", "linked", "of gone", "of replaced"];
        let read = read.map(|name| (path(name), look(name), format!("{:040x}", 1)));
        read_files.add(read.to_vec(), Timestamp::MAX).unwrap();

        let mut names = FileNames::new(&root);
        let mut add = |looks: Vec<_>| names.add(&root, looks, [], &[]).unwrap();
        let known = ["read", "not read", "linked", "gone", "replaced"];
        add(known.map(|name| (path(name), look(name))).to_vec());
        add(vec![(path("replaced"), look("other"))]);
        for name in ["gone", "replaced"] {
            fs::remove_file(root.join(name)).unwrap();
        }
        let kept = |names: &FileNames| {
            let looks = names.names.all_looks();
            let mut kept: Vec<_> = looks
                .map(|(path, look)| (path.to_string(), look.number()))
                .collect();
            kept.sort();
            kept
        };
        let known = kept(&names);
        names.drop_spare(&root, &read_files).unwrap();
        assert_eq!(kept(&names), known);

        let spare = (0..SPARE_ENTRIES).map(|name| (path(&format!("spare {name}")), look("other")));
        let never_there = (path("never there"), look("not read"));
        names
            .add(&root, spare.chain([never_there]).collect(), [], &[])
            .unwrap();
        let look_of_other = look("other");
        fs::remove_file(root.join("other")).unwrap();
        names.drop_spare(&root, &read_files).unwrap();
        let mut expected = known;
        expected.retain(|(name, number)| name != "read" && *number != look_of_other.number());
        // This one led to a file that is still there under another name.
        expected.push(("never there".to_owned(), look("not read").number()));
        expected.sort();
        assert_eq!(kept(&names), expected);
        fs::remove_dir_all(&root).unwrap();
    }
}
