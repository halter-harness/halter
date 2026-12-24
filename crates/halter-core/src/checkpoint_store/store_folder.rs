//! Decides whether a workspace can have a store, and makes or opens it.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::store_git::{StoreGit, output_of};
use crate::sandbox::file_rules::STORE_TEMPORARY_FOLDER;

/// The attributes every file in the store is read and written with. Git puts this file above
/// every `.gitattributes`, so a rule in the workspace cannot change line endings, expand a
/// keyword, convert an encoding or run a filter: the stored bytes are the file's bytes.
const ATTRIBUTES: &str = "* -text -eol -filter -ident -working-tree-encoding\n";

/// The lock files a killed git can leave in the store, which would stop every later one.
const GIT_LOCKS: [&str; 4] = ["index.lock", "HEAD.lock", "config.lock", "packed-refs.lock"];

/// The folder of the references that keep each session's snapshots. Each session has one
/// reference, directly in it.
pub(crate) const SESSION_REFERENCES: &str = "refs/sessions";

/// Where the references to the copies of the workspace are that running programs make, one for
/// each.
pub(crate) const PROGRAM_REFERENCES: &str = "refs/programs";

/// Where the store at `store` lies, with links and `..` followed. It need not exist yet.
///
/// Fails when `workspace` can have no store there: the workspace is `home`, the user's home
/// folder, or the root of the file system, or it holds the store. Links in all three paths
/// are followed first.
pub fn check_place(workspace: &Path, store: &Path, home: &Path) -> Result<PathBuf, StoreError> {
    let workspace = with_links_followed(workspace)?;
    if workspace.parent().is_none() {
        return Err(StoreError::DiskRoot);
    }
    if workspace == with_links_followed(home)? {
        return Err(StoreError::HomeFolder);
    }
    let store = with_links_followed(store)?;
    if store.starts_with(&workspace) {
        return Err(StoreError::StoreInWorkspace);
    }
    Ok(store)
}

/// Makes the store's folder with an empty temporary folder in it, and the folders above it that
/// are missing, readable by the user alone. A folder that exists is closed to everyone else.
pub fn make_store_folder(store: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(store.join(STORE_TEMPORARY_FOLDER))?;
    fs::set_permissions(store, fs::Permissions::from_mode(0o700))
}

/// Makes the store in its folder, or opens the one that is there.
///
/// The caller holds the store's lock. A store that an earlier call was killed part way through
/// making is finished, and what a store already holds is kept.
pub fn prepare_store(git: &StoreGit) -> Result<(), StoreError> {
    remove_leftovers(git.store())?;
    remove_empty_head(git.store()).map_err(|error| StoreError::Failed {
        problem: format!("cannot repair the checkpoint store: {error}"),
    })?;
    // Git leaves an existing store's contents alone, and puts back what is missing. The empty
    // template keeps the sample hooks out.
    let init = git.command().map(|mut command| {
        command.args(["init", "--quiet", "--bare", "--template="]);
        command
    });
    output_of("making the checkpoint store", init)?;
    write_attributes(git.store()).map_err(|error| StoreError::Failed {
        problem: format!("cannot write the checkpoint store's attributes: {error}"),
    })
}

/// Removes a `HEAD` file with nothing in it, for git to write a new one.
///
/// Git does not flush the file when it makes the store, so a power cut can leave it empty. Git
/// then takes the folder for no store at all, and does not put the file right on its own.
fn remove_empty_head(store: &Path) -> io::Result<()> {
    let head = store.join("HEAD");
    match fs::metadata(&head) {
        Ok(found) if found.len() == 0 => fs::remove_file(&head),
        // Git makes a missing one, and says what is wrong with any other.
        _ => Ok(()),
    }
}

/// Removes the lock files, the half-stored files, the marks on packs and the reports of a failure
/// that a killed git left in `store`.
///
/// The caller holds the store's own lock, so no git that writes these is running.
pub(crate) fn remove_leftovers(store: &Path) -> Result<(), StoreError> {
    let mut locks: Vec<_> = GIT_LOCKS.iter().map(|name| store.join(name)).collect();
    for kind in [SESSION_REFERENCES, PROGRAM_REFERENCES] {
        // A new store has no references yet.
        let Ok(references) = fs::read_dir(store.join(kind)) else {
            continue;
        };
        locks.extend(
            references
                .filter_map(|entry| Some(entry.ok()?.path()))
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == "lock")
                }),
        );
    }
    for lock in locks {
        removed(&lock, fs::remove_file(&lock))?;
    }
    // Git gathers new files in a folder of its own until it has flushed them. A new store has
    // no objects yet.
    for entry in entries_in(&store.join("objects")) {
        if entry.file_name().as_bytes().starts_with(b"tmp_objdir-") {
            removed(&entry.path(), fs::remove_dir_all(entry.path()))?;
        }
    }
    // While it moves the references, git marks its new pack as one never to be packed again.
    for entry in entries_in(&store.join("objects/pack")) {
        if entry.file_name().as_bytes().ends_with(b".keep") {
            removed(&entry.path(), fs::remove_file(entry.path()))?;
        }
    }
    for entry in entries_in(store) {
        if entry
            .file_name()
            .as_bytes()
            .starts_with(b"fast_import_crash_")
        {
            removed(&entry.path(), fs::remove_file(entry.path()))?;
        }
    }
    Ok(())
}

/// What `folder` holds, or nothing when it is not there.
fn entries_in(folder: &Path) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(folder).into_iter().flatten().flatten()
}

fn removed(path: &Path, result: io::Result<()>) -> Result<(), StoreError> {
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(StoreError::Failed {
            problem: format!("cannot remove {}: {error}", path.display()),
        }),
        _ => Ok(()),
    }
}

fn write_attributes(store: &Path) -> io::Result<()> {
    let folder = store.join("info");
    let file = folder.join("attributes");
    if fs::read_to_string(&file).is_ok_and(|text| text == ATTRIBUTES) {
        return Ok(());
    }
    fs::create_dir_all(&folder)?;
    write_whole(&file, ATTRIBUTES.as_bytes())
}

/// Writes one of the store's files so that a reader finds the old contents or the new, and
/// never a part.
pub(crate) fn write_whole(file: &Path, contents: &[u8]) -> io::Result<()> {
    let temporary = file.with_extension("new");
    fs::write(&temporary, contents)?;
    fs::File::open(&temporary)?.sync_all()?;
    fs::rename(&temporary, file)
}

/// `path` made absolute, with links and `..` followed as far as it exists.
fn with_links_followed(path: &Path) -> Result<PathBuf, StoreError> {
    let absolute = std::path::absolute(path).map_err(|error| StoreError::Failed {
        problem: format!("cannot tell where {} is: {error}", path.display()),
    })?;
    let mut followed = PathBuf::new();
    for part in absolute.components() {
        if part == Component::ParentDir {
            followed.pop();
            continue;
        }
        followed.push(part);
        // A part that does not exist yet stays as it is.
        followed = followed.canonicalize().unwrap_or(followed);
    }
    Ok(followed)
}
