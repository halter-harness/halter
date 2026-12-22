//! Lists what changed in the workspace since the last snapshot, and what its ignore rules name.

use std::collections::BTreeSet;
use std::io;
use std::process::Command;
use std::thread;

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::index_file::IndexFile;
use crate::checkpoint_store::workspace_git::WorkspaceGit;
use crate::workspace_path::WorkspacePath;

/// What git found in the workspace. No path is in two of the lists.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    /// The files that are new, changed or gone, and no ignore rule names.
    pub(crate) changed: Vec<WorkspacePath>,
    /// The folders that are git repositories of their own.
    pub(crate) nested: Vec<WorkspacePath>,
    /// The files an ignore rule names that lie outside every ignored folder. The store can hold
    /// some of them already.
    pub(crate) ignored_files: Vec<WorkspacePath>,
    /// The folders an ignore rule names. What lies in them is not listed.
    pub(crate) ignored_folders: Vec<WorkspacePath>,
    /// The folders git could not look into.
    pub(crate) unreadable: Vec<WorkspacePath>,
    /// The stored files whose contents are the same, while something else about them changed.
    pub(crate) touched: Vec<WorkspacePath>,
}

/// Compares the workspace with `index`, what the store holds.
pub(crate) fn list_workspace(git: &WorkspaceGit, index: &IndexFile) -> Result<Listing, StoreError> {
    let touched = refresh_file_times(git, index)?;
    // Each of the listings walks the whole workspace, so they run side by side.
    let (changed, new, ignored) = thread::scope(|scope| {
        let ignored = scope.spawn(|| {
            let what = ["-o", "-i", "--exclude-standard", "--directory"];
            listed(git.listing_command(), &what)
        });
        // Without rules above the workspace one listing finds new files too. Otherwise git has
        // to look from the top of the repository, where it cannot tell what the store holds.
        let new = git
            .has_rules_above()
            .then(|| scope.spawn(|| listed(git.listing_command(), &["-o", "--exclude-standard"])));
        let changed = if git.has_rules_above() {
            listed(git.command(), &["-m", "-d"])
        } else {
            listed(git.command(), &["-o", "-m", "-d", "--exclude-standard"])
        };
        let ended = "a listing returns its failures and never panics";
        (
            changed,
            new.map(|new| new.join().expect(ended)),
            ignored.join().expect(ended),
        )
    });
    let (changed, ignored) = (changed?, ignored?);
    let new = new.transpose()?.unwrap_or_default();

    let mut listing = Listing {
        touched,
        ..Listing::default()
    };
    let mut found: BTreeSet<Vec<u8>> = changed.names.into_iter().collect();
    found.extend(index.not_stored(new.names, git.ignores_letter_case()));
    for name in found {
        match name.strip_suffix(b"/") {
            Some(folder) => listing.nested.extend(WorkspacePath::new(folder)),
            None => listing.changed.extend(WorkspacePath::new(name)),
        }
    }
    let above = git.folders_above();
    let unreadable: BTreeSet<WorkspacePath> = changed
        .unreadable
        .iter()
        .map(Vec::as_slice)
        .chain(new.unreadable.iter().chain(&ignored.unreadable).filter_map(
            // A listing from the top names them from there.
            |folder| folder.strip_prefix(above.as_slice()),
        ))
        .filter_map(WorkspacePath::new)
        .collect();
    listing.unreadable.extend(unreadable);
    sort_ignored(ignored.names, &mut listing);
    Ok(listing)
}

/// Has the index take over what changed about files whose contents are the same, such as their
/// times, so that they are not listed as changed. Returns those files.
fn refresh_file_times(
    git: &WorkspaceGit,
    index: &IndexFile,
) -> Result<Vec<WorkspacePath>, StoreError> {
    let failed = |reason: &str| StoreError::Failed {
        problem: format!("comparing the workspace failed: {reason}"),
    };
    let command = git.command().map(|mut command| {
        // Git ends with 1 when a file did change, which is what the listing is for.
        command.args(["update-index", "-q", "--refresh"]);
        command
    });
    let ended = command
        .and_then(|mut command| command.output())
        .map_err(|error| failed(&error.to_string()))?;
    match ended.status.code() {
        Some(0 | 1) => {}
        _ => return Err(failed(String::from_utf8_lossy(&ended.stderr).trim())),
    }
    let refreshed =
        IndexFile::read(git.store_git().store()).map_err(|error| failed(&error.to_string()))?;
    let touched = refreshed.touched_since(index);
    Ok(touched.filter_map(WorkspacePath::new).collect())
}

/// Splits what an ignore rule names into files and folders.
///
/// Git lists a folder that a rule names once, and nothing below it. It also lists a folder
/// that no rule names when everything in it is ignored, followed by what is in it.
fn sort_ignored(mut ignored: Vec<Vec<u8>>, listing: &mut Listing) {
    ignored.sort();
    let mut names = ignored.iter().peekable();
    while let Some(name) = names.next() {
        match name.strip_suffix(b"/") {
            None => listing
                .ignored_files
                .extend(WorkspacePath::new(name.clone())),
            Some(_) if names.peek().is_some_and(|next| next.starts_with(name)) => {}
            Some(folder) => listing.ignored_folders.extend(WorkspacePath::new(folder)),
        }
    }
}

/// What one listing printed.
#[derive(Debug, Default)]
struct Printed {
    /// The names, a folder's with a `/` at its end.
    names: Vec<Vec<u8>>,
    /// The folders git warned that it could not open.
    unreadable: Vec<Vec<u8>>,
}

/// Runs `git ls-files` with `what`.
fn listed(command: io::Result<Command>, what: &[&str]) -> Result<Printed, StoreError> {
    let failed = |reason: String| StoreError::Failed {
        problem: format!("listing the workspace failed: {reason}"),
    };
    let ended = command
        .and_then(|mut command| command.args(["ls-files", "-z"]).args(what).output())
        .map_err(|error| failed(error.to_string()))?;
    if !ended.status.success() {
        let said = String::from_utf8_lossy(&ended.stderr).trim().to_owned();
        return Err(failed(said));
    }
    let names = ended.stdout.split(|&byte| byte == 0);
    let warnings = ended.stderr.split(|&byte| byte == b'\n');
    Ok(Printed {
        names: names
            .filter(|name| !name.is_empty())
            .map(<[u8]>::to_vec)
            .collect(),
        unreadable: warnings
            .filter_map(unreadable_folder)
            .map(<[u8]>::to_vec)
            .collect(),
    })
}

/// The folder in git's warning that it could not open one.
fn unreadable_folder(warning: &[u8]) -> Option<&[u8]> {
    let named = warning.strip_prefix(b"warning: could not open directory '")?;
    let end = named.windows(3).rposition(|three| three == b"/':")?;
    Some(&named[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_git_could_not_open_is_read_from_its_warning() {
        let warning = b"warning: could not open directory 'app/d'x/': Permission denied";
        assert_eq!(unreadable_folder(warning), Some(&b"app/d'x"[..]));
        assert_eq!(unreadable_folder(b"warning: something else"), None);
    }

    #[test]
    fn a_folder_is_ignored_only_when_git_did_not_look_into_it() {
        let names = [
            "deep/",
            "deep/er/",
            "deep/er/z.env",
            "mix/e.env",
            "out/",
            "out-2/",
            "wrap/",
            "wrap/node_modules/",
        ];
        let mut listing = Listing::default();
        sort_ignored(
            names.map(|name| name.as_bytes().to_vec()).to_vec(),
            &mut listing,
        );
        let path = |text: &str| WorkspacePath::new(text).unwrap();
        assert_eq!(
            listing.ignored_files,
            ["deep/er/z.env", "mix/e.env"].map(path)
        );
        assert_eq!(
            listing.ignored_folders,
            ["out-2", "out", "wrap/node_modules"].map(path)
        );
    }
}
