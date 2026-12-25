//! Finds the folders that Git would take for a repository's own, wherever a command may write.
//!
//! Such a folder is mostly called `.git`, but a file or a link can lead Git to one with any name.
//! What such a lead says can mean another place to Git than it does here, as a path through
//! `/proc/self/cwd` does. So a search follows none of them: it looks in every folder a command may
//! write, and goes by what is in it.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::thread::{self, available_parallelism};
use std::time::SystemTime;

use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, statat};

use super::WatchedPlaces;
use super::known_folders::{KnownFolder, KnownFolders};
use super::leads::{end_of, is_link_to_a_file, passes_the_reader, way_of};
use super::search_memory::{SearchMemory, Since};
use super::settings::{SETTINGS_FILES, can_name_a_folder};
use super::state::read_plain_file;
use crate::workspace_path::WorkspacePath;

pub(crate) const GIT_FOLDER: &str = ".git";

/// The file that points Git at the folder with the settings and hooks that worktrees share.
pub(crate) const COMMON_FOLDER_FILE: &str = "commondir";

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
    /// The workspace's own `.git` when it is a folder.
    pub(crate) own: Option<PathBuf>,
    /// Every `.git` that is no folder, and every `commondir`, that a command can write.
    pub(crate) leads: Vec<PathBuf>,
    /// Every folder with settings and hooks that a command can write.
    pub(crate) folders: Vec<GitFolder>,
    /// The folders whose names can't be read, so nobody knows what is in them.
    pub(crate) unlisted: Vec<PathBuf>,
    /// What the next search can go on from. None when that one has to look everywhere, since what it
    /// would be told of changes can miss some.
    pub(crate) memory: Option<SearchMemory>,
    /// Every link in the workspace, after a search that looked everywhere.
    pub(crate) links: Option<Vec<WorkspacePath>>,
    /// The folders that the next search need not read again while they are as they are.
    pub(crate) known: Vec<KnownFolder>,
}

/// Searches the workspace, which is the current folder, and the other places of `places`. The
/// workspace's own `.git` is searched and not listed, since the sandbox closes its settings.
///
/// The session's own folders are searched only when something found leads there or nobody can say
/// where it leads. A repository's address counts too, since a push starts the hooks of one there. A
/// command makes repositories of its own there, which the user has no use for.
/// A folder that can't be listed for want of permission is opened to its owner for the moment.
///
/// After an earlier search, `since` has what changed since then. Then this one looks only there,
/// and still finds all that a whole search would. It is a whole one when it can't be sure of that.
/// Either kind reads none of the `known` folders again that are as they were. `now` is the time when
/// it begins.
pub(crate) fn search(
    workspace: &Path,
    places: &WatchedPlaces,
    since: Option<&Since>,
    known: Vec<KnownFolder>,
    now: SystemTime,
) -> io::Result<Search> {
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
        workspace: &workspace,
        closed: places.closed.iter().cloned().collect(),
        later: &later,
        known: KnownFolders::new(known),
        now,
    };
    let again = since.and_then(|since| since.look_again(&workspace, &looked_for));
    let is_whole = again.is_none();
    let mut seen = again.unwrap_or_else(|| look_down(first, &looked_for));
    // Nobody tells of a change in the other folders, or of one to a link in a folder with Git's name.
    let is_in_git = |link: &PathBuf| {
        let folder = link
            .parent()
            .and_then(|folder| folder.strip_prefix(&workspace).ok());
        folder.is_some_and(|folder| folder.iter().any(is_git_name))
    };
    let is_told =
        places.also_searched.is_empty() && !seen.is_unsure && !seen.links.iter().any(is_in_git);
    let memory = is_told.then(|| SearchMemory::of(&seen));
    let links = seen.links.iter();
    let links = is_whole.then(|| {
        links
            .filter_map(|link| WorkspacePath::of(link, &workspace))
            .collect()
    });
    let names_a_folder = |git: &PathBuf| {
        let settings = SETTINGS_FILES.map(|name| read_plain_file(&git.join(name)));
        settings.iter().any(|settings| match settings {
            Ok(text) => can_name_a_folder(text),
            Err(error) => !is_absence(error),
        })
    };
    // What worktrees share needs no `HEAD` of its own.
    for lead in &seen.leads {
        if lead
            .file_name()
            .is_some_and(|name| name == COMMON_FOLDER_FILE)
            && let Some(end) = way_of(lead).and_then(|way| end_of(&way, places))
        {
            seen.git_folders.push(end);
        }
    }
    let is_led_on = seen.led_on_by.is_some() || seen.git_folders.iter().any(names_a_folder);
    if !later.is_empty() && is_led_on {
        seen.add(look_down(later.clone(), &looked_for));
    }
    let own = workspace.join(GIT_FOLDER);
    let own_folder = fs::symlink_metadata(&own).ok().filter(Metadata::is_dir);
    let mut ids: BTreeSet<FolderId> = own_folder.iter().map(id_of).collect();
    let mut folders = Vec::new();
    for path in seen.git_folders {
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        let id = id_of(&metadata);
        if metadata.is_dir() && places.can_be_written(&path) && ids.insert(id) {
            folders.push(GitFolder { path, id });
        }
    }
    seen.leads.retain(|lead| places.can_be_written(lead));
    Ok(Search {
        own: own_folder.map(|_| own),
        leads: seen.leads,
        folders,
        unlisted: seen.unlisted,
        memory,
        links,
        known: seen.known,
    })
}

/// Whether `folder` is what Git could take for a repository's own.
pub(crate) fn is_git_folder(folder: &Path) -> bool {
    names_in(folder).is_ok_and(|names| looks_like_git_folder(&names))
}

/// What a search goes by.
pub(super) struct LookedFor<'a> {
    workspace: &'a Path,
    /// The folders that no command can write, which are not searched.
    pub(super) closed: BTreeSet<PathBuf>,
    /// The folders that are searched only when something leads there.
    later: &'a [PathBuf],
    /// The folders that need not be read while they are as they were.
    known: KnownFolders,
    /// When the search began.
    now: SystemTime,
}

/// What was seen in some folders.
#[derive(Default)]
pub(super) struct Seen {
    pub(super) leads: Vec<PathBuf>,
    pub(super) git_folders: Vec<PathBuf>,
    /// The folders with Git's own name, whatever is in them.
    pub(super) named_git: Vec<PathBuf>,
    unlisted: Vec<PathBuf>,
    /// Something in them that can lead Git to a folder that is searched only then.
    pub(super) led_on_by: Option<PathBuf>,
    /// The links in them.
    pub(super) links: Vec<PathBuf>,
    /// Whether a folder in them could not be listed, or only after it was opened. Nobody tells of a
    /// change in such a one.
    pub(super) is_unsure: bool,
    /// How many folders were looked in.
    pub(super) looked_in: usize,
    /// How many files and folders were in those.
    pub(super) names: usize,
    /// Those of the folders that the next search need not read again.
    known: Vec<KnownFolder>,
    /// The folders in them that are to be looked in next.
    pub(super) folders: Vec<PathBuf>,
}

/// Looks in `folders` and in all that is below them.
pub(super) fn look_down(folders: Vec<PathBuf>, looked_for: &LookedFor<'_>) -> Seen {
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
    pub(super) fn add(&mut self, other: Seen) {
        self.leads.extend(other.leads);
        self.git_folders.extend(other.git_folders);
        self.unlisted.extend(other.unlisted);
        self.named_git.extend(other.named_git);
        self.led_on_by = self.led_on_by.take().or(other.led_on_by);
        self.links.extend(other.links);
        self.is_unsure |= other.is_unsure;
        self.looked_in += other.looked_in;
        self.names += other.names;
        self.known.extend(other.known);
        self.folders.extend(other.folders);
    }

    pub(super) fn look_in(&mut self, folder: &Path, looked_for: &LookedFor<'_>) {
        self.looked_in += 1;
        if let Some(known) = looked_for.known.unchanged(folder) {
            self.names += known.names();
            let inside = known.folders();
            self.folders
                .extend(inside.filter(|path| !looked_for.closed.contains(path)));
            self.known.push(known.clone());
            return;
        }
        let listed = list(folder);
        let listed = if is_closed_to_its_owner(&listed) {
            self.is_unsure = true;
            names_in(folder)
        } else {
            listed.map(|listed| {
                let known = KnownFolder::of(folder, &listed, looked_for.now);
                self.known.extend(known);
                listed.names
            })
        };
        let names = match listed {
            Ok(names) => names,
            // It is gone, so it holds nothing.
            Err(error) if is_absence(&error) => return,
            Err(_) => {
                self.is_unsure = true;
                self.unlisted.push(folder.to_owned());
                return;
            }
        };
        self.names += names.len();
        let is_git = looks_like_git_folder(&names);
        if is_git {
            self.git_folders.push(folder.to_owned());
        }
        for entry in names {
            let path = folder.join(&entry.name);
            if entry.kind.is_dir() {
                if !looked_for.closed.contains(&path) {
                    if is_git_name(&entry.name) {
                        self.named_git.push(path.clone());
                    }
                    self.folders.push(path);
                }
                continue;
            }
            if entry.kind.is_symlink() {
                self.links.push(path.clone());
            }
            let is_common = is_git && entry.name == COMMON_FOLDER_FILE;
            let is_lead = is_common || entry.name == GIT_FOLDER;
            let can_lead = is_lead || entry.kind.is_symlink();
            if self.led_on_by.is_none() && can_lead && looked_for.leads_on(&path, is_lead) {
                self.led_on_by = Some(path.clone());
            }
            if is_lead {
                self.leads.push(path);
            }
        }
    }
}

impl LookedFor<'_> {
    /// Whether `path` in the workspace is not searched, since no command can write there. A closed
    /// folder with the workspace in it does not count.
    pub(super) fn is_closed(&self, path: &Path) -> bool {
        let inside = path
            .ancestors()
            .take_while(|around| *around != self.workspace);
        inside
            .into_iter()
            .any(|around| self.closed.contains(around))
    }

    /// Whether `lead`, a link or a file that names a folder, can lead Git to a folder that is
    /// searched only then.
    pub(super) fn leads_on(&self, lead: &Path, is_lead: bool) -> bool {
        if self.later.is_empty() {
            return false;
        }
        let Some(way) = way_of(lead) else {
            return true;
        };
        if passes_the_reader(&way) || (is_lead && is_link_to_a_file(lead)) {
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

fn id_of(metadata: &Metadata) -> FolderId {
    (metadata.dev(), metadata.ino())
}

/// Something in a folder.
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) kind: FileType,
}

/// Whether Git could take a folder that holds `names` for a repository's own. It asks for more of
/// what is in them, and a command can add that later.
pub(super) fn looks_like_git_folder(names: &[Entry]) -> bool {
    let holds = |name: &str, is_right: fn(&FileType) -> bool| {
        let mut entries = names.iter();
        entries.any(|entry| entry.name == name && is_right(&entry.kind))
    };
    let folder = |kind: &FileType| !kind.is_file();
    let file = |kind: &FileType| !kind.is_dir();
    holds(HEAD, file)
        && (holds(COMMON_FOLDER_FILE, file) || (holds(OBJECTS, folder) && holds(REFS, folder)))
}

/// Whether a disk that takes capitals for small letters could find `name` when Git asks for `.git`.
pub(crate) fn is_git_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(GIT_FOLDER)
}

/// Whether there is nothing to list, rather than something that nobody can.
pub(crate) fn is_absence(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// What is in `folder`, also when its owner may only enter it.
pub(crate) fn names_in(folder: &Path) -> io::Result<Vec<Entry>> {
    let listed = list(folder);
    // Git can enter a folder that nobody may list.
    if !is_closed_to_its_owner(&listed) {
        return Ok(listed?.names);
    }
    let mode = fs::symlink_metadata(folder)?.permissions().mode();
    fs::set_permissions(folder, Permissions::from_mode(mode | 0o700))?;
    let listed = list(folder);
    fs::set_permissions(folder, Permissions::from_mode(mode))?;
    Ok(listed?.names)
}

fn is_closed_to_its_owner(listed: &io::Result<Listed>) -> bool {
    let error = listed.as_ref().err();
    error.is_some_and(|error| error.kind() == ErrorKind::PermissionDenied)
}

/// A folder with what is in it.
pub(super) struct Listed {
    pub(super) names: Vec<Entry>,
    /// The folder itself. Another one can be at its path by now.
    pub(super) folder: Dir,
}

pub(super) fn list(folder: &Path) -> io::Result<Listed> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut folder = Dir::new(open(folder, flags, Mode::empty())?)?;
    let mut names = Vec::new();
    while let Some(entry) = folder.read() {
        let entry = entry?;
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        if name == "." || name == ".." {
            continue;
        }
        let Some(kind) = kind_of(&folder, name, entry.file_type())? else {
            continue;
        };
        names.push(Entry {
            name: name.to_owned(),
            kind,
        });
    }
    add_names_of_git(&folder, &mut names);
    Ok(Listed { names, folder })
}

/// What `name` is in `folder`, when the disk `told` this with the name. None when it is gone by now,
/// so that the other names in the folder still count.
fn kind_of(folder: &Dir, name: &OsStr, told: FileType) -> io::Result<Option<FileType>> {
    // Not every disk says it with the name.
    if told != FileType::Unknown {
        return Ok(Some(told));
    }
    match kind_in(folder, name) {
        Ok(kind) => Ok(Some(kind)),
        Err(error) if is_absence(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// What `name` is in `folder`, without following a link.
fn kind_in(folder: &Dir, name: &OsStr) -> io::Result<FileType> {
    let about = statat(folder.fd()?, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(FileType::from_raw_mode(about.st_mode))
}

/// Adds to `names` the ones of Git that the disk finds in `folder` under another spelling. A Mac's
/// disk takes capitals for small letters, and some letters for others, as `ſ` for `s`.
fn add_names_of_git(folder: &Dir, names: &mut Vec<Entry>) {
    let has_other_letters = names.iter().any(|entry| !entry.name.is_ascii());
    for name in [GIT_FOLDER, HEAD, OBJECTS, REFS, COMMON_FOLDER_FILE] {
        let is_near = |entry: &Entry| entry.name.eq_ignore_ascii_case(name);
        if names.iter().any(|entry| entry.name == name)
            || !(has_other_letters || names.iter().any(is_near))
        {
            continue;
        }
        if let Ok(kind) = kind_in(folder, name.as_ref()) {
            names.push(Entry {
                name: name.into(),
                kind,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_is_gone_does_not_end_the_list_on_a_disk_that_tells_no_kinds() {
        let folder = list(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap().folder;
        let kind = |name: &str, told| kind_of(&folder, name.as_ref(), told).unwrap();
        assert_eq!(kind("gone", FileType::Unknown), None);
        assert_eq!(kind("src", FileType::Unknown), Some(FileType::Directory));
        assert_eq!(kind("src", FileType::Symlink), Some(FileType::Symlink));
        let too_long = "n".repeat(300);
        assert!(kind_of(&folder, too_long.as_ref(), FileType::Unknown).is_err());
    }
}
