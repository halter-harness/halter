//! The settings and hooks of the repositories as they stood before a command, and what puts back
//! what it changed about them.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::folders::{FolderId, GitFolder, Search, is_absence, is_git_name, names_in, search};
use super::leads::{LinkIn, end_of_lead, is_own_worktree, links_out, may_be_followed};
use super::settings::{SETTINGS_FILES, without_new_programs, worktrees};
use super::{GitFinding, GitFindings, WatchedPlaces};

/// The permission bits of a file that only its owner may read.
const PRIVATE: u32 = 0o600;

/// The permission bits that let somebody run a file.
const RUNS: u32 = 0o111;

pub(crate) const HOOKS: &str = "hooks";

/// What stands in the name of a file that Halter took out of Git's sight. Git runs no hook with
/// such a name.
const ASIDE: &str = ".halter-removed";

/// The end of the names of the examples that Git puts beside hooks and never runs.
const EXAMPLE_ENDING: &str = ".sample";

/// The most bytes that are read of one file. Settings and hooks are far smaller.
const MOST_BYTES: u64 = 10 << 20;

/// How a finding names a folder that hides what is in it.
const UNLISTED: &str = "a folder that can't be listed";

/// How a finding names settings that were a link.
const LINKED_SETTINGS: &str = "a link in the place of a config file";

/// What a file is, as far as it matters for what Git does with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum FileState {
    Missing,
    File {
        bytes: Vec<u8>,
        /// Its permission bits.
        mode: u32,
    },
    /// A link, with the path it leads to.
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
    /// A folder whose names can't be read.
    Unlisted,
}

/// A file with settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Settings {
    /// Where it leads when it is a link.
    link: Option<OsString>,
    /// What Git reads there.
    state: FileState,
}

impl Settings {
    fn read(path: &Path) -> Settings {
        Settings {
            link: fs::read_link(path).ok().map(PathBuf::into_os_string),
            state: read_with_mode(path).unwrap_or_else(|_| FileState::unread(path)),
        }
    }
}

/// One repository's settings and hooks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Repository {
    // Not a path, since one that is no UTF-8 can't be written as JSON.
    path: OsString,
    id: FolderId,
    /// When the folder was made, where the disk keeps it. A new one can get the number of one that
    /// was just removed.
    made: Option<SystemTime>,
    settings: [Settings; 2],
    hooks: Hooks,
    /// Each `core.worktree` with the folder it led to.
    worktrees: Vec<(String, Option<OsString>)>,
    links: Vec<LinkIn>,
}

/// What a `.git` that is no folder, or a `commondir`, says and where that ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LeadState {
    says: FileState,
    end: Option<OsString>,
}

impl LeadState {
    fn read(lead: &Path, places: &WatchedPlaces) -> LeadState {
        LeadState {
            says: FileState::of_hook(lead),
            end: end_of_lead(lead, places).map(PathBuf::into_os_string),
        }
    }
}

/// The repositories as they stood at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repositories {
    found: Vec<Repository>,
    /// The links of the workspace's own repository, whose settings and hooks the sandbox closes.
    own_links: Vec<LinkIn>,
    /// Each `.git` that is no folder and each `commondir`, by its path.
    leads: Vec<(OsString, LeadState)>,
    /// The folders whose names could not be read.
    unlisted: Vec<OsString>,
}

impl Repositories {
    /// Looks at every repository that `search` finds from `workspace`, the current folder.
    pub(crate) fn look(workspace: &Path, places: &WatchedPlaces) -> io::Result<Repositories> {
        let found = search(workspace, places)?;
        let Search {
            own,
            leads,
            folders,
            unlisted,
        } = found;
        let state_of = |lead: PathBuf| {
            let state = LeadState::read(&lead, places);
            (lead.into_os_string(), state)
        };
        Ok(Repositories {
            found: folders
                .iter()
                .map(|folder| Repository::read(folder, places))
                .collect(),
            own_links: own.map_or_else(Vec::new, |own| links_out(&own, places)),
            leads: leads.into_iter().map(state_of).collect(),
            unlisted: unlisted.into_iter().map(PathBuf::into_os_string).collect(),
        })
    }

    /// The folders of the repositories that a sandbox can close to a job.
    ///
    /// One whose settings or hooks are a link is not among them, since what it leads to would stay
    /// open. Neither is one with a name other than `.git`, which can hold the files that the job works
    /// on, as a bare repository with its worktrees in it does.
    pub(crate) fn to_close_to_a_job(&self) -> Vec<PathBuf> {
        let own_folders = self.found.iter().filter(|found| found.has_no_links());
        let paths = own_folders.map(|found| PathBuf::from(&found.path));
        paths.filter(|path| path.ends_with(".git")).collect()
    }

    /// What counts as there before a command that runs beside jobs, when this is there now, `then`
    /// was when the first of them started, and the folders `closed` can't be written by any.
    ///
    /// What changed since in a repository that is closed to the jobs is the user's, and counts as
    /// there. All else may be from a job, so it counts as it was then, and a repository that is new
    /// since as not there.
    pub(crate) fn beside_jobs(
        &self,
        then: &Repositories,
        closed: &BTreeSet<PathBuf>,
    ) -> Repositories {
        let is_same = |now: &&Repository, old: &Repository| {
            now.id == old.id && now.made == old.made && now.path == old.path
        };
        let as_before = |old: &Repository| {
            let is_closed = closed.contains(Path::new(&old.path));
            // One that was moved or replaced may be open.
            let now = self.found.iter().find(|now| is_closed && is_same(now, old));
            now.unwrap_or(old).clone()
        };
        Repositories {
            found: then.found.iter().map(as_before).collect(),
            // The jobs can't write the workspace's own repository.
            own_links: self.own_links.clone(),
            leads: then.leads.clone(),
            unlisted: then.unlisted.clone(),
        }
    }

    /// Looks again, and takes away what is new since and could start a program. A repository that
    /// was moved meanwhile counts as the same one, and all of one that was made counts as new. A
    /// folder that can't be listed since then is told as left, since anything can be in it.
    pub(crate) fn undo_what_is_new(
        &self,
        workspace: &Path,
        places: &WatchedPlaces,
    ) -> io::Result<GitFindings> {
        let found = search(workspace, places)?;
        let Search {
            own,
            leads,
            folders,
            unlisted,
        } = found;
        let by_id: BTreeMap<FolderId, &Repository> =
            self.found.iter().map(|old| (old.id, old)).collect();
        let by_path: BTreeMap<&OsString, &Repository> =
            self.found.iter().map(|old| (&old.path, old)).collect();
        let mut findings = GitFindings::default();
        let mut tell = |git: &Path, outcome: Outcome| {
            for (names, found) in [
                (outcome.undone, &mut findings.undone),
                (outcome.left, &mut findings.left),
            ] {
                if !names.is_empty() {
                    let folder = name_of(git, workspace);
                    found.push(GitFinding { folder, names });
                }
            }
        };
        // First, since whether a repository may write a worktree depends on the file there.
        let old_leads: BTreeMap<&OsStr, &LeadState> = self
            .leads
            .iter()
            .map(|(path, old)| (path.as_os_str(), old))
            .collect();
        for lead in leads {
            let old = old_leads.get(lead.as_os_str()).copied();
            // A `commondir` lies in the repository's own folder.
            let is_in_the_project = lead.file_name().is_some_and(is_git_name);
            let git = lead.parent().filter(|_| !is_in_the_project);
            tell(git.unwrap_or(&lead), undo_lead(&lead, old, places));
        }
        if let Some(own) = own {
            let mut outcome = Outcome::default();
            undo_links(
                &own,
                &links_out(&own, places),
                &self.own_links,
                &mut outcome,
            );
            tell(&own, outcome);
        }
        for folder in folders {
            let now = Repository::read(&folder, places);
            let before = by_id.get(&now.id).or_else(|| by_path.get(&now.path));
            tell(&folder.path, now.undo(before.copied(), places));
        }
        for folder in unlisted {
            if !self.unlisted.iter().any(|old| *old == *folder) {
                findings.left.push(GitFinding {
                    folder: name_of(&folder, workspace),
                    names: vec![UNLISTED.to_owned()],
                });
            }
        }
        for found in [&mut findings.undone, &mut findings.left] {
            found.sort_by(|one, other| one.folder.cmp(&other.folder));
        }
        Ok(findings)
    }
}

/// Puts `lead` back as it was, or away when it is new, if Git may not follow it.
fn undo_lead(lead: &Path, old: Option<&LeadState>, places: &WatchedPlaces) -> Outcome {
    let mut outcome = Outcome::default();
    let is_fine = || Some(&LeadState::read(lead, places)) == old || may_be_followed(lead, places);
    if is_fine() {
        return outcome;
    }
    let mut done = put_hook(lead, old.map_or(&FileState::Missing, |old| &old.says));
    // What it said before can lead elsewhere now.
    if done.is_ok() && old.is_some() && !is_fine() {
        done = remove(lead);
    }
    let name = lead.file_name().unwrap_or_default().to_string_lossy();
    outcome.add(vec![format!("the {name} file that leads elsewhere")], &done);
    outcome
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
    fn read(folder: &GitFolder, places: &WatchedPlaces) -> Repository {
        let settings = SETTINGS_FILES.map(|name| Settings::read(&folder.path.join(name)));
        let named = settings.iter().flat_map(|settings| match &settings.state {
            FileState::File { bytes, .. } => worktrees(bytes),
            FileState::Missing | FileState::Link(_) | FileState::Unread { .. } => Vec::new(),
        });
        let with_its_folder = |value: String| {
            let real = real_folder(&folder.path, &value);
            (value, real)
        };
        Repository {
            worktrees: named.map(with_its_folder).collect(),
            links: links_out(&folder.path, places),
            path: folder.path.clone().into_os_string(),
            id: folder.id,
            made: fs::metadata(&folder.path)
                .and_then(|folder| folder.created())
                .ok(),
            settings,
            hooks: Hooks::read(&folder.path.join(HOOKS)),
        }
    }

    /// Whether neither its settings nor its hooks are a link.
    fn has_no_links(&self) -> bool {
        let is_no_link = |settings: &Settings| settings.link.is_none();
        self.settings.iter().all(is_no_link) && !matches!(self.hooks, Hooks::Link(_))
    }

    /// Takes away what is in this repository and was not in `before`, which is none for a new one.
    fn undo(&self, before: Option<&Repository>, places: &WatchedPlaces) -> Outcome {
        let mut outcome = Outcome::default();
        let path = Path::new(&self.path);
        for (at, name) in SETTINGS_FILES.iter().enumerate() {
            let old = before.map(|before| &before.settings[at]);
            let is_as_it_was = |value: &str| {
                let real = real_folder(path, value);
                let mut old = before.iter().flat_map(|before| &before.worktrees);
                old.any(|(old, led_to)| old == value && *led_to == real)
            };
            let is_good_worktree =
                |value: &str| is_as_it_was(value) || is_own_worktree(path, value, places);
            let Some(added) = added_settings(old, &self.settings[at], &is_good_worktree) else {
                continue;
            };
            let done = added.text.map_or_else(
                || Err(ErrorKind::InvalidData.into()),
                |(text, mode)| {
                    // One that nobody looked at before can be the user's own.
                    if before.is_none() {
                        set_aside(&path.join(name))?;
                    }
                    replace_file(&path.join(name), &text, mode)
                },
            );
            outcome.add(added.removed, &done);
        }
        let no_hooks = Hooks::None;
        let old = before.map_or(&no_hooks, |before| &before.hooks);
        self.hooks.undo(&path.join(HOOKS), old, &mut outcome);
        let no_links = Vec::new();
        let old = before.map_or(&no_links, |before| &before.links);
        undo_links(path, &self.links, old, &mut outcome);
        outcome
    }
}

/// The folder that `value`, a worktree that the repository in `git` names, leads to.
fn real_folder(git: &Path, value: &str) -> Option<OsString> {
    let real = git.join(value).canonicalize().ok()?;
    Some(real.into_os_string())
}

/// Takes away the links in the folder `git` that are in `now` and not in `old`.
fn undo_links(git: &Path, now: &[LinkIn], old: &[LinkIn], outcome: &mut Outcome) {
    let old: BTreeSet<&LinkIn> = old.iter().collect();
    for link in now.iter().filter(|link| !old.contains(link)) {
        let (path, _) = link;
        let shown = format!("the link {}", path.to_string_lossy());
        outcome.add(vec![shown], &remove(&git.join(path)));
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
///
/// A new link counts as such, since what it leads to can change later, or be another file to Git
/// than it is here. The text is put in its place.
fn added_settings(
    old: Option<&Settings>,
    new: &Settings,
    is_good_worktree: &dyn Fn(&str) -> bool,
) -> Option<Added> {
    let old_state = old.map_or(&FileState::Missing, |old| &old.state);
    let added = added_text(old_state, &new.state, is_good_worktree);
    let is_new_link = new.link.is_some() && old.is_none_or(|old| old.link != new.link);
    if !is_new_link {
        return added;
    }
    let mut added = added.unwrap_or_else(|| Added {
        text: match &new.state {
            FileState::File { bytes, mode } => Some((bytes.clone(), *mode)),
            FileState::Missing | FileState::Link(_) | FileState::Unread { .. } => None,
        },
        removed: Vec::new(),
    });
    added.removed.push(LINKED_SETTINGS.to_owned());
    Some(added)
}

fn added_text(
    old: &FileState,
    new: &FileState,
    is_good_worktree: &dyn Fn(&str) -> bool,
) -> Option<Added> {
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
            without(old, bytes, *mode, is_good_worktree)
        }
        (FileState::Missing | FileState::Link(_), FileState::File { bytes, mode }) => {
            without(&[], bytes, *mode, is_good_worktree)
        }
    }
}

fn without(
    old: &[u8],
    new: &[u8],
    mode: u32,
    is_good_worktree: &dyn Fn(&str) -> bool,
) -> Option<Added> {
    let cleaned = without_new_programs(old, new, is_good_worktree)?;
    Some(Added {
        text: Some((cleaned.text, mode)),
        removed: cleaned.removed,
    })
}

impl FileState {
    fn of_hook(path: &Path) -> FileState {
        match fs::read_link(path) {
            Ok(target) => FileState::Link(target.into_os_string()),
            Err(_) => read_with_mode(path).unwrap_or_else(|_| FileState::unread(path)),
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
            Ok(_) => FileState::Missing,
            Err(error) if is_absence(&error) => FileState::Missing,
            Err(_) => FileState::Unread {
                inode: 0,
                size: 0,
                changed: (0, 0),
            },
        }
    }
}

impl Hooks {
    fn read(path: &Path) -> Hooks {
        if let Ok(target) = fs::read_link(path) {
            return Hooks::Link(target.into_os_string());
        }
        let entries = match names_in(path) {
            Ok(entries) => entries,
            Err(error) if is_absence(&error) => return Hooks::None,
            Err(_) => return Hooks::Unlisted,
        };
        let mut files: Vec<_> = entries
            .into_iter()
            .filter(|entry| !entry.kind.is_dir() && !is_example(&entry.name))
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
            Hooks::None | Hooks::Link(_) | Hooks::Unlisted => &[],
        };
        match self {
            Hooks::None => {}
            Hooks::Unlisted => outcome.left.push(format!("{HOOKS}, {UNLISTED}")),
            Hooks::Link(_) => {
                let done = remove(path).and_then(|()| match old {
                    Hooks::Link(target) => std::os::unix::fs::symlink(target, path),
                    Hooks::Folder(files) => files
                        .iter()
                        .try_for_each(|(name, file)| put_hook(&path.join(name), file)),
                    Hooks::None => Ok(()),
                    Hooks::Unlisted => Err(ErrorKind::InvalidData.into()),
                });
                outcome.add(vec![HOOKS.to_owned()], &done);
            }
            Hooks::Folder(files) => {
                let old_files: BTreeMap<_, _> =
                    old_files.iter().map(|(name, old)| (name, old)).collect();
                for (name, new) in files {
                    let old = old_files.get(name).copied().unwrap_or(&FileState::Missing);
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
    let is_aside = || name.to_string_lossy().contains(ASIDE);
    name.as_encoded_bytes().ends_with(EXAMPLE_ENDING.as_bytes()) || is_aside()
}

/// Makes the hook at `path` what `state` says. Fails for one whose contents nobody could read then.
fn put_hook(path: &Path, state: &FileState) -> io::Result<()> {
    match state {
        FileState::File { bytes, mode } => replace_file(path, bytes, *mode),
        FileState::Link(target) => {
            remove(path).and_then(|()| std::os::unix::fs::symlink(target, path))
        }
        FileState::Missing => set_aside(path),
        FileState::Unread { .. } => Err(ErrorKind::InvalidData.into()),
    }
}

/// Takes what is at `path` out of Git's sight. A file is kept beside its place under another name,
/// since it can be the user's: they may have had it before the folder was a repository's.
fn set_aside(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path).is_ok_and(|found| found.is_file()) {
        return remove(path);
    }
    open_folder_of(path)?;
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(ASIDE);
    let mut number = 0_u64;
    let mut aside = path.with_file_name(&name);
    while fs::symlink_metadata(&aside).is_ok() {
        number += 1;
        let mut numbered = name.clone();
        numbered.push(format!("-{number}"));
        aside = path.with_file_name(numbered);
    }
    fs::rename(path, aside)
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
