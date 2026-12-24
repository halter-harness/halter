//! Says where the files and links that Git follows out of a folder lead, and whether that place is
//! one that a later checkout or a commit could turn against the user.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};

use super::WatchedPlaces;
use super::folders::{COMMON_FOLDER_FILE, is_git_folder, is_git_name, names_in};
use super::settings::SETTINGS_FILES;
use super::state::{HOOKS, read_plain_file};

/// What the text of a `.git` file starts with.
const POINTER_START: &str = "gitdir: ";

/// The folder in a repository's own that holds only what Git names by its contents.
const OBJECTS: &str = "objects";

/// Whether Git may follow `lead`, a `.git` that is no folder or a `commondir`.
///
/// It may when it leads into a folder called `.git`, since no checkout writes in one, or to where no
/// command can write. Anywhere else, a branch that holds a whole repository's folder can put its
/// settings there when the user checks it out, long after the command.
pub(crate) fn may_be_followed(lead: &Path, places: &WatchedPlaces) -> bool {
    // Git takes an empty file for none.
    if fs::symlink_metadata(lead).is_ok_and(|found| found.is_file() && found.len() == 0) {
        return true;
    }
    if is_link_to_a_file(lead) {
        return false;
    }
    way_of(lead)
        .and_then(|way| end_of(&way, places))
        .is_some_and(|end| end.iter().any(is_git_name) || !places.can_be_written(&end))
}

/// Whether `lead` is a link to a file. Git goes on from there by what the file says.
pub(crate) fn is_link_to_a_file(lead: &Path) -> bool {
    let is_link = fs::symlink_metadata(lead).is_ok_and(|found| found.is_symlink());
    is_link && fs::metadata(lead).is_ok_and(|end| !end.is_dir())
}

/// Where `lead` ends, for a comparison: none when that can change or can't be said.
pub(crate) fn end_of_lead(lead: &Path, places: &WatchedPlaces) -> Option<PathBuf> {
    let end = way_of(lead).and_then(|way| end_of(&way, places));
    end.filter(|_| !is_link_to_a_file(lead))
}

/// The path that `lead` names, taken from its folder. None when it can't be read for certain.
pub(crate) fn way_of(lead: &Path) -> Option<PathBuf> {
    let is_link = fs::symlink_metadata(lead).ok()?.is_symlink();
    let named = if is_link {
        fs::read_link(lead).ok()?
    } else if lead.file_name().is_some_and(is_git_name) {
        named_in(lead, POINTER_START)?
    } else {
        named_in(lead, "")?
    };
    Some(lead.parent()?.join(named))
}

/// The path that the pointer file at `file` names after `start`. None when it can't be read for
/// certain.
fn named_in(file: &Path, start: &str) -> Option<PathBuf> {
    let text = read_plain_file(file).ok()?;
    let named = text.strip_prefix(start.as_bytes())?;
    let end = named
        .iter()
        .rposition(|byte| !b"\r\n".contains(byte))
        .map_or(0, |last| last + 1);
    let named = &named[..end];
    // Git takes the name up to the first NUL.
    let is_plain = !named.is_empty() && !named.contains(&0);
    is_plain.then(|| OsString::from_vec(named.to_vec()).into())
}

/// Where `way`, an absolute path, ends for every program, also when nothing is there yet. None when
/// that can change, as through a link that a command can write, or is another place for each
/// program.
pub(crate) fn end_of(way: &Path, places: &WatchedPlaces) -> Option<PathBuf> {
    let mut end = PathBuf::new();
    for part in way.components() {
        match part {
            Component::ParentDir => {
                end.pop();
            }
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                end.push(part);
                if is_of_the_reader(&end) {
                    return None;
                }
                if fs::symlink_metadata(&end).is_ok_and(|found| found.is_symlink()) {
                    if places.can_be_written(&end) {
                        return None;
                    }
                    end = end.canonicalize().ok()?;
                }
            }
        }
    }
    Some(end)
}

/// Whether one of the steps on `way` is in a folder that is another one for each program that asks,
/// or for one outside the sandbox.
pub(crate) fn passes_the_reader(way: &Path) -> bool {
    let mut step = PathBuf::new();
    way.components().any(|part| {
        if part == Component::ParentDir {
            step.pop();
        } else {
            step.push(part);
        }
        is_of_the_reader(&step)
    })
}

fn is_of_the_reader(path: &Path) -> bool {
    let first = path.components().find_map(|part| match part {
        Component::Normal(name) => Some(name),
        _ => None,
    });
    first.is_some_and(|first| {
        ["proc", "dev"]
            .iter()
            .any(|own| first.eq_ignore_ascii_case(own))
    })
}

/// Whether `value`, the worktree that the repository in `git` names, is the folder whose `.git` file
/// leads to that repository, as for a submodule. Files of any other folder are not the repository's
/// to write: a checkout could put a hook in another repository, or replace a file elsewhere.
pub(crate) fn is_own_worktree(git: &Path, value: &str, places: &WatchedPlaces) -> bool {
    // Git reads more in these signs than the text they stand in.
    if value.contains(['"', '\\', '#', ';']) {
        return false;
    }
    let Some(worktree) = end_of(&git.join(value), places) else {
        return false;
    };
    let pointer = worktree.join(super::folders::GIT_FOLDER);
    let is_file = fs::symlink_metadata(&pointer).is_ok_and(|found| found.is_file());
    let leads_here = way_of(&pointer)
        .and_then(|way| end_of(&way, places))
        .is_some_and(|end| end == git);
    is_file && leads_here && !worktree.ancestors().any(is_git_folder)
}

/// A link in a repository's own folder, by its path in there and what it says.
pub(crate) type LinkIn = (OsString, OsString);

/// The links in the repository's own folder `git` through which Git could write into a file that is
/// not the repository's. A commit puts the names of its author and its branch, which a command can
/// choose, at the end of the files in `logs`, wherever a link there leads.
///
/// The settings and the hooks are not in it. A link to the same place in another repository's
/// folder is not either: that is how worktrees were made before Git had them.
pub(crate) fn links_out(git: &Path, places: &WatchedPlaces) -> Vec<LinkIn> {
    let mut links = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        // What can't be listed is told by the search.
        for entry in names_in(&git.join(&folder)).unwrap_or_default() {
            let path = folder.join(&entry.name);
            if entry.kind.is_dir() {
                let whole = git.join(&path);
                let is_searched = path != Path::new(OBJECTS) && !places.closed.contains(&whole);
                if is_searched && !is_git_folder(&whole) {
                    folders.push(path);
                }
            } else if entry.kind.is_symlink() && !is_looked_at_elsewhere(&path) {
                let Ok(said) = fs::read_link(git.join(&path)) else {
                    continue;
                };
                if !stays_in_a_repository(git, &path, &said, places) {
                    links.push((path.into_os_string(), said.into_os_string()));
                }
            }
        }
    }
    links
}

fn is_looked_at_elsewhere(path: &Path) -> bool {
    let is = |name: &str| path.as_os_str().eq_ignore_ascii_case(name);
    SETTINGS_FILES.iter().any(|name| is(name))
        || is(HOOKS)
        || path.starts_with(HOOKS)
        || is(COMMON_FOLDER_FILE)
}

/// Whether the link `path` in the folder `git`, which says `said`, leads to the file with the same
/// use in a repository's own folder.
fn stays_in_a_repository(git: &Path, path: &Path, said: &Path, places: &WatchedPlaces) -> bool {
    // An old Git keeps the name of the branch as a link.
    if path == Path::new("HEAD") && said.starts_with("refs") && !said.iter().any(is_parent) {
        return true;
    }
    let folder = path
        .parent()
        .map_or(git.to_owned(), |folder| git.join(folder));
    let Some(end) = end_of(&folder.join(said), places) else {
        return false;
    };
    let mut around = end.ancestors().skip(path.iter().count());
    end.ends_with(path) && around.next().is_some_and(is_git_folder)
}

fn is_parent(part: &OsStr) -> bool {
    part == ".."
}
