//! Finds the folders that Git would take for a repository's own, wherever a command may write.
//!
//! Such a folder is mostly called `.git`, but a file or a link can lead Git to one with any name.
//! What such a lead says can mean another place to Git than it does here, as a path through
//! `/proc/self/cwd` does. So this follows none of them: it looks in every folder a command may
//! write, and goes by what is in it.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, FileType, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::resume_unwind;
use std::path::{Component, Path, PathBuf};
use std::thread::{self, available_parallelism};

use super::WatchedPlaces;
use super::state::read_plain_file;

pub(crate) const GIT_FOLDER: &str = ".git";

/// The file that points Git at the folder with the settings and hooks that worktrees share.
const COMMON_FOLDER_FILE: &str = "commondir";

/// What the text of a `.git` file starts with.
pub(crate) const POINTER_START: &str = "gitdir: ";

const HEAD: &str = "HEAD";
const OBJECTS: &str = "objects";
const REFS: &str = "refs";

/// The most threads that look in folders at the same time. More hardly help.
const MOST_THREADS: usize = 8;

/// The fewest folders for which a thread is started.
const WORTH_A_THREAD: usize = 64;

/// A folder's identity on its disk, which it keeps when it is moved there.
pub(crate) type FolderId = (u64, u64);

/// A folder that Git would read settings and hooks from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitFolder {
    pub(crate) path: PathBuf,
    pub(crate) id: FolderId,
}

/// What a search found.
#[derive(Debug, Default)]
pub(crate) struct Search {
    /// Every folder with settings and hooks that a command can write.
    pub(crate) folders: Vec<GitFolder>,
    /// The folders whose names can't be read, so nobody knows what is in them.
    pub(crate) unlisted: Vec<PathBuf>,
}

/// Searches the workspace, which is the current folder, and the other places of `places`. The
/// workspace's own `.git` is searched and not listed, since the sandbox closes its settings.
///
/// The session's own folders are searched only when something found leads there or nobody can say
/// where it leads. A command makes repositories of its own there, which the user has no use for.
/// A folder that can't be listed for want of permission is opened to its owner for the moment.
pub(crate) fn search(workspace: &Path, places: &WatchedPlaces) -> io::Result<Search> {
    let workspace = workspace.canonicalize()?;
    let mut first = places.also_searched.clone();
    first.push(workspace.clone());
    // One that lies in a closed folder is not reached on the way down.
    let is_searched = |folder: &Path| {
        let is_cut_off = |around: &Path| {
            let mut closed = places.closed.iter();
            closed.any(|closed| closed.starts_with(around) && folder.starts_with(closed))
        };
        let mut around = first.iter();
        around.any(|around| folder.starts_with(around) && !is_cut_off(around))
    };
    let later: Vec<PathBuf> = places
        .writable
        .iter()
        .filter(|folder| !is_searched(folder))
        .cloned()
        .collect();
    let looked_for = LookedFor {
        closed: places.closed.iter().cloned().collect(),
        later: &later,
    };
    let mut seen = look_down(first, &looked_for);
    if seen.leads_on {
        seen.add(look_down(later.clone(), &looked_for));
    }
    let own = fs::symlink_metadata(workspace.join(GIT_FOLDER));
    let mut ids: BTreeSet<FolderId> = own.iter().filter(|own| own.is_dir()).map(id_of).collect();
    let mut folders = Vec::new();
    for path in seen.git_folders {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        let id = id_of(&metadata);
        if places.can_be_written(&path) && ids.insert(id) {
            folders.push(GitFolder { path, id });
        }
    }
    Ok(Search {
        folders,
        unlisted: seen.unlisted,
    })
}

/// Whether `folder` is what Git could take for a repository's own.
pub(crate) fn is_git_folder(folder: &Path) -> bool {
    names_in(folder).is_ok_and(|names| looks_like_git_folder(&names))
}

/// What a search goes by.
struct LookedFor<'a> {
    /// The folders that no command can write, which are not searched.
    closed: BTreeSet<PathBuf>,
    /// The folders that are searched only when something leads there.
    later: &'a [PathBuf],
}

/// What was seen in some folders.
#[derive(Default)]
struct Seen {
    git_folders: Vec<PathBuf>,
    unlisted: Vec<PathBuf>,
    /// Whether something in them can lead Git to a folder that is searched only then.
    leads_on: bool,
    /// The folders in them that are to be looked in next.
    folders: Vec<PathBuf>,
}

/// Looks in `folders` and in all that is below them.
fn look_down(folders: Vec<PathBuf>, looked_for: &LookedFor<'_>) -> Seen {
    let mut all = Seen::default();
    let mut depth = folders;
    // Folder by folder down the tree, so that several threads share each depth.
    while !depth.is_empty() {
        let mut seen = look_in_all(&depth, looked_for);
        depth = std::mem::take(&mut seen.folders);
        all.add(seen);
    }
    all
}

/// Looks in all of `folders`, on several threads when there are many.
fn look_in_all(folders: &[PathBuf], looked_for: &LookedFor<'_>) -> Seen {
    let threads = available_parallelism().map_or(1, usize::from);
    let share = folders.len().div_ceil(threads.min(MOST_THREADS));
    let look = |folders: &[PathBuf]| {
        let mut seen = Seen::default();
        for folder in folders {
            seen.look_in(folder, looked_for);
        }
        seen
    };
    if share < WORTH_A_THREAD {
        return look(folders);
    }
    thread::scope(|scope| {
        let looks: Vec<_> = folders
            .chunks(share)
            .map(|folders| scope.spawn(move || look(folders)))
            .collect();
        looks.into_iter().fold(Seen::default(), |mut all, part| {
            all.add(part.join().unwrap_or_else(|panic| resume_unwind(panic)));
            all
        })
    })
}

impl Seen {
    fn add(&mut self, other: Seen) {
        self.git_folders.extend(other.git_folders);
        self.unlisted.extend(other.unlisted);
        self.leads_on |= other.leads_on;
        self.folders.extend(other.folders);
    }

    fn look_in(&mut self, folder: &Path, looked_for: &LookedFor<'_>) {
        let names = match names_in(folder) {
            Ok(names) => names,
            // It is gone, so it holds nothing.
            Err(error) if is_absence(&error) => return,
            Err(_) => {
                self.unlisted.push(folder.to_owned());
                return;
            }
        };
        if looks_like_git_folder(&names) {
            self.git_folders.push(folder.to_owned());
        }
        for entry in names {
            let path = folder.join(&entry.name);
            if entry.kind.is_dir() {
                if !looked_for.closed.contains(&path) {
                    self.folders.push(path);
                }
            } else if !self.leads_on {
                self.leads_on = looked_for.leads_on(folder, &path, &entry);
            }
        }
    }
}

impl LookedFor<'_> {
    /// Whether `path`, which is no folder and is `entry` in `folder`, can lead Git to one that is
    /// searched only then.
    fn leads_on(&self, folder: &Path, path: &Path, entry: &Entry) -> bool {
        if self.later.is_empty() {
            return false;
        }
        let named = if entry.kind.is_symlink() {
            fs::read_link(path).ok()
        } else if is_git_name(&entry.name) {
            named_in(path, POINTER_START)
        } else if entry.name.eq_ignore_ascii_case(COMMON_FOLDER_FILE) {
            named_in(path, "")
        } else {
            return false;
        };
        let Some(way) = named.map(|named| folder.join(named)) else {
            return true;
        };
        if is_of_the_reader(&way) {
            return true;
        }
        let Ok(real) = way.canonicalize() else {
            return true;
        };
        let mut later = self.later.iter();
        // The way can go through one of them and on by a link in it, which can say anything.
        later.any(|later| later.starts_with(&real) || goes_through(&way, later))
    }
}

/// Whether one of the folders on `way`, or its end, lies in `folder`.
fn goes_through(way: &Path, folder: &Path) -> bool {
    way.ancestors()
        .filter_map(|step| step.canonicalize().ok())
        .any(|real| real.starts_with(folder))
}

/// Whether `path` can be another place for each program that reads it, or for one outside the
/// sandbox.
fn is_of_the_reader(path: &Path) -> bool {
    path.components().any(|part| match part {
        Component::Normal(name) => ["proc", "dev"]
            .iter()
            .any(|own| name.eq_ignore_ascii_case(own)),
        _ => false,
    })
}

/// The path that the pointer file at `file` names after `start`. None when it can't be read for
/// certain.
pub(crate) fn named_in(file: &Path, start: &str) -> Option<PathBuf> {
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

fn id_of(metadata: &Metadata) -> FolderId {
    (metadata.dev(), metadata.ino())
}

/// Something in a folder.
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) kind: FileType,
}

/// Whether Git could take a folder that holds `names` for a repository's own, or for the part of
/// one that worktrees share. It asks for more, and a command can add that later.
fn looks_like_git_folder(names: &[Entry]) -> bool {
    let holds = |name: &str| names.iter().any(|entry| is_name(&entry.name, name));
    let head = holds(HEAD);
    (head && (holds(OBJECTS) || holds(COMMON_FOLDER_FILE))) || (holds(OBJECTS) && holds(REFS))
}

/// Whether a disk that takes capitals for small letters could find `name` when Git asks for `.git`.
pub(crate) fn is_git_name(name: &OsStr) -> bool {
    is_name(name, GIT_FOLDER)
}

fn is_name(name: &OsStr, wanted: &str) -> bool {
    name.eq_ignore_ascii_case(wanted)
}

/// Whether there is nothing to list, rather than something that nobody can.
pub(crate) fn is_absence(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// What is in `folder`, also when its owner may only enter it.
pub(crate) fn names_in(folder: &Path) -> io::Result<Vec<Entry>> {
    match list(folder) {
        // Git can enter a folder that nobody may list.
        Err(error) if error.kind() == ErrorKind::PermissionDenied => {
            let mode = fs::symlink_metadata(folder)?.permissions().mode();
            fs::set_permissions(folder, Permissions::from_mode(mode | 0o700))?;
            let names = list(folder);
            fs::set_permissions(folder, Permissions::from_mode(mode))?;
            names
        }
        listed => listed,
    }
}

fn list(folder: &Path) -> io::Result<Vec<Entry>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        names.push(Entry {
            kind: entry.file_type()?,
            name: entry.file_name(),
        });
    }
    add_names_of_git(folder, &mut names);
    Ok(names)
}

/// Adds to `names` the ones of Git that the disk finds in `folder` under another spelling. A Mac's
/// disk takes some letters for others, as `ſ` for `s`.
fn add_names_of_git(folder: &Path, names: &mut Vec<Entry>) {
    if names.iter().all(|entry| entry.name.is_ascii()) {
        return;
    }
    for name in [GIT_FOLDER, HEAD, OBJECTS, REFS, COMMON_FOLDER_FILE] {
        if names.iter().any(|entry| is_name(&entry.name, name)) {
            continue;
        }
        if let Ok(metadata) = fs::symlink_metadata(folder.join(name)) {
            names.push(Entry {
                name: name.into(),
                kind: metadata.file_type(),
            });
        }
    }
}
