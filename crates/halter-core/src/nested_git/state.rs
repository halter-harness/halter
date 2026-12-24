//! The settings and hooks of the repositories as they stood before a command, and what puts back
//! what it changed about them.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::folders::{FolderId, GitFolder, git_folders, is_git_name, names_in};
use super::settings::without_new_programs;
use super::{GitFinding, GitFindings, WatchedPlaces};

/// The files in a repository's own folder that Git reads settings from.
const SETTINGS_FILES: [&str; 2] = ["config", "config.worktree"];

/// The permission bits of a file that only its owner may read.
const PRIVATE: u32 = 0o600;

/// The permission bits that let somebody run a file.
const RUNS: u32 = 0o111;

const HOOKS: &str = "hooks";

/// The end of the names of the examples that Git puts beside hooks and never runs.
const EXAMPLE_ENDING: &str = ".sample";

/// The most bytes that are read of one file. Settings and hooks are far smaller.
const MOST_BYTES: u64 = 10 << 20;

/// What a file is, as far as it matters for what Git does with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum FileState {
    Missing,
    File {
        bytes: Vec<u8>,
        /// Its permission bits.
        mode: u32,
    },
    /// A link in the hooks, with the path it leads to.
    Link(OsString),
    /// Something that can't be read, by what changes when it does.
    Unread {
        inode: u64,
        size: u64,
        changed: (i64, i64),
    },
}

/// The hooks of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Hooks {
    #[default]
    None,
    /// Each file with its name, in the order of the names.
    Folder(Vec<(OsString, FileState)>),
    /// Another folder, by a link.
    Link(OsString),
}

/// One repository's settings and hooks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Repository {
    // Not a path, since one that is no UTF-8 can't be written as JSON.
    path: OsString,
    id: FolderId,
    settings: [FileState; 2],
    hooks: Hooks,
}

/// The repositories as they stood at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repositories(Vec<Repository>);

impl Repositories {
    /// Looks at every repository that `git_folders` finds from `workspace`, the current folder.
    pub(crate) fn look(workspace: &Path, places: &WatchedPlaces) -> Repositories {
        let folders = git_folders(workspace, places);
        Repositories(folders.iter().map(Repository::read).collect())
    }

    /// Looks again, and takes away what is new since and could start a program. A repository that
    /// was moved meanwhile counts as the same one, and all of one that was made counts as new.
    pub(crate) fn undo_what_is_new(&self, workspace: &Path, places: &WatchedPlaces) -> GitFindings {
        let by_id: BTreeMap<FolderId, &Repository> =
            self.0.iter().map(|old| (old.id, old)).collect();
        let by_path: BTreeMap<&OsString, &Repository> =
            self.0.iter().map(|old| (&old.path, old)).collect();
        let mut findings = GitFindings::default();
        for folder in git_folders(workspace, places) {
            let now = Repository::read(&folder);
            let before = by_id.get(&now.id).or_else(|| by_path.get(&now.path));
            let outcome = now.undo(before.copied());
            let name = name_of(&folder.path, workspace);
            for (names, found) in [
                (outcome.undone, &mut findings.undone),
                (outcome.left, &mut findings.left),
            ] {
                if !names.is_empty() {
                    let folder = name.clone();
                    found.push(GitFinding { folder, names });
                }
            }
        }
        for found in [&mut findings.undone, &mut findings.left] {
            found.sort_by(|one, other| one.folder.cmp(&other.folder));
        }
        findings
    }
}

/// What to call the repository with the folder `git`: the folder it is for, inside `workspace` when
/// it lies there.
fn name_of(git: &Path, workspace: &Path) -> String {
    let folder = match git.parent() {
        Some(parent) if git.file_name().is_some_and(is_git_name) => parent,
        _ => git,
    };
    let real = workspace.canonicalize().unwrap_or_default();
    let inside = folder
        .strip_prefix(workspace)
        .or_else(|_| folder.strip_prefix(&real))
        .unwrap_or(folder);
    if inside.as_os_str().is_empty() {
        return "the project's folder".to_owned();
    }
    inside.to_string_lossy().into_owned()
}

#[derive(Debug, Default)]
struct Outcome {
    undone: Vec<String>,
    left: Vec<String>,
}

impl Outcome {
    fn add(&mut self, names: Vec<String>, done: &io::Result<()>) {
        match done {
            Ok(()) => self.undone.extend(names),
            Err(_) => self.left.extend(names),
        }
    }
}

impl Repository {
    fn read(folder: &GitFolder) -> Repository {
        Repository {
            path: folder.path.clone().into_os_string(),
            id: folder.id,
            settings: SETTINGS_FILES.map(|name| FileState::of_settings(&folder.path.join(name))),
            hooks: Hooks::read(&folder.path.join(HOOKS)),
        }
    }

    /// Takes away what is in this repository and was not in `before`, which is none for a new one.
    fn undo(&self, before: Option<&Repository>) -> Outcome {
        let mut outcome = Outcome::default();
        let path = Path::new(&self.path);
        for (at, name) in SETTINGS_FILES.iter().enumerate() {
            let old = before.map_or(&FileState::Missing, |before| &before.settings[at]);
            let Some(added) = added_settings(old, &self.settings[at]) else {
                continue;
            };
            let done = added.text.map_or_else(
                || Err(ErrorKind::InvalidData.into()),
                |(text, mode)| replace_file(&path.join(name), &text, mode),
            );
            outcome.add(added.removed, &done);
        }
        let no_hooks = Hooks::None;
        let old = before.map_or(&no_hooks, |before| &before.hooks);
        self.hooks.undo(&path.join(HOOKS), old, &mut outcome);
        outcome
    }
}

/// What a command added to a file with settings.
struct Added {
    /// What to put in the file, with its permission bits, or none when nobody knows what it held.
    text: Option<(Vec<u8>, u32)>,
    /// What is not in that text, for a person.
    removed: Vec<String>,
}

/// What a command added when it made the settings `new` out of `old`, if that could start a program.
fn added_settings(old: &FileState, new: &FileState) -> Option<Added> {
    let unreadable = || vec!["a config file that can't be read".to_owned()];
    match (old, new) {
        (_, FileState::Missing | FileState::Link(_)) => None,
        (FileState::Unread { .. }, _) => (old != new).then(|| Added {
            text: None,
            removed: unreadable(),
        }),
        (FileState::File { bytes, mode }, FileState::Unread { .. }) => Some(Added {
            text: Some((bytes.clone(), *mode)),
            removed: unreadable(),
        }),
        (FileState::Missing | FileState::Link(_), FileState::Unread { .. }) => Some(Added {
            text: Some((Vec::new(), PRIVATE)),
            removed: unreadable(),
        }),
        (FileState::File { bytes: old, mode }, FileState::File { bytes, .. }) => {
            without(old, bytes, *mode)
        }
        (FileState::Missing | FileState::Link(_), FileState::File { bytes, mode }) => {
            without(&[], bytes, *mode)
        }
    }
}

fn without(old: &[u8], new: &[u8], mode: u32) -> Option<Added> {
    let cleaned = without_new_programs(old, new)?;
    Some(Added {
        text: Some((cleaned.text, mode)),
        removed: cleaned.removed,
    })
}

impl FileState {
    /// A file with settings. Git follows a link there, so this does too.
    fn of_settings(path: &Path) -> FileState {
        read_with_mode(path).unwrap_or_else(|_| FileState::unread(path))
    }

    fn of_hook(path: &Path) -> FileState {
        match fs::read_link(path) {
            Ok(target) => FileState::Link(target.into_os_string()),
            Err(_) => FileState::of_settings(path),
        }
    }

    /// Whether Git does the same with this hook and with `other`.
    fn runs_as(&self, other: &FileState) -> bool {
        match (self, other) {
            (
                FileState::File { bytes, mode },
                FileState::File {
                    bytes: other,
                    mode: others,
                },
            ) => bytes == other && (mode & RUNS == 0) == (others & RUNS == 0),
            _ => self == other,
        }
    }

    /// What is at `path`, which can't be read.
    fn unread(path: &Path) -> FileState {
        match fs::symlink_metadata(path) {
            Ok(metadata) if !metadata.is_dir() => FileState::Unread {
                inode: metadata.ino(),
                size: metadata.size(),
                changed: (metadata.ctime(), metadata.ctime_nsec()),
            },
            // A folder there starts nothing.
            Ok(_) | Err(_) => FileState::Missing,
        }
    }
}

impl Hooks {
    fn read(path: &Path) -> Hooks {
        if let Ok(target) = fs::read_link(path) {
            return Hooks::Link(target.into_os_string());
        }
        let Ok(entries) = names_in(path) else {
            return Hooks::None;
        };
        let mut files: Vec<_> = entries
            .into_iter()
            .filter(|entry| !entry.is_folder && !is_example(&entry.name))
            .map(|entry| {
                let state = FileState::of_hook(&path.join(&entry.name));
                (entry.name, state)
            })
            .collect();
        files.sort_by(|(one, _), (other, _)| one.cmp(other));
        Hooks::Folder(files)
    }

    /// Takes away the hooks at `path` that are here and not in `old`, and puts the ones back that
    /// were changed. One that the command removed stays away.
    fn undo(&self, path: &Path, old: &Hooks, outcome: &mut Outcome) {
        if self == old {
            return;
        }
        let old_files = match old {
            Hooks::Folder(files) => files.as_slice(),
            Hooks::None | Hooks::Link(_) => &[],
        };
        match self {
            Hooks::None => {}
            Hooks::Link(_) => {
                let done = remove(path).and_then(|()| match old {
                    Hooks::Link(target) => std::os::unix::fs::symlink(target, path),
                    Hooks::Folder(files) => files
                        .iter()
                        .try_for_each(|(name, file)| put_hook(&path.join(name), file)),
                    Hooks::None => Ok(()),
                });
                outcome.add(vec![HOOKS.to_owned()], &done);
            }
            Hooks::Folder(files) => {
                for (name, new) in files {
                    let was = old_files.iter().find(|(old, _)| old == name);
                    let old = was.map_or(&FileState::Missing, |(_, old)| old);
                    if !new.runs_as(old) {
                        let shown = format!("{HOOKS}/{}", name.to_string_lossy());
                        outcome.add(vec![shown], &put_hook(&path.join(name), old));
                    }
                }
            }
        }
    }
}

fn is_example(name: &OsStr) -> bool {
    name.as_encoded_bytes().ends_with(EXAMPLE_ENDING.as_bytes())
}

/// Makes the hook at `path` what `state` says. Fails for one whose contents nobody could read then.
fn put_hook(path: &Path, state: &FileState) -> io::Result<()> {
    match state {
        FileState::File { bytes, mode } => replace_file(path, bytes, *mode),
        FileState::Link(target) => {
            remove(path).and_then(|()| std::os::unix::fs::symlink(target, path))
        }
        FileState::Missing => remove(path),
        FileState::Unread { .. } => Err(ErrorKind::InvalidData.into()),
    }
}

/// Removes what is at `path`. A command can take the permission to off the folder around it.
fn remove(path: &Path) -> io::Result<()> {
    open_folder_of(path)?;
    match fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Puts a new file with `bytes` in the place of what is at `path`, whatever that is. At no moment
/// does half of it stand there.
fn replace_file(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    open_folder_of(path)?;
    let (new, mut file) = new_file_beside(path)?;
    let put = file
        .write_all(bytes)
        .and_then(|()| file.set_permissions(Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&new, path));
    if put.is_err() {
        // The first failure says more than one to clean up after it.
        let _ = fs::remove_file(&new);
    }
    put
}

/// Makes a file beside `path` under a name that nothing has.
fn new_file_beside(path: &Path) -> io::Result<(PathBuf, File)> {
    let mut number = 0_u64;
    loop {
        let new = path.with_file_name(format!("halter-new-{number}"));
        let made = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(PRIVATE)
            .open(&new);
        match made {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            made => return made.map(|file| (new, file)),
        }
    }
}

/// Makes the folder around `path` if it is missing, and lets its owner write in it.
fn open_folder_of(path: &Path) -> io::Result<()> {
    let Some(folder) = path.parent() else {
        return Ok(());
    };
    DirBuilder::new().recursive(true).create(folder)?;
    let mode = fs::metadata(folder)?.permissions().mode();
    if mode & 0o700 == 0o700 {
        return Ok(());
    }
    fs::set_permissions(folder, Permissions::from_mode(mode | 0o700))
}

fn read_with_mode(path: &Path) -> io::Result<FileState> {
    Ok(FileState::File {
        bytes: read_plain_file(path)?,
        mode: fs::metadata(path)?.permissions().mode() & 0o777,
    })
}

/// The bytes of the plain file at `path`, or an error when it is something else or too long. It
/// never waits, as opening a named pipe would.
pub(crate) fn read_plain_file(path: &Path) -> io::Result<Vec<u8>> {
    let file: File = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.size() > MOST_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    file.take(MOST_BYTES + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}
