//! Writes the new lists of folders in which many files changed, since `git fast-import` compares each
//! changed file with every other one in its folder.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::Stdio;
use std::thread;

use crate::checkpoint_store::below_paths::lies_in;
use crate::checkpoint_store::fast_import::{Contents, FastImport, StoredFile};
use crate::checkpoint_store::store_git::{StoreGit, why_it_failed};
use crate::checkpoint_store::stored_tree::{Entry, StoredTree};
use crate::workspace_path::WorkspacePath;

/// How many comparisons of two names in one folder are left to `git fast-import`. A list costs the
/// start of two gits, some milliseconds, which is little next to reading as many changed files.
const COMPARISONS: usize = 90_000;

/// The fewest changes in a folder for which it is worth to read how many names it holds.
const WORTH_READING: usize = 100;

/// A folder whose new list is in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LargeFolder {
    /// None for the workspace itself.
    pub(crate) path: Option<WorkspacePath>,
    pub(crate) id: String,
}

/// What changes in one folder itself, and not in the folders in it.
#[derive(Default)]
struct Changes<'a> {
    removed: Vec<&'a OsStr>,
    files: Vec<&'a StoredFile>,
}

/// Stores the new list of each folder in which so many names change that `import` would be slow.
/// The `removed` paths leave the tree `earlier`, with all below them, and then `files` are put in.
///
/// Such a list has all that changes in the folder itself. For a folder in it, it has what `earlier`
/// has there. Fails when the store lacks contents that a file is said to have there.
pub(crate) fn store_large_folders(
    git: &StoreGit,
    import: &mut FastImport,
    earlier: &mut StoredTree<'_, '_>,
    removed: &BTreeSet<WorkspacePath>,
    files: &[StoredFile],
) -> io::Result<Vec<LargeFolder>> {
    let mut changes: BTreeMap<Option<WorkspacePath>, Changes<'_>> = BTreeMap::new();
    for path in removed {
        let here = changes.entry(path.folder()).or_default();
        here.removed.push(path.name());
    }
    for file in files {
        let here = changes.entry(file.path.folder()).or_default();
        here.files.push(file);
    }
    let mut large = Vec::new();
    for (path, changes) in changes {
        let count = changes.removed.len() + changes.files.len();
        if count < WORTH_READING {
            continue;
        }
        let is_gone = path
            .as_ref()
            .is_some_and(|path| removed.contains(path) || lies_in(path, removed));
        let entries = if is_gone {
            &[]
        } else {
            let entries = earlier.names_in(path.as_ref());
            entries.map_err(|failure| io::Error::other(failure.to_string()))?
        };
        if count * (count + entries.len()) > COMPARISONS {
            let id = store_folder(git, import, entries, &changes)?;
            large.push(LargeFolder { path, id });
        }
    }
    Ok(large)
}

/// Stores the list of a folder that had these `entries` before the `changes`, and returns its id.
fn store_folder(
    git: &StoreGit,
    import: &mut FastImport,
    entries: &[Entry],
    changes: &Changes<'_>,
) -> io::Result<String> {
    let new_names = changes.files.iter().map(|file| file.path.name());
    let replaced: HashSet<&OsStr> = changes.removed.iter().copied().chain(new_names).collect();
    let contents: Vec<_> = changes
        .files
        .iter()
        .map(|file| file.contents.clone())
        .collect();
    check_stored(git, &contents)?;
    let ids = import.ids_of(&contents)?;

    let kept = entries
        .iter()
        .filter(|entry| !replaced.contains(OsStr::from_bytes(&entry.name)));
    let kept = kept.map(|entry| (entry.mode.as_str(), entry.id.as_str(), &entry.name[..]));
    let new = changes.files.iter().zip(&ids);
    let new = new.map(|(file, id)| {
        let name = file.path.name().as_bytes();
        (file.stored_as.mode(), id.as_str(), name)
    });
    let mut list = Vec::new();
    for (mode, id, name) in kept.chain(new) {
        let kind = if mode == Entry::FOLDER {
            "tree"
        } else {
            "blob"
        };
        write!(list, "{mode} {kind} {id}\t")?;
        list.extend_from_slice(name);
        list.push(0);
    }
    // Contents given to `import` are still on their way into the store.
    let id = answer_to(git, &["mktree", "-z", "--missing"], &list)?;
    Ok(id.trim_end().to_owned())
}

/// Fails when the store lacks one of the `contents` that it is said to have. Nobody else would say
/// so, since git looks at no single file of a folder that comes as one.
fn check_stored(git: &StoreGit, contents: &[Contents]) -> io::Result<()> {
    let mut ids = Vec::new();
    for some in contents {
        if let Contents::Stored(id) = some {
            writeln!(ids, "{id}")?;
        }
    }
    if ids.is_empty() {
        return Ok(());
    }
    let kinds = answer_to(git, &["cat-file", "--batch-check=%(objecttype)"], &ids)?;
    match kinds.lines().find(|kind| *kind != "blob") {
        Some(what) => Err(io::Error::other(format!("the store lost contents: {what}"))),
        None => Ok(()),
    }
}

/// What git says to `input` when it is started with these `arguments`.
fn answer_to(git: &StoreGit, arguments: &[&str], input: &[u8]) -> io::Result<String> {
    let mut child = git
        .command()?
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let given = child.stdin.take();
    let mut given = given.expect("git was started with its input on a pipe");
    // Git can answer while it reads, so both pipes are kept moving at once.
    let (sent, ended) = thread::scope(|scope| {
        let sending = scope.spawn(move || given.write_all(input));
        let ended = child.wait_with_output();
        (sending.join(), ended)
    });
    let ended = ended?;
    // Git closes its input early only when it failed, and then it says why.
    if !ended.status.success() {
        return Err(io::Error::other(why_it_failed(&ended)));
    }
    sent.expect("writing to a pipe does not panic")?;
    Ok(String::from_utf8_lossy(&ended.stdout).into_owned())
}
