//! Lists what the workspace holds at a few paths, without looking at the rest of it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::slice;

use crate::checkpoint_store::ignore_rules::IgnoreRules;
use crate::checkpoint_store::listing::Listing;
use crate::checkpoint_store::not_known::{NotKnown, lies_at_or_in};
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_git::why_it_failed;
use crate::checkpoint_store::stored_tree::StoredTree;
use crate::checkpoint_store::workspace_copy::GroupSize;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::checkpoints::CheckpointFailure;
use crate::workspace_path::WorkspacePath;

/// What the workspace holds at a few paths.
#[derive(Debug, Default)]
pub(crate) struct BelowPaths {
    /// The paths that were looked at, with all that is below each. None lies in another.
    pub(crate) roots: BTreeSet<WorkspacePath>,
    /// What there is, sorted as a listing of the whole workspace sorts it. Every file no rule
    /// names counts as changed, and so does a pipe, a socket or a device where the snapshot
    /// `stored` has a file.
    pub(crate) listing: Listing,
    /// Where nobody has looked yet, now that these paths were looked at.
    pub(crate) not_known: NotKnown,
}

/// What a few folders hold that nobody had looked at yet.
#[derive(Debug, Default)]
pub(crate) struct NewlyListed {
    /// What lies in them, as in [`BelowPaths`].
    pub(crate) listing: Listing,
    /// The folders in them that are still to be looked at.
    pub(crate) folders: Vec<WorkspacePath>,
}

/// Lists what is at each of `paths` and below it, as a listing of the whole workspace with an
/// empty store would.
///
/// Where a folder above one of them is no folder now, or is left out as a whole, that folder is
/// looked at in place of the path. Fails when a folder turns into a link while it is listed. A path
/// in a repository's `.git` stands for the folder of that repository. In a folder that is
/// `not_known`, only the paths that are known all the same are looked at.
pub(crate) fn list_below(
    git: &WorkspaceGit,
    paths: &BTreeSet<WorkspacePath>,
    not_known: &NotKnown,
    stored: &mut StoredTree<'_, '_>,
) -> Result<BelowPaths, CheckpointFailure> {
    let mut lister = Lister {
        git,
        stored,
        rules: IgnoreRules::start(git)?,
        folders: BTreeMap::new(),
        listing: Listing::default(),
        bytes: 0,
    };
    let mut found: BTreeSet<WorkspacePath> = BTreeSet::new();
    for path in paths {
        let Some(path) = outside_gits_own(git, path) else {
            continue;
        };
        found.insert(lister.topmost_closed(&path)?.unwrap_or(path));
    }
    let mut roots: BTreeSet<WorkspacePath> = BTreeSet::new();
    for path in found {
        if !lies_in(&path, &roots) {
            roots.insert(path);
        }
    }
    let looked_at: Vec<WorkspacePath> = roots.iter().cloned().collect();
    let mut level = looked_at.clone();
    let places = not_known.places();
    let is_looked_at = |path: &&WorkspacePath| lies_at_or_in(path, &looked_at).is_some();
    let mut still: Vec<_> = places
        .iter()
        .filter(|path| !is_looked_at(path))
        .cloned()
        .collect();
    let mut known: BTreeSet<_> = not_known.known().iter().chain(&roots).cloned().collect();
    while !level.is_empty() {
        let folders = lister.sort_names(level)?;
        level = Vec::new();
        for folder in folders {
            // One that became a repository of its own is left out, and so it is known.
            let is_place = places.binary_search(&folder).is_ok();
            if is_place && matches!(lister.look_into(&folder)?, Inside::Names(_)) {
                let is_there =
                    |path: &&WorkspacePath| lies_at_or_in(path, slice::from_ref(&folder)).is_some();
                let mut there = BTreeSet::new();
                for path in not_known.known().iter().filter(is_there) {
                    let closed = lister.topmost_closed(path)?;
                    there.insert(closed.unwrap_or_else(|| path.clone()));
                }
                known.extend(there.iter().cloned());
                level.extend(there);
                still.push(folder);
            } else {
                level.extend(lister.names_in(folder)?);
            }
        }
    }
    still.sort();
    // A path that was looked at says something new only in a place that is not known.
    let is_in_a_place = |path: &&WorkspacePath| {
        let folder = path.folder();
        folder.is_some_and(|folder| lies_at_or_in(&folder, &still).is_some())
    };
    let not_known = NotKnown::new(&still, known.iter().filter(is_in_a_place));
    Ok(BelowPaths {
        roots,
        listing: lister.listing,
        not_known,
    })
}

/// Lists the workspace's top folder and then the last of the folders found, until that is `enough`
/// or no folder is left. A folder's own files are always listed together.
///
/// `folders` are those to go on with in place of the top folder, which an earlier call found. One
/// below a folder that is none any more, or is left out by now, is passed over.
pub(crate) fn list_group(
    git: &WorkspaceGit,
    folders: Option<Vec<WorkspacePath>>,
    stored: &mut StoredTree<'_, '_>,
    enough: GroupSize,
) -> Result<NewlyListed, CheckpointFailure> {
    let mut lister = Lister {
        git,
        stored,
        rules: IgnoreRules::start(git)?,
        folders: BTreeMap::new(),
        listing: Listing::default(),
        bytes: 0,
    };
    let mut folders = if let Some(folders) = folders {
        folders
    } else {
        let names = names_below(git.workspace(), None);
        let names = names.map_err(|error| cannot_list(git.workspace(), &error))?;
        lister.sort_names(names)?
    };
    while !folders.is_empty()
        && lister.listing.changed.len() + lister.listing.ignored_files.len() < enough.files
        && lister.bytes < enough.bytes
    {
        // The last ones first, so that those of one folder are done before the next is opened. The
        // list then stays short.
        folders.sort();
        let at_once = enough.files.min(FOLDERS_AT_ONCE);
        let next = folders.split_off(folders.len().saturating_sub(at_once));
        let mut names = Vec::new();
        // Each may have become something else since it was found. Whoever tells of the changes
        // tells of the one that a listing no longer goes into.
        let mut still_open = Vec::new();
        for folder in next {
            if lister.topmost_closed(&folder)?.is_none() {
                still_open.push(folder);
            }
        }
        for folder in lister.sort_names(still_open)? {
            names.extend(lister.names_in(folder)?);
        }
        folders.extend(lister.sort_names(names)?);
    }
    folders.sort();
    Ok(NewlyListed {
        listing: lister.listing,
        folders,
    })
}

/// The most folders that are opened for one question about their files to git.
const FOLDERS_AT_ONCE: usize = 8;

/// What `place` lists, each below `folder`.
fn names_below(place: &Path, folder: Option<&WorkspacePath>) -> io::Result<Vec<WorkspacePath>> {
    fs::read_dir(place)?
        .map(|entry| Ok(WorkspacePath::below(folder, &entry?.file_name())))
        .collect()
}

fn cannot_list(place: &Path, error: &io::Error) -> CheckpointFailure {
    failure(&format!("listing {} failed: {error}", place.display()))
}

/// `path`, or the folder that holds the `.git` it lies in, since a change there can make that
/// folder a repository or no repository any more. None for the workspace's own.
pub(crate) fn outside_gits_own(git: &WorkspaceGit, path: &WorkspacePath) -> Option<WorkspacePath> {
    let mut outside = Some(path.clone());
    let mut looked_at = Some(path.clone());
    while let Some(path) = looked_at {
        looked_at = path.folder();
        if is_gits_own(git, &path) {
            outside.clone_from(&looked_at);
        }
    }
    outside
}

/// Whether `path` has the name git gives its own folder, which no listing shows.
fn is_gits_own(git: &WorkspaceGit, path: &WorkspacePath) -> bool {
    let name = path.name();
    name == ".git" || (git.ignores_letter_case() && name.eq_ignore_ascii_case(".git"))
}

/// Whether `path` lies in one of `folders`.
pub(crate) fn lies_in(path: &WorkspacePath, folders: &BTreeSet<WorkspacePath>) -> bool {
    path.folder()
        .is_some_and(|folder| folders.contains(&folder) || lies_in(&folder, folders))
}

struct Lister<'a, 'stored, 'store> {
    git: &'a WorkspaceGit,
    stored: &'a mut StoredTree<'stored, 'store>,
    rules: IgnoreRules,
    /// The folders on the way to the paths, and whether a listing goes into each.
    folders: BTreeMap<WorkspacePath, bool>,
    listing: Listing,
    /// How many bytes the listed files hold.
    bytes: u64,
}

/// What is at a path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Nothing that a snapshot tells of.
    Nothing,
    /// A file or a link, or a path that cannot be looked at.
    File {
        bytes: u64,
    },
    /// A pipe, a socket or a device.
    Special,
    Folder,
}

/// What a look into a folder finds.
enum Inside {
    Names(Vec<WorkspacePath>),
    /// The folder is a repository of its own.
    Nested,
    /// The folder cannot be listed.
    Unreadable,
}

impl Lister<'_, '_, '_> {
    /// The highest folder above `path` that a listing does not go into, if there is one.
    fn topmost_closed(
        &mut self,
        path: &WorkspacePath,
    ) -> Result<Option<WorkspacePath>, CheckpointFailure> {
        let Some(folder) = path.folder() else {
            return Ok(None);
        };
        if let Some(above) = self.topmost_closed(&folder)? {
            return Ok(Some(above));
        }
        let is_open = if let Some(&known) = self.folders.get(&folder) {
            known
        } else {
            let is_open = self.kind_of(&folder) == Kind::Folder
                && !self.rules.name(slice::from_ref(&folder))?[0]
                && matches!(self.look_into(&folder)?, Inside::Names(_));
            self.folders.insert(folder.clone(), is_open);
            is_open
        };
        Ok((!is_open).then_some(folder))
    }

    /// Sorts what is at each of `paths`, and returns the folders to go into. A listing goes into
    /// every folder above them.
    fn sort_names(
        &mut self,
        paths: Vec<WorkspacePath>,
    ) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        let ignored = self.rules.name(&paths)?;
        let mut folders = Vec::new();
        for (path, is_ignored) in paths.into_iter().zip(ignored) {
            match (self.kind_of(&path), is_ignored) {
                (Kind::File { bytes }, is_ignored) => {
                    self.bytes = self.bytes.saturating_add(bytes);
                    if is_ignored {
                        self.listing.ignored_files.push(path);
                    } else {
                        self.listing.changed.push(path);
                    }
                }
                // Only one that took a stored file's place is worth a word.
                (Kind::Special, _) if self.stored.holds(&path)? => self.listing.changed.push(path),
                (Kind::Special | Kind::Nothing, _) => {}
                (Kind::Folder, true) => self.listing.ignored_folders.push(path),
                (Kind::Folder, false) => folders.push(path),
            }
        }
        Ok(folders)
    }

    /// What lies in `folder`, or nothing when the listing keeps the folder itself as one that is
    /// left out.
    fn names_in(&mut self, folder: WorkspacePath) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        match self.look_into(&folder)? {
            Inside::Names(names) => {
                self.folders.insert(folder, true);
                return Ok(names);
            }
            Inside::Nested => self.listing.nested.push(folder),
            Inside::Unreadable => self.listing.unreadable.push(folder),
        }
        Ok(Vec::new())
    }

    fn kind_of(&self, path: &WorkspacePath) -> Kind {
        if is_gits_own(self.git, path) {
            return Kind::Nothing;
        }
        let found = fs::symlink_metadata(self.place_of(path));
        let bytes = found.as_ref().map_or(0, fs::Metadata::len);
        match found.map(|found| found.file_type()) {
            Err(error) if error.kind() == ErrorKind::NotFound => Kind::Nothing,
            // It may be there and not to be looked at. Whoever stores it finds out.
            Err(_) => Kind::File { bytes },
            Ok(kind) if kind.is_dir() => Kind::Folder,
            Ok(kind) if kind.is_file() || kind.is_symlink() => Kind::File { bytes },
            Ok(_) => Kind::Special,
        }
    }

    fn look_into(&self, folder: &WorkspacePath) -> Result<Inside, CheckpointFailure> {
        let place = self.place_of(folder);
        if self.is_repository(&place)? {
            return Ok(Inside::Nested);
        }
        Ok(match names_below(&place, Some(folder)) {
            Ok(names) => Inside::Names(names),
            Err(error) if error.kind() == ErrorKind::NotFound => Inside::Names(Vec::new()),
            Err(_) => Inside::Unreadable,
        })
    }

    fn place_of(&self, path: &WorkspacePath) -> PathBuf {
        self.git.workspace().join(path.as_path())
    }

    /// Whether the folder at `place` is the top of a repository, by git's own judgement.
    fn is_repository(&self, place: &Path) -> Result<bool, CheckpointFailure> {
        let dot_git = place.join(".git");
        if fs::symlink_metadata(&dot_git).is_err() {
            return Ok(false);
        }
        let cannot = |why: &str| failure(&format!("looking at a repository failed: {why}"));
        let ended = self
            .git
            .store_git()
            .command()
            .and_then(|mut command| {
                command
                    .args(["rev-parse", "--resolve-git-dir"])
                    .arg(&dot_git)
                    .output()
            })
            .map_err(|error| cannot(&error.to_string()))?;
        match ended.status.code() {
            Some(0) => Ok(true),
            Some(128) => Ok(false),
            _ => Err(cannot(&why_it_failed(&ended))),
        }
    }
}
