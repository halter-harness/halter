//! Lists what the workspace holds at a few paths, without looking at the rest of it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::slice;

use crate::checkpoint_store::ignore_rules::IgnoreRules;
use crate::checkpoint_store::listing::Listing;
use crate::checkpoint_store::snapshot::failure;
use crate::checkpoint_store::store_git::why_it_failed;
use crate::checkpoint_store::stored_tree::StoredTree;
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
}

/// Lists what is at each of `paths` and below it, as a listing of the whole workspace with an
/// empty store would.
///
/// Where a folder above one of them is no folder now, or is left out as a whole, that folder is
/// looked at in place of the path. Fails when a folder turns into a link while it is listed. A path
/// in a repository's `.git` stands for the folder of that repository.
pub(crate) fn list_below(
    git: &WorkspaceGit,
    paths: &BTreeSet<WorkspacePath>,
    stored: &mut StoredTree<'_, '_>,
) -> Result<BelowPaths, CheckpointFailure> {
    let mut lister = Lister {
        git,
        stored,
        rules: IgnoreRules::start(git)?,
        folders: BTreeMap::new(),
        listing: Listing::default(),
    };
    let mut found: BTreeSet<WorkspacePath> = BTreeSet::new();
    for path in paths {
        let Some(path) = lister.outside_gits_own(path) else {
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
    let mut level: Vec<WorkspacePath> = roots.iter().cloned().collect();
    while !level.is_empty() {
        level = lister.sort_level(level)?;
    }
    Ok(BelowPaths {
        roots,
        listing: lister.listing,
    })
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
}

/// What is at a path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Nothing that a snapshot tells of.
    Nothing,
    /// A file or a link, or a path that cannot be looked at.
    File,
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
    /// `path`, or the folder that holds the `.git` it lies in, since a change there can make that
    /// folder a repository or no repository any more. None for the workspace's own.
    fn outside_gits_own(&self, path: &WorkspacePath) -> Option<WorkspacePath> {
        let mut outside = Some(path.clone());
        let mut looked_at = Some(path.clone());
        while let Some(path) = looked_at {
            looked_at = path.folder();
            if self.is_gits_own(&path) {
                outside.clone_from(&looked_at);
            }
        }
        outside
    }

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

    /// Sorts what is at each of `paths`, and returns what lies in the folders among them. A
    /// listing goes into every folder above them.
    fn sort_level(
        &mut self,
        paths: Vec<WorkspacePath>,
    ) -> Result<Vec<WorkspacePath>, CheckpointFailure> {
        let ignored = self.rules.name(&paths)?;
        let mut inside = Vec::new();
        for (path, is_ignored) in paths.into_iter().zip(ignored) {
            match (self.kind_of(&path), is_ignored) {
                (Kind::File, false) => self.listing.changed.push(path),
                (Kind::File, true) => self.listing.ignored_files.push(path),
                // Only one that took a stored file's place is worth a word.
                (Kind::Special, _) if self.stored.holds(&path)? => self.listing.changed.push(path),
                (Kind::Special | Kind::Nothing, _) => {}
                (Kind::Folder, true) => self.listing.ignored_folders.push(path),
                (Kind::Folder, false) => match self.look_into(&path)? {
                    Inside::Names(names) => inside.extend(names),
                    Inside::Nested => self.listing.nested.push(path),
                    Inside::Unreadable => self.listing.unreadable.push(path),
                },
            }
        }
        Ok(inside)
    }

    fn kind_of(&self, path: &WorkspacePath) -> Kind {
        if self.is_gits_own(path) {
            return Kind::Nothing;
        }
        match fs::symlink_metadata(self.place_of(path)).map(|found| found.file_type()) {
            Err(error) if error.kind() == ErrorKind::NotFound => Kind::Nothing,
            // It may be there and not to be looked at. Whoever stores it finds out.
            Err(_) => Kind::File,
            Ok(kind) if kind.is_dir() => Kind::Folder,
            Ok(kind) if kind.is_file() || kind.is_symlink() => Kind::File,
            Ok(_) => Kind::Special,
        }
    }

    fn look_into(&self, folder: &WorkspacePath) -> Result<Inside, CheckpointFailure> {
        let place = self.place_of(folder);
        if self.is_repository(&place)? {
            return Ok(Inside::Nested);
        }
        let names = fs::read_dir(&place).and_then(|entries| {
            entries
                .map(|entry| Ok(folder.join(&entry?.file_name())))
                .collect::<io::Result<Vec<_>>>()
        });
        Ok(match names {
            Ok(names) => Inside::Names(names),
            Err(error) if error.kind() == ErrorKind::NotFound => Inside::Names(Vec::new()),
            Err(_) => Inside::Unreadable,
        })
    }

    fn place_of(&self, path: &WorkspacePath) -> PathBuf {
        self.git.workspace().join(path.as_path())
    }

    /// Whether `path` has the name git gives its own folder, which no listing shows.
    fn is_gits_own(&self, path: &WorkspacePath) -> bool {
        let name = path.name();
        name == ".git" || (self.git.ignores_letter_case() && name.eq_ignore_ascii_case(".git"))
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
