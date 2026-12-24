//! The settings and hooks of the repositories as they stood before a command, and what puts back
//! what it changed about them.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::folders::{FolderId, GitFolder, git_folders, is_git_name};
use super::settings::{Cleaned, without_new_programs};
use super::{GitFinding, GitFindings, WatchedPlaces, plain_name};

/// The files in a repository's own folder that Git reads settings from.
const SETTINGS_FILES: [&str; 2] = ["config", "config.worktree"];

const HOOKS: &str = "hooks";

/// The end of the names of the examples that Git puts beside hooks and never runs.
const EXAMPLE_ENDING: &str = ".sample";

/// The most bytes that are read of one file. Settings and hooks are far smaller.
const MOST_BYTES: u64 = 1 << 20;

/// What a file is, as far as it matters for what Git does with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum FileState {
    Missing,
    File {
        bytes: Vec<u8>,
        is_program: bool,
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
    plain_name(&inside.to_string_lossy())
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
            let Some(cleaned) = cleaned_settings(old, &self.settings[at]) else {
                continue;
            };
            let done = replace_file(&path.join(name), &cleaned.text, 0o644);
            outcome.add(cleaned.removed, &done);
        }
        let no_hooks = Hooks::None;
        let old = before.map_or(&no_hooks, |before| &before.hooks);
        self.hooks.undo(&path.join(HOOKS), old, &mut outcome);
        outcome
    }
}

/// What to write in place of the settings `new`, when a command made them out of `old` and they
/// could start a program.
fn cleaned_settings(old: &FileState, new: &FileState) -> Option<Cleaned> {
    let old_bytes = match old {
        FileState::File { bytes, .. } => bytes.as_slice(),
        FileState::Missing | FileState::Link(_) | FileState::Unread { .. } => &[],
    };
    match new {
        FileState::File { bytes, .. } => without_new_programs(old_bytes, bytes),
        FileState::Unread { .. } if new != old => Some(Cleaned {
            text: old_bytes.to_vec(),
            removed: vec!["a config file that can't be read".to_owned()],
        }),
        FileState::Missing | FileState::Link(_) | FileState::Unread { .. } => None,
    }
}

impl FileState {
    /// A file with settings. Git follows a link there, so this does too.
    fn of_settings(path: &Path) -> FileState {
        match read_plain_file(path) {
            Ok(bytes) => FileState::File {
                bytes,
                is_program: false,
            },
            Err(_) => FileState::unread(path),
        }
    }

    fn of_hook(path: &Path) -> FileState {
        if let Ok(target) = fs::read_link(path) {
            return FileState::Link(target.into_os_string());
        }
        match (read_plain_file(path), fs::metadata(path)) {
            (Ok(bytes), Ok(metadata)) => FileState::File {
                bytes,
                is_program: metadata.permissions().mode() & 0o111 != 0,
            },
            _ => FileState::unread(path),
        }
    }

    /// What is at `path`, which can't be read.
    fn unread(path: &Path) -> FileState {
        match fs::symlink_metadata(path) {
            Ok(metadata) => FileState::Unread {
                inode: metadata.ino(),
                size: metadata.size(),
                changed: (metadata.ctime(), metadata.ctime_nsec()),
            },
            Err(_) => FileState::Missing,
        }
    }
}

impl Hooks {
    fn read(path: &Path) -> Hooks {
        if let Ok(target) = fs::read_link(path) {
            return Hooks::Link(target.into_os_string());
        }
        let Ok(entries) = fs::read_dir(path) else {
            return Hooks::None;
        };
        let mut files: Vec<_> = entries
            .filter_map(Result::ok)
            .filter(|entry| !is_example(&entry.file_name()))
            .filter(|entry| !entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| (entry.file_name(), FileState::of_hook(&entry.path())))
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
                    if new != old {
                        let shown = format!("{HOOKS}/{}", plain_name(&name.to_string_lossy()));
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

/// Makes the hook at `path` what `state` says. One whose old contents nobody could read is removed.
fn put_hook(path: &Path, state: &FileState) -> io::Result<()> {
    match state {
        FileState::File { bytes, is_program } => {
            replace_file(path, bytes, if *is_program { 0o755 } else { 0o644 })
        }
        FileState::Link(target) => {
            remove(path).and_then(|()| std::os::unix::fs::symlink(target, path))
        }
        FileState::Missing | FileState::Unread { .. } => remove(path),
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
    let mut name = path.as_os_str().to_owned();
    name.push(".halter-new");
    let new = PathBuf::from(name);
    // One is there only when a command made it to be in the way.
    remove(&new)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&new)?;
    file.write_all(bytes)?;
    file.set_permissions(Permissions::from_mode(mode))?;
    fs::rename(&new, path)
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
