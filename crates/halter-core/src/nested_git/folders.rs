//! Finds the folders that Git would take for a repository's own, wherever a command may write.
//!
//! Such a folder is mostly called `.git`, and a file of that name can lead to one with any name.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::thread::{self, available_parallelism};

use super::WatchedPlaces;
use super::state::read_plain_file;

const GIT_FOLDER: &str = ".git";

/// The file that points Git at the folder with the settings and hooks that worktrees share.
const COMMON_FOLDER_FILE: &str = "commondir";

/// The folders in a repository's own that hold those of its submodules and linked worktrees.
const HOLD_MORE: [&str; 2] = ["modules", "worktrees"];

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

/// Every folder with settings and hooks in the workspace, which is the current folder, and in the
/// other places of `places`. The workspace's own `.git` is left out, since the sandbox closes it.
///
/// A link is followed when it leads to another folder that commands may write. A folder that can't
/// be listed for want of permission is opened to its owner for the moment.
pub(crate) fn git_folders(workspace: &Path, places: &WatchedPlaces) -> Vec<GitFolder> {
    let own = fs::symlink_metadata(workspace.join(GIT_FOLDER)).ok();
    let mut found = Found {
        places,
        seen: own.iter().filter(|own| own.is_dir()).map(id_of).collect(),
        folders: Vec::new(),
        searched: Vec::new(),
    };
    // Folder by folder down the tree, so that several threads share each depth.
    let mut depth: Vec<PathBuf> = places.also_searched.clone();
    depth.push(workspace.to_owned());
    let real = depth.iter().filter_map(|folder| folder.canonicalize().ok());
    found.searched = real.collect();
    while !depth.is_empty() {
        let seen = look_in_all(&depth, workspace);
        depth = seen.folders;
        for lead in seen.leads {
            match lead {
                Lead::Folder(path) => found.add(path),
                Lead::Pointer { dot_git, folder } => found.add_named_by(&dot_git, &folder),
                Lead::Link(link) => depth.extend(found.new_folder_behind(&link)),
            }
        }
    }
    found.folders
}

/// What leads to a repository's own folder.
enum Lead {
    /// It is the folder itself.
    Folder(PathBuf),
    /// It is the `.git` in `folder` that is a file or a link.
    Pointer { dot_git: PathBuf, folder: PathBuf },
    /// It is a link, which can lead to a folder that holds one.
    Link(PathBuf),
}

/// What was seen in some folders.
#[derive(Default)]
struct Seen {
    leads: Vec<Lead>,
    /// The folders in them that are to be looked in next.
    folders: Vec<PathBuf>,
}

/// Looks in all of `folders`, on several threads when there are many.
fn look_in_all(folders: &[PathBuf], workspace: &Path) -> Seen {
    let threads = available_parallelism().map_or(1, usize::from);
    let share = folders.len().div_ceil(threads.min(MOST_THREADS));
    let look = |folders: &[PathBuf]| {
        let mut seen = Seen::default();
        for folder in folders {
            seen.look_in(folder, workspace);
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
            let part = part.join().unwrap_or_else(|panic| resume_unwind(panic));
            all.leads.extend(part.leads);
            all.folders.extend(part.folders);
            all
        })
    })
}

impl Seen {
    fn look_in(&mut self, folder: &Path, workspace: &Path) {
        // A folder that is gone or out of reach holds nothing that a command made.
        let Ok(names) = names_in(folder) else {
            return;
        };
        if looks_like_git_folder(&names) {
            self.leads.push(Lead::Folder(folder.to_owned()));
            // Git takes no path through a `.git` for a part of a project, so no more than these
            // can count. A folder with another name can hold more of the project.
            if folder.file_name().is_some_and(is_git_name) {
                let more = HOLD_MORE.iter().map(|name| folder.join(name));
                self.folders.extend(more);
                return;
            }
        }
        for entry in names {
            let is_git = is_git_name(&entry.name);
            if is_git && entry.is_folder && folder == workspace {
                continue;
            }
            if entry.is_folder {
                self.folders.push(folder.join(&entry.name));
            } else if entry.is_link && !is_git {
                self.leads.push(Lead::Link(folder.join(&entry.name)));
            } else if is_git {
                self.leads.push(Lead::Pointer {
                    dot_git: folder.join(&entry.name),
                    folder: folder.to_owned(),
                });
            }
        }
    }
}

/// Whether a disk that takes capitals for small letters could find `name` when Git asks for `.git`.
pub(crate) fn is_git_name(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(GIT_FOLDER)
}

fn id_of(metadata: &Metadata) -> FolderId {
    (metadata.dev(), metadata.ino())
}

struct Found<'a> {
    places: &'a WatchedPlaces,
    seen: BTreeSet<FolderId>,
    folders: Vec<GitFolder>,
    /// The real paths of the folders that are searched with all that is in them.
    searched: Vec<PathBuf>,
}

impl Found<'_> {
    /// Adds the folder at `path`, and the one that its `commondir` file names.
    fn add(&mut self, path: PathBuf) {
        let mut next = Some(path);
        while let Some(path) = next.take() {
            let Ok(metadata) = fs::metadata(&path) else {
                return;
            };
            let id = id_of(&metadata);
            if !metadata.is_dir() || !self.seen.insert(id) {
                return;
            }
            next = pointed_at(&path.join(COMMON_FOLDER_FILE), "", &path)
                .and_then(|named| self.in_reach(&named));
            self.folders.push(GitFolder { path, id });
        }
    }

    /// Adds the folder that `dot_git`, a `.git` in `folder` that is a file or a link, leads to.
    fn add_named_by(&mut self, dot_git: &Path, folder: &Path) {
        let named = pointed_at(dot_git, "gitdir: ", folder);
        if let Some(real) = self.in_reach(&named.unwrap_or_else(|| dot_git.to_owned())) {
            self.add(real);
        }
    }

    /// The folder that `link` leads to, when it is not searched yet and a command can write there.
    fn new_folder_behind(&mut self, link: &Path) -> Option<PathBuf> {
        let real = self.in_reach(link)?;
        // A search does not go into a `.git`, and a link can lead to a project in there.
        let is_searched = self.searched.iter().any(|folder| {
            let inside = real.strip_prefix(folder);
            inside.is_ok_and(|inside| !inside.iter().any(is_git_name))
        });
        if is_searched || !real.is_dir() {
            return None;
        }
        self.searched.push(real.clone());
        Some(real)
    }

    /// The real path of `path` when a command can write there. What lies elsewhere is the user's.
    fn in_reach(&self, path: &Path) -> Option<PathBuf> {
        let real = path.canonicalize().ok()?;
        // The deepest of the folders around it decides, as Halter's home is closed and the
        // session's folders in it are not.
        let depth_in = |folders: &[PathBuf]| {
            let around = folders.iter().filter(|folder| real.starts_with(folder));
            around.map(|folder| folder.iter().count()).max()
        };
        (depth_in(&self.places.writable) > depth_in(&self.places.closed)).then_some(real)
    }
}

/// The path that the pointer file at `file` names after `start`, taken from `folder`.
fn pointed_at(file: &Path, start: &str, folder: &Path) -> Option<PathBuf> {
    let mut named = read_plain_file(file).ok()?;
    named.drain(..named.starts_with(start.as_bytes()).then_some(start.len())?);
    // Git takes the name up to the first NUL.
    if let Some(end) = named.iter().position(|&byte| byte == 0) {
        named.truncate(end);
    }
    while named.last().is_some_and(|byte| b"\r\n".contains(byte)) {
        named.pop();
    }
    (!named.is_empty()).then(|| folder.join(OsString::from_vec(named)))
}

/// Something in a folder.
pub(crate) struct Entry {
    pub(crate) name: OsString,
    pub(crate) is_folder: bool,
    is_link: bool,
}

/// Whether Git could take a folder that holds `names` for a repository's own. It asks for more, and
/// a command can add that later.
fn looks_like_git_folder(names: &[Entry]) -> bool {
    let holds = |name: &str| {
        names
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(name))
    };
    holds("HEAD") && (holds("objects") || holds(COMMON_FOLDER_FILE))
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
    fs::read_dir(folder)?
        .map(|entry| {
            let entry = entry?;
            let kind = entry.file_type()?;
            Ok(Entry {
                is_folder: kind.is_dir(),
                is_link: kind.is_symlink(),
                name: entry.file_name(),
            })
        })
        .collect()
}
