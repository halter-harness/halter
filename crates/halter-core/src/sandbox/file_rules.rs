//! What a sandboxed command may read and write, worked out once when a session starts.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::nested_git::WatchedPlaces;
use crate::policy::{Policy, PolicyRule, USER_POLICY_FILE};
use crate::sandbox::bare_repository::HEAD;
use crate::sandbox::changeable_link::{
    follow_fixed_links, follow_links_outside, follow_unchangeable,
};
use crate::sandbox::extension_files::has_repository;
use crate::sandbox::hidden_paths::{built_in_hidden, readable_programs};
use crate::sandbox::stand_in::is_left_stand_in;

/// The paths inside a workspace that are always protected. A Git hook or a Git setting written
/// by a command would run outside the sandbox the next time the user runs Git, and `.halter`
/// holds the project's own rules. Git also reads settings and hooks from the folder
/// `.git/commondir` names, and from the folders of submodules and linked worktrees. It reads
/// `.git/config.worktree` too once `git sparse-checkout` was used.
const ALWAYS_PROTECTED: [&str; 7] = [
    ".git/hooks",
    ".git/config",
    GIT_WORKTREE_SETTINGS,
    GIT_COMMON_FOLDER_FILE,
    ".git/modules",
    ".git/worktrees",
    ".halter",
];

/// The file that points Git at another folder for its settings and hooks. A main repository
/// has none, and Git stops working when it is there and empty, so a sandbox keeps it from
/// being made rather than putting an empty file there.
pub const GIT_COMMON_FOLDER_FILE: &str = ".git/commondir";

/// The settings of the main worktree alone. Git gives up when they are there and can't be read, as
/// a device in a bubblewrap sandbox can't, so a missing one is kept from being made by a real empty
/// file.
pub(crate) const GIT_WORKTREE_SETTINGS: &str = ".git/config.worktree";

/// The folder in a checkpoint store that the store's own sandbox has as its temporary folder.
pub(crate) const STORE_TEMPORARY_FOLDER: &str = "temporary";

/// The most bytes that a path can have on Linux. macOS takes fewer.
const LONGEST_PATH: usize = 4096;

/// How many links are followed to where a path leads, as many as Linux follows.
const MOST_LINKS: usize = 40;

/// Whether commands and edits may change the workspace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkspaceAccess {
    /// Commands and edits may change the workspace, apart from its protected paths.
    #[default]
    Writable,
    /// Nothing in the workspace can be changed. Commands can still write the session's
    /// temporary folder, the project's cache folder and its folder for pages.
    ReadOnly,
}

/// How a session's rules close a path to commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClosedPath {
    /// Commands can neither read nor write it.
    Hidden,
    /// It lies in the workspace, and commands can only read it.
    ReadOnly,
    /// It lies outside every folder that commands can write.
    Outside,
}

/// The folders and files a session's rules are worked out from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPaths {
    /// Where the work happens.
    pub workspace: PathBuf,
    /// The session's temporary folder.
    pub temp: PathBuf,
    /// The folder Halter keeps for the project's package caches.
    pub cache: PathBuf,
    /// The folder where commands write the files of pages, when the session shows any.
    pub pages: Option<PathBuf>,
    /// The user's home folder.
    pub home: PathBuf,
    /// Halter's home folder, which holds the policy, the profile and the sessions.
    pub halter_home: PathBuf,
    /// The folder that holds the session folders, with their records.
    pub sessions: PathBuf,
    /// The session's saved outputs, which a command reads back.
    pub outputs: PathBuf,
    /// The session's copy of the user's skills, which a command reads, when it has any.
    pub skills: Option<PathBuf>,
    /// The profile file.
    pub profile: PathBuf,
}

/// What the user's policy adds to the built-in rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyPaths {
    /// Extra writable folders.
    pub writable: Vec<PathBuf>,
    /// Extra hidden paths.
    pub hidden: Vec<PathBuf>,
    /// Paths that stay read-only, absolute or relative to the workspace.
    pub frozen: Vec<PathBuf>,
}

impl PolicyPaths {
    /// The paths the user's policy and the project's rules add.
    pub fn from_policy(policy: &Policy) -> PolicyPaths {
        let frozen = policy
            .rules
            .iter()
            .filter_map(|sourced| match &sourced.rule {
                PolicyRule::Frozen(path) => Some(path.clone()),
                PolicyRule::RefusedHost(_) | PolicyRule::Refuse(_) | PolicyRule::Ask(_) => None,
            })
            .collect();
        PolicyPaths {
            writable: policy.writable.clone(),
            hidden: policy.hidden.clone(),
            frozen,
        }
    }
}

/// Why a session's rules cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FileRulesError {
    /// A file or folder a command must never write lies inside a writable folder.
    #[error(
        "{what} {path} lies inside the writable folder {writable}, so a command could change it; \
         move it, or leave that folder out of the writable ones"
    )]
    InsideWritable {
        /// What the path is, such as "Halter's home folder".
        what: &'static str,
        /// The path.
        path: PathBuf,
        /// The writable folder it lies in.
        writable: PathBuf,
    },
    /// A file that says what the next session may do is a link, and a command could change it or
    /// make it lead somewhere else.
    #[error(
        "{what} {path} leads through {place}, which a command could change for the next session; \
         put a real file there, or keep the one it leads to where commands can't write"
    )]
    LeadsThroughWritable {
        /// What the path is, such as "the policy file".
        what: &'static str,
        /// The path, as Halter opens it.
        path: PathBuf,
        /// The first place on the way that a command could change, which can be the last one.
        place: PathBuf,
    },
    /// A file or folder that a sandbox is to show lies in a place it has to hide.
    #[error(
        "{what} {path} lies in {hidden}, which is hidden from commands and extensions; move it"
    )]
    InHiddenPath {
        /// What the path is, such as "the extension's file".
        what: &'static str,
        /// The path.
        path: PathBuf,
        /// The hidden path it lies in.
        hidden: PathBuf,
    },
    /// An extension may write a workspace where no repository of its own keeps Git from taking
    /// the workspace itself for one, with settings the extension wrote.
    #[error(
        "{workspace} has no Git repository of its own, and a server that may write it could make \
         files there that Git runs code from; run git init there or give the server \
         workspace = \"read\""
    )]
    NoRepository {
        /// The workspace.
        workspace: PathBuf,
    },
    /// The files of an extension lie in more separate places than a sandbox can show.
    #[error(
        "the extension's files lie in more than {most} separate places, the most a sandbox can \
         show; install it with its files copied and not linked, or list the folder they lie in \
         under read"
    )]
    TooManyPlaces {
        /// How many a sandbox can show.
        most: usize,
    },
    /// The way to one of an extension's files leads through a folder that commands can write.
    #[error(
        "the extension's file or folder {path} leads through {place}, which a command could \
         change; install the extension without that link"
    )]
    InstallLeadsThroughWritable {
        /// The file or folder.
        path: PathBuf,
        /// The place on the way that commands can write.
        place: PathBuf,
    },
    /// A Python that would see the workspace loads modules from a folder that commands can write.
    #[error(
        "its Python also loads modules from {folder}, as {named_by} says, and a command could \
         write one there; run it with a Python that has no package installed from that folder, \
         such as one of a virtual environment"
    )]
    PythonLoadsFromWritable {
        /// The folder.
        folder: PathBuf,
        /// The file that names it.
        named_by: PathBuf,
    },
    /// A folder on the way to a protected path, or to a hidden one, or the path
    /// itself, is a link that lies in the workspace or another writable folder. The sandbox would close what the link points at, and a command could
    /// swap the link.
    #[error(
        "{path} is a link, and a protected or hidden path cannot go through one; replace the link with \
         what it points at, or run with --sandbox outside"
    )]
    LinkInProtectedPath {
        /// The link.
        path: PathBuf,
    },
    /// A hidden path lies in a folder that nobody may look into, which a command may have closed.
    #[error(
        "the hidden path {path} cannot be looked at; a command may have closed a folder above it, \
         so give yourself access to that folder again"
    )]
    HiddenPathInClosedFolder {
        /// The path.
        path: PathBuf,
    },
    /// A writable folder of the policy is reached through a link in a folder the user can write.
    /// Such a folder can be the workspace of another session, whose commands could swap the
    /// link, and this session's commands could then write whatever the new link points at.
    #[error(
        "the writable folder {path} goes through {link}, which is a link a command can change or \
         can't be looked at; name the real folder in the policy"
    )]
    LinkInWritablePath {
        /// The folder, as the policy names it.
        path: PathBuf,
        /// The link.
        link: PathBuf,
    },
}

/// The paths a session's sandbox treats differently from the rest of the machine, which a
/// command may read and not write.
///
/// Every path is absolute. The rules hold for every command of a session and for every edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRules {
    /// Where the work happens. Writable, apart from the protected paths in it, unless
    /// `workspace_access` says it is read-only.
    pub workspace: PathBuf,
    /// Whether commands and edits may change the workspace.
    pub workspace_access: WorkspaceAccess,
    /// The session's temporary folder. Writable. On Linux it is also what commands see at
    /// `/tmp`.
    pub temp: PathBuf,
    /// Other writable folders, such as the project's cache folder and the policy's extras.
    pub writable: Vec<PathBuf>,
    /// The project's folder for the files of pages, when the session shows any. Writable.
    pub pages: Option<PathBuf>,
    /// Folders a command may read inside a hidden folder, such as the session's saved
    /// outputs inside Halter's home.
    pub readable: Vec<PathBuf>,
    /// Paths inside the workspace that stay read-only, such as `.git/hooks`. One that does not
    /// exist cannot be made.
    pub protected: Vec<PathBuf>,
    /// Paths a command can neither read nor write. On Linux a folder shows as empty and a file
    /// as an empty file; on macOS reading one fails. One that does not exist when the session
    /// starts is left alone.
    pub hidden: Vec<PathBuf>,
}

/// What lies at one place on the way to a path.
enum Seen {
    /// A link, with what it holds.
    Link(PathBuf),
    /// Anything else, by its real path. On macOS that has the letters of the name on the disk.
    Real(PathBuf),
    /// Nothing that can be looked at.
    Missing,
}

/// Where some paths lead, and what a command could change to lead them elsewhere.
#[derive(Default)]
pub(crate) struct Ways {
    /// The place that each path leads to in the end.
    pub(crate) ends: Vec<PathBuf>,
    /// The real place of each link on the way, and of each folder that the way goes back out of with
    /// `..`. Another link there would lead the path elsewhere.
    pub(crate) turns: HashSet<PathBuf>,
}

impl Seen {
    fn at(place: &Path) -> Seen {
        if let Ok(target) = place.read_link() {
            return Seen::Link(target);
        }
        place.canonicalize().map_or(Seen::Missing, Seen::Real)
    }
}

impl FileRules {
    /// The rules for a session: the built-in ones for `paths`, widened and tightened by the
    /// user's `policy`.
    ///
    /// Every path is made absolute and has its links followed first, so two names for one
    /// folder are never told apart.
    ///
    /// A read-only workspace has no protected paths, since nothing in it can be written, and
    /// the policy's writable folders inside it stay read-only. The cache stays writable.
    ///
    /// Fails when Halter's home folder, the sessions folder or the profile lies inside a
    /// writable folder, since a command could then write a record line or a policy, when a
    /// protected path goes through a link, when a hidden one goes through a link in a writable
    /// folder or can't be looked at there, and when a writable folder of the policy goes through a link that a
    /// command can change. It fails too when the policy file or the profile is a link that leads
    /// through or into a place commands can write. A policy file that leads elsewhere is hidden
    /// there.
    pub fn for_session(
        given: &SessionPaths,
        policy: &PolicyPaths,
        workspace_access: WorkspaceAccess,
    ) -> Result<FileRules, FileRulesError> {
        let paths = &resolved_paths(given);
        let mut extras = extra_writable(policy)?;
        let protected = match workspace_access {
            WorkspaceAccess::Writable => protected_paths(&paths.workspace, &policy.frozen),
            WorkspaceAccess::ReadOnly => {
                extras.retain(|path| !path.starts_with(&paths.workspace));
                Vec::new()
            }
        };
        // The cache stays writable wherever it lies, since the clean environment points the
        // package managers at it.
        let mut writable = vec![paths.cache.clone()];
        writable.extend(extras);
        let mut hidden = Vec::new();
        for path in built_in_hidden(&paths.home) {
            // A command could move the folder that a link of the user's leads to.
            let real = resolved(&path);
            if real != path {
                hidden.push(real);
            }
            hidden.push(path);
        }
        hidden.push(paths.halter_home.clone());
        // A sessions folder given on the command line can lie outside Halter's home.
        if !paths.sessions.starts_with(&paths.halter_home) {
            hidden.push(paths.sessions.clone());
        }
        // A session without --read-only can change the workspace of this one.
        let in_commands_reach = |folder: &Path| {
            // A Mac takes `Work` for `work`, and the rules have the name on disk.
            let folder = resolved(folder);
            [&paths.workspace, &paths.temp]
                .into_iter()
                .chain(&writable)
                .chain(&paths.pages)
                .any(|writable| folder.starts_with(writable))
        };
        for path in hidden.iter().chain(&policy.hidden) {
            // A command could swap the link, and the next session would hide another file.
            if let Err(place) = follow_links_outside(path, in_commands_reach)
                && place.parent().is_some_and(in_commands_reach)
            {
                return Err(if place.is_symlink() {
                    FileRulesError::LinkInProtectedPath { path: place }
                } else {
                    FileRulesError::HiddenPathInClosedFolder { path: path.clone() }
                });
            }
        }
        hidden.extend(policy.hidden.iter().map(|path| resolved(path)));
        let mut rules = FileRules {
            workspace: paths.workspace.clone(),
            workspace_access,
            temp: paths.temp.clone(),
            writable,
            pages: paths.pages.clone(),
            readable: std::iter::once(paths.outputs.clone())
                .chain(paths.skills.clone())
                .chain(readable_programs(&paths.home))
                .collect(),
            protected,
            hidden,
        };
        rules.outside_writable("Halter's home folder", &paths.halter_home)?;
        rules.outside_writable("the sessions folder", &paths.sessions)?;
        rules.outside_writable("the profile", &paths.profile)?;
        rules.check_no_links_to_protected()?;
        rules.unchangeable_place("the profile", &given.profile)?;
        let policy_file = given.halter_home.join(USER_POLICY_FILE);
        let policy_file = rules.unchangeable_place("the policy file", &policy_file)?;
        if !policy_file.starts_with(&paths.halter_home) {
            rules.hidden.push(policy_file);
        }
        Ok(rules)
    }

    /// Whether commands are kept from reading `path`, whose links are followed: the deepest folder
    /// around it that a rule names is a hidden one.
    pub fn hides(&self, path: &Path) -> bool {
        self.hides_real(&resolved(path))
    }

    /// As [`FileRules::hides`], with nothing in a hidden folder looked at, so the answer never says
    /// whether something is there or where a link in it leads.
    pub(crate) fn hides_by_name(&self, path: &Path) -> bool {
        self.hides_real(&self.real_outside_hidden(path))
    }

    /// As [`FileRules::hides`], for a path that has no link in it.
    fn hides_real(&self, path: &Path) -> bool {
        let depth = |rule: &Path| path.starts_with(rule).then(|| rule.components().count());
        let open = self
            .all_writable()
            .chain(self.readable.iter().map(PathBuf::as_path))
            .chain([self.workspace.as_path()])
            .filter_map(depth)
            .max();
        let hidden = self.hidden.iter().filter_map(|rule| depth(rule)).max();
        hidden.is_some_and(|hidden| Some(hidden) >= open)
    }

    /// How the rules close `path` to commands, or none when a command may write there, when a rule
    /// only for what lies below keeps it, or when `path` has a `..` in it or is longer than a path
    /// can be. What lies in a hidden folder is judged by its name alone, so the answer never says
    /// whether something is there or where a link in it leads.
    pub(crate) fn closes(&self, path: &Path) -> Option<ClosedPath> {
        if !path.is_absolute()
            || path.as_os_str().len() > LONGEST_PATH
            || path.components().any(|part| part == Component::ParentDir)
        {
            return None;
        }
        let real = self.real_outside_hidden(&self.as_seen_outside(path));
        // On Linux nothing takes the place of a hidden path that is missing.
        let takes_effect = |hidden: &&PathBuf| cfg!(target_os = "macos") || hidden.exists();
        let mut around = self.hidden.iter().filter(|hidden| real.starts_with(hidden));
        if self.hides_real(&real) && around.any(|hidden| takes_effect(&hidden)) {
            Some(ClosedPath::Hidden)
        } else if self.is_open_for_writing(&real) {
            None
        } else if real.starts_with(&self.workspace) {
            Some(ClosedPath::ReadOnly)
        } else {
            Some(ClosedPath::Outside)
        }
    }

    /// Where `path`, as a command writes it, is outside its sandbox. On Linux commands see their own
    /// temporary folder at `/tmp`, and the folders that a rule names keep their place in it.
    fn as_seen_outside(&self, path: &Path) -> PathBuf {
        let mut kept = self.all_writable().chain([self.workspace.as_path()]).chain(
            self.hidden
                .iter()
                .chain(&self.readable)
                .map(PathBuf::as_path),
        );
        match path.strip_prefix("/tmp") {
            Ok(inside)
                if cfg!(target_os = "linux") && !kept.any(|folder| path.starts_with(folder)) =>
            {
                self.temp.join(inside)
            }
            _ => path.to_owned(),
        }
    }

    /// `path` with its links followed up to the first hidden folder on the way, or up to what is
    /// missing. It takes one step at a time, so that nothing in a hidden folder is looked at.
    pub(crate) fn real_outside_hidden(&self, path: &Path) -> PathBuf {
        self.real_by_steps(path, &mut HashMap::new(), &mut HashSet::new())
    }

    /// Where `paths` lead, each as [`FileRules::real_outside_hidden`] gives it. Each place on their ways
    /// is looked at once for all of them: a folder of programs can hold thousands of links, and the user
    /// waits for this.
    pub(crate) fn ways_outside_hidden(&self, paths: impl Iterator<Item = PathBuf>) -> Ways {
        let mut ways = Ways::default();
        let mut seen = HashMap::new();
        for path in paths {
            let end = self.real_by_steps(&path, &mut seen, &mut ways.turns);
            ways.ends.push(end);
        }
        ways
    }

    /// As [`FileRules::real_outside_hidden`], with what was `seen` at each place so far. It adds to
    /// `turns` what [`Ways::turns`] holds.
    fn real_by_steps(
        &self,
        path: &Path,
        seen: &mut HashMap<PathBuf, Seen>,
        turns: &mut HashSet<PathBuf>,
    ) -> PathBuf {
        let mut left = path.to_owned();
        let mut real = PathBuf::new();
        let mut links = 0;
        loop {
            let mut parts = left.components();
            let Some(part) = parts.next() else {
                return real;
            };
            let after = parts.as_path().to_owned();
            if part == Component::ParentDir {
                turns.insert(real.clone());
                real.pop();
                left = after;
                continue;
            }
            let next = real.join(part);
            if self.hidden.iter().any(|hidden| next.starts_with(hidden)) {
                return next.join(after);
            }
            let there = seen.entry(next).or_insert_with_key(|place| Seen::at(place));
            match there {
                Seen::Link(target) => {
                    turns.insert(real.join(part));
                    links += 1;
                    if links > MOST_LINKS {
                        return real.join(part).join(after);
                    }
                    left = target.join(after);
                }
                Seen::Missing => return real.join(part).join(after),
                Seen::Real(followed) => {
                    real.clone_from(followed);
                    left = after;
                    if self.hidden.iter().any(|hidden| real.starts_with(hidden)) {
                        return real.join(left);
                    }
                }
            }
        }
    }

    /// Whether commands may write in `folder`, whose links are followed. The deepest rule above it
    /// decides, as the order of the mounts has it, and of two rules for the same folder the closed
    /// one.
    pub(crate) fn is_open_for_writing(&self, folder: &Path) -> bool {
        let depth = |path: &Path| folder.starts_with(path).then(|| path.components().count());
        let open = self.all_writable().filter_map(depth).max();
        let read_only_workspace =
            (self.workspace_access == WorkspaceAccess::ReadOnly).then_some(&self.workspace);
        let closed = self
            .hidden
            .iter()
            .chain(&self.readable)
            .chain(&self.protected)
            .chain(read_only_workspace)
            .filter_map(|path| depth(path))
            .max();
        open > closed
    }

    /// Where the file at `path`, named by `what`, is once links are followed. Fails when a command
    /// could change it, or make the way to it lead to another file.
    fn unchangeable_place(
        &self,
        what: &'static str,
        path: &Path,
    ) -> Result<PathBuf, FileRulesError> {
        // Only a missing current folder makes this fail, and then the path leads nowhere.
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        let is_written = |folder: &Path| self.is_written_by_commands(folder);
        match follow_unchangeable(&absolute, is_written) {
            Ok(place) if !is_written(&place) => Ok(resolved(&place)),
            Ok(place) | Err(place) => Err(FileRulesError::LeadsThroughWritable {
                what,
                path: path.to_owned(),
                place,
            }),
        }
    }

    /// Whether the way to `path`, named by `what`, stays out of commands' reach, its links included.
    pub(crate) fn keeps_place_of(&self, what: &'static str, path: &Path) -> bool {
        self.unchangeable_place(what, path).is_ok()
    }

    /// Every writable folder: the workspace unless it is read-only, the temporary folder and
    /// the others.
    pub fn all_writable(&self) -> impl Iterator<Item = &Path> {
        let workspace = match self.workspace_access {
            WorkspaceAccess::Writable => Some(self.workspace.as_path()),
            WorkspaceAccess::ReadOnly => None,
        };
        workspace
            .into_iter()
            .chain([self.temp.as_path()])
            .chain(self.writable.iter().map(PathBuf::as_path))
            .chain(self.pages.as_deref())
    }

    /// Where a command could change the settings and hooks of Git repositories that the user works
    /// in, or none when the workspace is read-only and there is no other such folder. The temporary
    /// folder, the cache and the folder for pages are Halter's own.
    pub(crate) fn git_places(&self) -> Option<WatchedPlaces> {
        // The cache is the first.
        let of_the_policy = self.writable.iter().skip(1);
        let also_searched: Vec<PathBuf> = of_the_policy
            .filter(|path| !path.starts_with(&self.workspace))
            .cloned()
            .collect();
        if self.workspace_access == WorkspaceAccess::ReadOnly && also_searched.is_empty() {
            return None;
        }
        Some(WatchedPlaces {
            also_searched,
            writable: self.all_writable().map(Path::to_path_buf).collect(),
            closed: self.protected.iter().chain(&self.hidden).cloned().collect(),
        })
    }

    /// Whether no command can change what is at `path`, or where it leads. A command of another
    /// session can write a workspace that is read-only in this one. A path that can't be followed
    /// to its end counts as in their reach, since nobody can say where it leads later.
    pub(crate) fn is_out_of_commands_reach(&self, path: &Path) -> bool {
        path.is_absolute()
            && follow_unchangeable(path, |folder| self.is_written_by_commands(folder))
                .is_ok_and(|real| !self.is_written_by_commands(&real))
    }

    /// The first place on the way to `path`, which counts too, that a command can change: a link
    /// that lies in a folder it can write, a folder there that the way goes back out of with `..`,
    /// a place there that can't be looked at, or what is there in the end. `path` has to be
    /// absolute.
    pub(crate) fn place_commands_reach(&self, path: &Path) -> Option<PathBuf> {
        match follow_unchangeable(path, |folder| self.is_written_by_commands(folder)) {
            Ok(real) => self.is_written_by_commands(&real).then_some(real),
            // The way can also end at a link to itself, which is nothing a command did.
            Err(place) => {
                let folder = place.parent()?;
                self.is_written_by_commands(folder).then_some(place)
            }
        }
    }

    /// Whether `path` lies in a folder that a command of some session can write.
    pub(crate) fn is_written_by_commands(&self, path: &Path) -> bool {
        // A Mac takes `Work` for `work`, and the rules have the name on disk. The path as given
        // counts too: a command can put a link in it that leads out while this looks.
        let on_disk = resolved(path);
        self.all_writable()
            .chain([self.workspace.as_path()])
            .any(|writable| path.starts_with(writable) || on_disk.starts_with(writable))
    }

    /// The rules for the git that keeps the checkpoint store in the folder `store`, for a
    /// session with these rules: it may read what a command may read, and the store besides,
    /// and write the store alone.
    #[must_use]
    pub fn for_checkpoint_store(&self, store: &Path) -> FileRules {
        FileRules {
            workspace: self.workspace.clone(),
            workspace_access: WorkspaceAccess::ReadOnly,
            // Not the store itself: bubblewrap shows this folder as `/tmp`, and leaves folders in
            // it when the workspace lies below the real one.
            temp: store.join(STORE_TEMPORARY_FOLDER),
            writable: vec![store.to_owned()],
            pages: None,
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: self.hidden.clone(),
        }
    }

    /// These rules for a command that runs for hours beside other work: all of `.git` is protected
    /// and not only what is in it. A program outside can replace a file in there meanwhile, as
    /// `git config` does, and the new one is as closed as the old one.
    ///
    /// In a workspace with no repository of its own, `HEAD` is protected too. Git run there looks at
    /// the workspace itself next, and takes it for a repository only with that file in it.
    #[must_use]
    pub(crate) fn for_job(&self) -> FileRules {
        let mut rules = self.clone();
        if self.workspace_access == WorkspaceAccess::Writable {
            let git = self.workspace.join(".git");
            rules.protected.retain(|path| !path.starts_with(&git));
            rules.protected.push(git);
            if !has_repository(&self.workspace) {
                rules.protected.push(self.workspace.join(HEAD));
            }
        }
        rules
    }

    /// Those of the folders `repositories` that commands may write under these rules, for
    /// [`FileRules::also_protecting`]. In a workspace that is read-only there are none.
    pub(crate) fn still_open(&self, repositories: &[PathBuf]) -> Vec<PathBuf> {
        let is_closed = |path: &&PathBuf| {
            let is_in_read_only = self.workspace_access == WorkspaceAccess::ReadOnly
                && path.starts_with(&self.workspace);
            is_in_read_only || self.protected.iter().any(|closed| path.starts_with(closed))
        };
        let open = repositories.iter().filter(|path| !is_closed(path));
        open.cloned().collect()
    }

    /// These rules, under which no command writes `paths` either.
    #[must_use]
    pub(crate) fn also_protecting(&self, paths: &[PathBuf]) -> FileRules {
        let mut rules = self.clone();
        rules.protected.extend_from_slice(paths);
        rules
    }

    /// These rules with a workspace that commands can only read, as for a session that began so. The
    /// project's cache stays writable where it lies in there.
    #[must_use]
    pub(crate) fn read_only(&self) -> FileRules {
        let mut rules = self.clone();
        rules.workspace_access = WorkspaceAccess::ReadOnly;
        rules.protected.clear();
        // The cache is the first.
        let cache = self.writable.first();
        rules
            .writable
            .retain(|path| Some(path) == cache || !path.starts_with(&self.workspace));
        rules
    }

    /// These rules, under which commands may also write in `folder`. Halter's settings of a project
    /// that is there stay closed, and those of projects further down don't. Its Git repositories are looked after around each command, as in
    /// every folder beside the workspace.
    pub(crate) fn opening(&self, folder: &Path) -> FileRules {
        let mut rules = self.clone();
        let settings = folder.join(".halter");
        if settings
            .symlink_metadata()
            .is_ok_and(|found| found.is_dir())
        {
            rules.protected.push(settings);
        }
        rules.writable.push(folder.to_owned());
        rules
    }

    /// Fails when a protected path, or a folder between it and the workspace, is a link.
    fn check_no_links_to_protected(&self) -> Result<(), FileRulesError> {
        for path in &self.protected {
            for part in self.folders_between(path).iter().chain([path]) {
                let is_link = std::fs::symlink_metadata(part)
                    .is_ok_and(|metadata| metadata.file_type().is_symlink());
                if is_link {
                    return Err(FileRulesError::LinkInProtectedPath { path: part.clone() });
                }
            }
        }
        Ok(())
    }

    /// `path` with its links followed, or an error when `path`, named by `what`, lies inside a
    /// folder commands can write: a command could change it, and it is read or run outside the
    /// sandbox. A link outside to a file inside counts as inside. Callers use the returned path,
    /// so a command cannot later swap a link on the way for one that leads somewhere else.
    pub(crate) fn outside_writable(
        &self,
        what: &'static str,
        path: &Path,
    ) -> Result<PathBuf, FileRulesError> {
        let real = resolved(path);
        match self
            .all_writable()
            .find(|writable| path.starts_with(writable) || real.starts_with(writable))
        {
            Some(writable) => Err(FileRulesError::InsideWritable {
                what,
                path: path.to_owned(),
                writable: writable.to_owned(),
            }),
            None => Ok(real),
        }
    }

    /// The folders between the workspace and `path`, without either end, from the outermost
    /// in. Empty when `path` is not inside the workspace.
    pub(crate) fn folders_between(&self, path: &Path) -> Vec<PathBuf> {
        let Ok(inside) = path.strip_prefix(&self.workspace) else {
            return Vec::new();
        };
        let mut folders = Vec::new();
        let mut folder = self.workspace.clone();
        let mut parts = inside.components().peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            folder.push(part);
            folders.push(folder.clone());
        }
        folders
    }
}

/// The policy's writable folders, with links followed. Fails when one goes through a link that a
/// command can change.
fn extra_writable(policy: &PolicyPaths) -> Result<Vec<PathBuf>, FileRulesError> {
    let mut folders = Vec::new();
    for path in &policy.writable {
        let through = |link| FileRulesError::LinkInWritablePath {
            path: path.clone(),
            link,
        };
        let followed = follow_fixed_links(path).map_err(through)?;
        // A Mac takes `Work` for `work`, and every other path is compared by its name on disk.
        folders.push(if cfg!(target_os = "macos") {
            resolved(&followed)
        } else {
            followed
        });
    }
    Ok(folders)
}

/// `given` with every path resolved.
fn resolved_paths(given: &SessionPaths) -> SessionPaths {
    SessionPaths {
        workspace: resolved(&given.workspace),
        temp: resolved(&given.temp),
        cache: resolved(&given.cache),
        pages: given.pages.as_deref().map(resolved),
        home: resolved(&given.home),
        halter_home: resolved(&given.halter_home),
        sessions: resolved(&given.sessions),
        outputs: resolved(&given.outputs),
        skills: given.skills.as_deref().map(resolved),
        profile: resolved(&given.profile),
    }
}

/// `path` made absolute, with the links in the part that exists followed. The part that does
/// not exist yet, such as a session folder still to be made, is kept as given.
pub(crate) fn resolved(path: &Path) -> PathBuf {
    let Ok(absolute) = std::path::absolute(path) else {
        return path.to_owned();
    };
    let mut existing = absolute.as_path();
    let mut missing = Vec::new();
    loop {
        if let Ok(real) = existing.canonicalize() {
            return missing
                .iter()
                .rev()
                .fold(real, |path, part| path.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                missing.push(name.to_owned());
                existing = parent;
            }
            _ => return absolute,
        }
    }
}

/// Whether `path` is protected in `workspace` only since Git goes by it. Git itself changes it where no
/// sandbox stands in the way, as with a push that sets where the branch goes.
pub(crate) fn protects_git(workspace: &Path, path: &Path) -> bool {
    let inside = path.strip_prefix(workspace).unwrap_or(path);
    let built_in = ALWAYS_PROTECTED.iter().any(|own| inside == Path::new(own));
    inside == Path::new(".git") || (built_in && inside.starts_with(".git"))
}

/// The protected paths of a workspace: the built-in ones and the frozen ones.
///
/// When `.git` is a file, as in a worktree, it names the Git folder elsewhere, which lies
/// outside the writable folders; the file itself is protected so it cannot be pointed at
/// another folder. A `.git` file bubblewrap left counts as missing.
fn protected_paths(workspace: &Path, frozen: &[PathBuf]) -> Vec<PathBuf> {
    let git = workspace.join(".git");
    let mut protected = if git.is_file() && !is_left_stand_in(workspace, &git) {
        vec![git, workspace.join(".halter")]
    } else {
        ALWAYS_PROTECTED
            .iter()
            .map(|path| workspace.join(path))
            .collect()
    };
    protected.extend(frozen.iter().map(|path| workspace.join(path)));
    protected
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn rules() -> FileRules {
        FileRules {
            workspace: PathBuf::from("/work/shop"),
            workspace_access: WorkspaceAccess::Writable,
            temp: PathBuf::from("/tmp/session"),
            writable: Vec::new(),
            pages: None,
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        }
    }

    fn session_paths() -> SessionPaths {
        SessionPaths {
            workspace: PathBuf::from("/work/shop"),
            temp: PathBuf::from("/no-such-home/someone/.halter/temp/s1"),
            cache: PathBuf::from("/no-such-home/someone/.halter/cache/shop"),
            pages: None,
            home: PathBuf::from("/no-such-home/someone"),
            halter_home: PathBuf::from("/no-such-home/someone/.halter"),
            sessions: PathBuf::from("/no-such-home/someone/.halter/sessions"),
            outputs: PathBuf::from("/no-such-home/someone/.halter/sessions/s1/outputs"),
            skills: None,
            profile: PathBuf::from("/no-such-home/someone/.halter/profile.toml"),
        }
    }

    #[test]
    fn what_closes_a_path_is_the_deepest_rule_around_it() {
        let path = |inside: &str| PathBuf::from("/no-such").join(inside);
        let rules = FileRules {
            workspace: path("work"),
            writable: vec![path("work/fixed/dist"), path("cache")],
            protected: vec![path("work/fixed")],
            ..rules()
        };
        for (at, closed) in [
            ("work/a", None),
            ("work/fixed/a", Some(ClosedPath::ReadOnly)),
            ("work/fixed/dist/a", None),
            ("cache/a", None),
            ("else/a", Some(ClosedPath::Outside)),
            ("else/../work/a", None),
        ] {
            assert_eq!(rules.closes(&path(at)), closed, "{at}");
        }
        assert_eq!(rules.closes(Path::new("else")), None);
        let read_only = FileRules {
            workspace_access: WorkspaceAccess::ReadOnly,
            writable: vec![path("")],
            protected: Vec::new(),
            ..rules
        };
        assert_eq!(
            read_only.closes(&path("work/a")),
            Some(ClosedPath::ReadOnly)
        );
        assert_eq!(read_only.closes(&path("a")), None);
    }

    #[test]
    fn where_a_link_in_a_hidden_folder_leads_is_not_told() {
        let scratch =
            std::env::temp_dir().join(format!("halter-rules-closes-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let hidden = scratch.join("hidden");
        let work = scratch.join("work");
        std::fs::create_dir_all(&hidden).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::os::unix::fs::symlink(&work, hidden.join("link")).unwrap();
        std::os::unix::fs::symlink(&hidden, work.join("in")).unwrap();
        std::fs::write(hidden.join("there"), "").unwrap();
        for name in ["there", "missing", "link", "there/."] {
            let link = work.join(format!("to-{}", name.replace('/', "-")));
            std::os::unix::fs::symlink(hidden.join(name), link).unwrap();
        }
        std::os::unix::fs::symlink("../work/../hidden/missing", work.join("around")).unwrap();
        std::os::unix::fs::symlink("round", work.join("round")).unwrap();
        let rules = FileRules {
            workspace: work.clone(),
            readable: vec![hidden.join("shown")],
            hidden: vec![hidden.clone()],
            ..rules()
        };
        for closed in [
            hidden.join("link/a"),
            hidden.join("no/a"),
            work.join("in/a"),
            work.join("to-there"),
            work.join("to-missing"),
            work.join("to-link"),
            work.join("to-link/a"),
            work.join("to-there-."),
            work.join("around"),
        ] {
            assert_eq!(
                rules.closes(&closed),
                Some(ClosedPath::Hidden),
                "{closed:?}"
            );
        }
        assert_eq!(rules.closes(&work.join("round/a")), None);
        let shown = rules.closes(&hidden.join("shown/a"));
        assert_ne!(shown, Some(ClosedPath::Hidden));
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_hidden_file_that_is_missing_is_only_closed_to_writing() {
        let rules = FileRules {
            hidden: vec![PathBuf::from("/no-such/.netrc")],
            ..rules()
        };
        let closed = rules.closes(Path::new("/no-such/.netrc"));
        assert_eq!(closed, Some(ClosedPath::Outside));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_path_in_the_shared_temporary_folder_means_the_commands_own() {
        let mut rules = FileRules {
            temp: PathBuf::from("/no-such/temp"),
            ..rules()
        };
        assert_eq!(rules.closes(Path::new("/tmp/a")), None);
        rules.protected = vec![PathBuf::from("/no-such/temp/a")];
        let closed = Some(ClosedPath::Outside);
        assert_eq!(rules.closes(Path::new("/tmp/a")), closed);
        rules.workspace = PathBuf::from("/tmp/no-such-shop");
        rules.workspace_access = WorkspaceAccess::ReadOnly;
        let closed = Some(ClosedPath::ReadOnly);
        assert_eq!(rules.closes(Path::new("/tmp/no-such-shop/a")), closed);
    }

    #[test]
    fn a_path_longer_than_any_file_has_is_not_judged() {
        let long = |bytes: usize| format!("/{}", "a".repeat(bytes - 1));
        let closed = Some(ClosedPath::Outside);
        assert_eq!(rules().closes(Path::new(&long(4096))), closed);
        assert_eq!(rules().closes(Path::new(&long(4097))), None);
    }

    #[test]
    fn a_read_only_workspace_is_not_writable_and_keeps_extras_inside_it_read_only() {
        let policy = PolicyPaths {
            writable: vec![PathBuf::from("/work/shop/build"), PathBuf::from("/data")],
            frozen: vec![PathBuf::from("vendor/lock.json")],
            ..PolicyPaths::default()
        };

        let rules =
            FileRules::for_session(&session_paths(), &policy, WorkspaceAccess::ReadOnly).unwrap();

        assert_eq!(rules.workspace_access, WorkspaceAccess::ReadOnly);
        let writable: Vec<&Path> = rules.all_writable().collect();
        assert_eq!(
            writable,
            [
                Path::new("/no-such-home/someone/.halter/temp/s1"),
                Path::new("/no-such-home/someone/.halter/cache/shop"),
                Path::new("/data"),
            ]
        );
        assert!(rules.protected.is_empty(), "{:?}", rules.protected);
        let cache_inside = SessionPaths {
            cache: PathBuf::from("/work/shop/.halter-cache"),
            ..session_paths()
        };
        let with_cache_inside =
            FileRules::for_session(&cache_inside, &policy, WorkspaceAccess::ReadOnly).unwrap();
        assert!(
            with_cache_inside
                .all_writable()
                .any(|path| path == Path::new("/work/shop/.halter-cache"))
        );
        let writable_rules =
            FileRules::for_session(&session_paths(), &policy, WorkspaceAccess::Writable).unwrap();
        assert!(
            writable_rules
                .all_writable()
                .any(|path| path == Path::new("/work/shop"))
        );
    }

    #[test]
    fn repositories_are_searched_for_in_the_folders_of_the_policy_that_a_command_can_write() {
        let searched = |writable: &[&str], access| {
            let policy = PolicyPaths {
                writable: writable.iter().map(PathBuf::from).collect(),
                ..PolicyPaths::default()
            };
            let rules = FileRules::for_session(&session_paths(), &policy, access).unwrap();
            rules.git_places().map(|places| places.also_searched)
        };
        let both = ["/work/shop/build", "/data"];
        let outside = Some(vec![PathBuf::from("/data")]);
        assert_eq!(searched(&both, WorkspaceAccess::Writable), outside);
        assert_eq!(searched(&both, WorkspaceAccess::ReadOnly), outside);
        assert_eq!(searched(&[], WorkspaceAccess::Writable), Some(Vec::new()));
        assert_eq!(searched(&[], WorkspaceAccess::ReadOnly), None);
    }

    #[test]
    fn the_folder_for_pages_is_writable_and_nothing_beside_it() {
        let home = Path::new("/no-such-home/someone/.halter");
        let paths = SessionPaths {
            pages: Some(home.join("pages/shop/files")),
            ..session_paths()
        };
        for access in [WorkspaceAccess::Writable, WorkspaceAccess::ReadOnly] {
            let rules = FileRules::for_session(&paths, &PolicyPaths::default(), access).unwrap();
            assert!(rules.is_open_for_writing(&home.join("pages/shop/files/a.md")));
            assert!(!rules.hides(&home.join("pages/shop/files/a.md")));
            assert!(rules.hides(&home.join("pages/shop/kept")));
            // Nobody works with Git in there.
            let searched = rules.git_places().map(|places| places.also_searched);
            assert_eq!(searched.unwrap_or_default(), Vec::<PathBuf>::new());
        }
        let inside = SessionPaths {
            profile: home.join("pages/shop/files/profile.toml"),
            ..paths
        };
        let refused =
            FileRules::for_session(&inside, &PolicyPaths::default(), WorkspaceAccess::Writable);
        let refused = refused.unwrap_err().to_string();
        assert!(refused.starts_with("the profile"), "{refused}");
    }

    #[test]
    fn rules_made_read_only_are_those_of_a_session_that_began_read_only() {
        let policy = PolicyPaths {
            writable: vec![PathBuf::from("/work/shop/build"), PathBuf::from("/data")],
            frozen: vec![PathBuf::from("vendor/lock.json")],
            ..PolicyPaths::default()
        };
        let cache_inside = SessionPaths {
            cache: PathBuf::from("/work/shop/.halter-cache"),
            ..session_paths()
        };
        for paths in [session_paths(), cache_inside] {
            let rules = |access| FileRules::for_session(&paths, &policy, access).unwrap();
            assert_eq!(
                rules(WorkspaceAccess::Writable).read_only(),
                rules(WorkspaceAccess::ReadOnly)
            );
        }
    }

    #[test]
    fn a_relative_sessions_folder_inside_the_workspace_is_refused() {
        let workspace = std::env::current_dir().unwrap();
        let paths = SessionPaths {
            workspace: workspace.clone(),
            sessions: PathBuf::from("sessions-inside"),
            ..session_paths()
        };
        let error =
            FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable)
                .unwrap_err();
        assert!(
            matches!(
                error,
                FileRulesError::InsideWritable {
                    what: "the sessions folder",
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn a_sessions_folder_outside_halter_s_home_is_hidden_whole() {
        let paths = SessionPaths {
            sessions: PathBuf::from("/no-such-data/sessions"),
            outputs: PathBuf::from("/no-such-data/sessions/s1/outputs"),
            skills: None,
            ..session_paths()
        };
        let rules =
            FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable)
                .unwrap();
        assert!(
            rules
                .hidden
                .contains(&PathBuf::from("/no-such-data/sessions"))
        );
    }

    #[test]
    fn a_writable_folder_through_a_link_a_command_can_change_is_refused() {
        let scratch =
            std::env::temp_dir().join(format!("halter-writable-link-{}", std::process::id()));
        std::fs::create_dir_all(scratch.join("private/out")).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        let link = scratch.join("build");
        std::os::unix::fs::symlink(scratch.join("private"), &link).unwrap();
        let rules_with = |writable: PathBuf| {
            let policy = PolicyPaths {
                writable: vec![PathBuf::from("/data"), writable],
                ..PolicyPaths::default()
            };
            FileRules::for_session(&session_paths(), &policy, WorkspaceAccess::Writable)
        };

        let through_a_link = rules_with(link.join("out"));
        let by_its_name = rules_with(scratch.join("private/out"));

        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            through_a_link,
            Err(FileRulesError::LinkInWritablePath {
                path: link.join("out"),
                link,
            })
        );
        assert!(by_its_name.is_ok(), "{by_its_name:?}");
    }

    #[test]
    fn a_protected_or_hidden_path_through_a_link_is_refused() {
        let scratch =
            std::env::temp_dir().join(format!("halter-rules-link-{}", std::process::id()));
        let elsewhere = scratch.join("elsewhere");
        let workspace = scratch.join("work");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        std::os::unix::fs::symlink(&elsewhere, workspace.join("vendor")).unwrap();
        let paths = SessionPaths {
            workspace: workspace.clone(),
            ..session_paths()
        };
        let frozen = PolicyPaths {
            frozen: vec![PathBuf::from("vendor/lock.json")],
            ..PolicyPaths::default()
        };
        let hidden = PolicyPaths {
            hidden: vec![workspace.canonicalize().unwrap().join("vendor/key")],
            ..PolicyPaths::default()
        };
        let results = [frozen, hidden]
            .map(|policy| FileRules::for_session(&paths, &policy, WorkspaceAccess::Writable));
        std::fs::remove_dir_all(&scratch).unwrap();
        for result in results {
            match result {
                Err(FileRulesError::LinkInProtectedPath { path }) => {
                    assert!(path.ends_with("work/vendor"), "{}", path.display());
                }
                other => panic!("{other:?} for {}", workspace.display()),
            }
        }
    }

    #[test]
    fn a_hidden_path_is_refused_for_any_link_on_its_way_that_commands_can_change() {
        use std::os::unix::fs::symlink;
        let scratch =
            std::env::temp_dir().join(format!("halter-rules-any-link-{}", std::process::id()));
        for folder in ["data/v1", "work/v1", "own"] {
            std::fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let scratch = scratch.canonicalize().unwrap();
        symlink("v1", scratch.join("data/current")).unwrap();
        symlink("v1", scratch.join("work/current")).unwrap();
        symlink(scratch.join("work"), scratch.join("own/project")).unwrap();
        symlink(scratch.join("work/v1"), scratch.join("own/first")).unwrap();
        let paths = SessionPaths {
            workspace: scratch.join("work"),
            ..session_paths()
        };
        let results = [
            "data/current/key",
            "own/project/current/key",
            "own/first/key",
        ]
        .map(|hidden| {
            let policy = PolicyPaths {
                writable: vec![scratch.join("data")],
                hidden: vec![scratch.join(hidden)],
                ..PolicyPaths::default()
            };
            FileRules::for_session(&paths, &policy, WorkspaceAccess::Writable)
        });
        std::fs::remove_dir_all(&scratch).unwrap();

        let refused = |path: &str| FileRulesError::LinkInProtectedPath {
            path: scratch.join(path),
        };
        let [data, project, first] = results;
        assert_eq!(data, Err(refused("data/current")));
        assert_eq!(project, Err(refused("work/current")));
        // No command can change a link in the user's own folder.
        assert!(first.unwrap().hidden.contains(&scratch.join("work/v1/key")));
    }

    #[test]
    fn a_policy_file_or_profile_that_leads_through_a_writable_place_is_refused() {
        use std::os::unix::fs::symlink;
        let scratch =
            std::env::temp_dir().join(format!("halter-rules-leads-{}", std::process::id()));
        for folder in ["home/.halter", "work/sub", "data", "dotfiles"] {
            std::fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let scratch = scratch.canonicalize().unwrap();
        std::fs::write(scratch.join("work/file.toml"), "").unwrap();
        std::fs::write(scratch.join("dotfiles/file.toml"), "").unwrap();
        symlink("../dotfiles/file.toml", scratch.join("work/link")).unwrap();
        let home = scratch.join("home/.halter");
        let paths = SessionPaths {
            workspace: scratch.join("work"),
            halter_home: home.clone(),
            profile: home.join("profile.toml"),
            ..session_paths()
        };
        let policy = PolicyPaths {
            writable: vec![scratch.join("data")],
            ..PolicyPaths::default()
        };
        let rules = |access| FileRules::for_session(&paths, &policy, access);
        let rules_when = |file: &Path, leads_to: &str, access| {
            symlink(scratch.join(leads_to), file).unwrap();
            let rules = rules(access);
            std::fs::remove_file(file).unwrap();
            rules
        };
        let policy_file = home.join("policy.toml");
        let changeable = WorkspaceAccess::Writable;

        let refused = [
            ("work/file.toml", changeable, "work/file.toml"),
            // Another session can write the workspace that is read-only in this one.
            (
                "work/file.toml",
                WorkspaceAccess::ReadOnly,
                "work/file.toml",
            ),
            // Nothing is there yet, and a command could make it.
            ("data/file.toml", changeable, "data/file.toml"),
            // The file is safe, and a command could swap the link on the way to it.
            ("work/link", changeable, "work/link"),
            // A command could put a link to a deeper folder in the place of `sub`.
            ("work/sub/../../dotfiles/file.toml", changeable, "work/sub"),
        ]
        .map(|(leads_to, access, place)| (place, rules_when(&policy_file, leads_to, access)));
        let profile = rules_when(&paths.profile, "work/link", changeable);
        let elsewhere = rules_when(&policy_file, "dotfiles/file.toml", changeable);
        std::fs::write(&policy_file, "").unwrap();
        let no_link = rules(changeable);

        std::fs::remove_dir_all(&scratch).unwrap();
        let error = |what, path: &Path, place: &str| {
            Err(FileRulesError::LeadsThroughWritable {
                what,
                path: path.to_owned(),
                place: scratch.join(place),
            })
        };
        for (place, rules) in refused {
            assert_eq!(rules, error("the policy file", &policy_file, place));
        }
        assert_eq!(profile, error("the profile", &paths.profile, "work/link"));
        // Commands may not read the policy where its link leads either.
        let place = scratch.join("dotfiles/file.toml");
        assert!(elsewhere.unwrap().hidden.contains(&place));
        assert!(!no_link.unwrap().hidden.contains(&policy_file));
    }

    #[test]
    fn a_built_in_hidden_path_is_hidden_where_its_links_lead_too() {
        let home = std::env::temp_dir().join(format!("halter-rules-home-{}", std::process::id()));
        std::fs::create_dir_all(home.join("dotfiles/ssh")).unwrap();
        let home = home.canonicalize().unwrap();
        std::os::unix::fs::symlink("dotfiles/ssh", home.join(".ssh")).unwrap();
        let paths = SessionPaths {
            home: home.clone(),
            ..session_paths()
        };
        let rules =
            FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable);
        std::fs::remove_dir_all(&home).unwrap();
        let hidden = rules.unwrap().hidden;
        assert!(hidden.contains(&home.join(".ssh")), "{hidden:?}");
        assert!(hidden.contains(&home.join("dotfiles/ssh")), "{hidden:?}");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn programs_in_a_hidden_folder_are_readable_only_from_a_real_folder() {
        let home = std::env::temp_dir().join(format!("halter-rules-rd-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".rd")).unwrap();
        std::fs::create_dir(home.join(".ssh")).unwrap();
        let home = home.canonicalize().unwrap();
        let paths = SessionPaths {
            home: home.clone(),
            ..session_paths()
        };
        let programs = home.join(".rd/bin");
        let are_readable = || {
            FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable)
                .unwrap()
                .readable
                .contains(&programs)
        };

        let missing = are_readable();
        std::os::unix::fs::symlink("../.ssh", &programs).unwrap();
        let linked = are_readable();
        std::fs::remove_file(&programs).unwrap();
        std::fs::create_dir(&programs).unwrap();
        let real = are_readable();

        std::fs::remove_dir_all(&home).unwrap();
        assert_eq!([missing, linked, real], [false, false, true]);
    }

    #[test]
    fn a_built_in_hidden_path_is_refused_for_a_link_that_commands_can_change() {
        let home = std::env::temp_dir().join(format!("halter-rules-dots-{}", std::process::id()));
        std::fs::create_dir_all(home.join("dotfiles/ssh")).unwrap();
        let home = home.canonicalize().unwrap();
        std::os::unix::fs::symlink("dotfiles/dot-ssh", home.join(".ssh")).unwrap();
        std::os::unix::fs::symlink("ssh", home.join("dotfiles/dot-ssh")).unwrap();
        let paths = SessionPaths {
            home: home.clone(),
            workspace: home.join("dotfiles"),
            ..session_paths()
        };
        let rules =
            FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable);
        std::fs::remove_dir_all(&home).unwrap();
        let link = home.join("dotfiles/dot-ssh");
        assert_eq!(
            rules,
            Err(FileRulesError::LinkInProtectedPath { path: link })
        );
    }

    #[test]
    fn a_hidden_path_below_a_file_is_fine_and_one_that_cannot_be_looked_at_is_refused() {
        let workspace =
            std::env::temp_dir().join(format!("halter-rules-look-{}", std::process::id()));
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::write(workspace.join("file"), "").unwrap();
        let workspace = workspace.canonicalize().unwrap();
        let paths = SessionPaths {
            workspace: workspace.clone(),
            ..session_paths()
        };
        // The system looks at no name this long, for root neither.
        let out_of_sight = workspace.join("n".repeat(300)).join("key");
        let [below_file, refused] =
            [workspace.join("file/key"), out_of_sight.clone()].map(|path| {
                let policy = PolicyPaths {
                    hidden: vec![path],
                    ..PolicyPaths::default()
                };
                FileRules::for_session(&paths, &policy, WorkspaceAccess::Writable)
            });
        std::fs::remove_dir_all(&workspace).unwrap();
        assert!(below_file.is_ok(), "{below_file:?}");
        assert_eq!(
            refused,
            Err(FileRulesError::HiddenPathInClosedFolder { path: out_of_sight })
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_link_above_a_hidden_path_is_found_when_a_folder_is_spelled_in_another_case() {
        let workspace =
            std::env::temp_dir().join(format!("halter-rules-case-{}", std::process::id()));
        std::fs::create_dir_all(workspace.join("v1")).unwrap();
        let workspace = workspace.canonicalize().unwrap();
        std::os::unix::fs::symlink("v1", workspace.join("current")).unwrap();
        let paths = SessionPaths {
            workspace: workspace.clone(),
            ..session_paths()
        };
        let other_case =
            workspace.with_file_name(format!("HALTER-rules-case-{}", std::process::id()));
        let policy = PolicyPaths {
            hidden: vec![other_case.join("current/key")],
            ..PolicyPaths::default()
        };
        let rules = FileRules::for_session(&paths, &policy, WorkspaceAccess::Writable);
        std::fs::remove_dir_all(&workspace).unwrap();
        assert_eq!(
            rules,
            Err(FileRulesError::LinkInProtectedPath {
                path: other_case.join("current")
            })
        );
    }

    #[test]
    fn a_session_hides_halter_s_home_and_reads_its_outputs() {
        let rules = FileRules::for_session(
            &session_paths(),
            &PolicyPaths::default(),
            WorkspaceAccess::Writable,
        )
        .unwrap();
        assert!(
            rules
                .hidden
                .contains(&PathBuf::from("/no-such-home/someone/.halter"))
        );
        assert!(
            rules
                .hidden
                .contains(&PathBuf::from("/no-such-home/someone/.ssh"))
        );
        assert_eq!(
            rules.readable,
            [PathBuf::from(
                "/no-such-home/someone/.halter/sessions/s1/outputs"
            )]
        );
        assert_eq!(
            rules.writable,
            [PathBuf::from("/no-such-home/someone/.halter/cache/shop")]
        );
    }

    #[test]
    fn the_policy_gives_its_folders_and_its_frozen_paths() {
        use crate::policy::SourcedRule;
        let rule = |rule| SourcedRule {
            rule,
            from: PathBuf::from("/no-such-home/someone/.halter/policy.toml"),
        };
        let policy = Policy {
            writable: vec![PathBuf::from("/data")],
            hidden: vec![PathBuf::from("/no-such-home/someone/.secret")],
            rules: vec![
                rule(PolicyRule::Frozen(PathBuf::from("Makefile"))),
                rule(PolicyRule::Refuse(vec![
                    "npm".to_owned(),
                    "publish".to_owned(),
                ])),
            ],
            ..Policy::default()
        };
        let paths = PolicyPaths::from_policy(&policy);
        assert_eq!(paths.writable, [PathBuf::from("/data")]);
        assert_eq!(
            paths.hidden,
            [PathBuf::from("/no-such-home/someone/.secret")]
        );
        assert_eq!(paths.frozen, [PathBuf::from("Makefile")]);
    }

    #[test]
    fn a_job_may_write_no_part_of_git_s_folder() {
        let rules = FileRules {
            protected: protected_paths(Path::new("/work"), &["pins.txt".into()]),
            workspace: "/work".into(),
            ..rules()
        };
        let mut protected = rules.for_job().protected;
        protected.sort();
        let expected = [
            "/work/.git",
            "/work/.halter",
            "/work/HEAD",
            "/work/pins.txt",
        ];
        assert_eq!(protected, expected.map(PathBuf::from));

        let read_only = FileRules {
            workspace_access: WorkspaceAccess::ReadOnly,
            protected: Vec::new(),
            ..rules
        };
        assert_eq!(read_only.for_job(), read_only);
    }

    #[test]
    fn only_repositories_that_commands_may_write_are_still_to_be_closed_to_a_job() {
        let repositories = [
            "/work/lib/.git",
            "/work/.git/modules/lib",
            "/extra/lib/.git",
        ];
        let repositories = repositories.map(PathBuf::from);
        let writable = FileRules {
            workspace: "/work".into(),
            protected: vec!["/work/.git".into()],
            ..rules()
        };
        let read_only = FileRules {
            workspace_access: WorkspaceAccess::ReadOnly,
            protected: Vec::new(),
            ..writable.clone()
        };
        let open = writable.still_open(&repositories);
        assert_eq!(
            open,
            [&repositories[0], &repositories[2]].map(PathBuf::clone)
        );
        assert_eq!(read_only.still_open(&repositories), repositories[2..]);
    }

    #[test]
    fn a_job_may_make_a_head_beside_a_repository() {
        let workspace =
            std::env::temp_dir().join(format!("halter-rules-job-head-{}", std::process::id()));
        for folder in ["objects", "refs"] {
            fs::create_dir_all(workspace.join(".git").join(folder)).unwrap();
        }
        fs::write(workspace.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let rules = FileRules {
            protected: Vec::new(),
            workspace: workspace.clone(),
            ..rules()
        };
        let protected = rules.for_job().protected;
        fs::remove_dir_all(&workspace).unwrap();
        assert_eq!(protected, [workspace.join(".git")]);
    }

    #[test]
    fn frozen_paths_are_protected_with_the_built_in_ones() {
        let policy = PolicyPaths {
            frozen: vec![
                PathBuf::from("Makefile"),
                PathBuf::from("/work/shop/ci.yml"),
            ],
            ..PolicyPaths::default()
        };
        let rules =
            FileRules::for_session(&session_paths(), &policy, WorkspaceAccess::Writable).unwrap();
        for path in [".git/hooks", ".git/config", ".halter", "Makefile", "ci.yml"] {
            assert!(
                rules
                    .protected
                    .contains(&Path::new("/work/shop").join(path)),
                "{path}"
            );
        }
    }

    #[test]
    fn a_git_file_is_protected_whole_unless_a_sandbox_put_it_there() {
        let workspace =
            std::env::temp_dir().join(format!("halter-file-rules-{}", std::process::id()));
        fs::create_dir_all(&workspace).unwrap();
        let git = workspace.join(".git");
        fs::write(&git, "gitdir: ../elsewhere\n").unwrap();
        let of_a_worktree = protected_paths(&workspace, &[]);
        fs::write(&git, "").unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o444)).unwrap();
        let of_a_stand_in = protected_paths(&workspace, &[]);
        fs::remove_dir_all(&workspace).unwrap();

        assert_eq!(of_a_worktree, [git.clone(), workspace.join(".halter")]);
        assert!(!of_a_stand_in.contains(&git));
        assert!(of_a_stand_in.contains(&git.join("hooks")));
    }

    #[test]
    fn what_a_command_may_write_or_lead_elsewhere_is_in_its_reach() {
        let home = std::env::temp_dir().join(format!("halter-rules-reach-{}", std::process::id()));
        for folder in ["shop", "cache", "bin"] {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
        // A Mac's temporary folder is reached through a link.
        let home = home.canonicalize().unwrap();
        std::os::unix::fs::symlink(home.join("bin"), home.join("shop/link")).unwrap();
        std::os::unix::fs::symlink(home.join("cache"), home.join("to-cache")).unwrap();
        std::os::unix::fs::symlink(home.join("bin"), home.join("to-bin")).unwrap();
        std::os::unix::fs::symlink(home.join("circle"), home.join("circle")).unwrap();
        let rules = FileRules {
            workspace: home.join("shop"),
            // Another session may write it all the same.
            workspace_access: WorkspaceAccess::ReadOnly,
            writable: vec![home.join("cache")],
            ..rules()
        };
        let is_out = |path: &str| rules.is_out_of_commands_reach(&home.join(path));
        let in_reach = [
            "shop/bin",
            "shop/link",
            "cache/x",
            "to-cache/x",
            "bin/../shop",
            // A command could put a link in the place of `x`.
            "cache/x/../../bin",
            "circle",
        ];
        let found = in_reach.map(is_out);
        let out = ["bin", "to-bin", "missing"].map(is_out);
        let through_their_link = rules.is_written_by_commands(&home.join("shop/link"));
        fs::remove_dir_all(&home).unwrap();
        assert!(through_their_link);
        assert_eq!(found, [false; 7], "{in_reach:?}");
        assert_eq!(out, [true; 3]);
        assert!(!rules.is_out_of_commands_reach(Path::new("bin")));
    }

    #[test]
    fn halter_s_home_inside_a_writable_folder_is_refused() {
        let mut paths = session_paths();
        paths.workspace = PathBuf::from("/no-such-home/someone");
        let error =
            FileRules::for_session(&paths, &PolicyPaths::default(), WorkspaceAccess::Writable)
                .unwrap_err();
        assert!(matches!(
            error,
            FileRulesError::InsideWritable {
                what: "Halter's home folder",
                ..
            }
        ));
    }

    #[test]
    fn a_profile_inside_an_extra_writable_folder_is_refused() {
        let mut paths = session_paths();
        paths.profile = PathBuf::from("/data/profile.toml");
        let policy = PolicyPaths {
            writable: vec![PathBuf::from("/data")],
            ..PolicyPaths::default()
        };
        let error = FileRules::for_session(&paths, &policy, WorkspaceAccess::Writable).unwrap_err();
        assert!(matches!(
            error,
            FileRulesError::InsideWritable {
                what: "the profile",
                ..
            }
        ));
    }

    #[test]
    fn a_link_outside_to_a_file_in_a_writable_folder_is_refused() {
        let scratch =
            std::env::temp_dir().join(format!("halter-file-rules-link-{}", std::process::id()));
        let workspace = scratch.join("work");
        fs::create_dir_all(workspace.join("target")).unwrap();
        fs::write(workspace.join("target/halter"), "made-up binary").unwrap();
        let link = scratch.join("halter");
        std::os::unix::fs::symlink(workspace.join("target/halter"), &link).unwrap();
        let rules = FileRules {
            pages: None,
            workspace: workspace.canonicalize().unwrap(),
            workspace_access: WorkspaceAccess::Writable,
            temp: scratch.join("temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        };

        let checked = rules.outside_writable("the halter binary", &link);

        fs::remove_dir_all(&scratch).unwrap();
        assert!(
            matches!(
                checked,
                Err(FileRulesError::InsideWritable {
                    what: "the halter binary",
                    ..
                })
            ),
            "{checked:?}"
        );
    }

    #[test]
    fn a_link_through_a_writable_folder_gives_the_path_it_ends_at() {
        let scratch =
            std::env::temp_dir().join(format!("halter-file-rules-chain-{}", std::process::id()));
        let workspace = scratch.join("work");
        let release = scratch.join("release");
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join("halter"), "made-up binary").unwrap();
        std::os::unix::fs::symlink(&release, workspace.join("current")).unwrap();
        let link = scratch.join("halter");
        std::os::unix::fs::symlink(workspace.join("current/halter"), &link).unwrap();
        let rules = FileRules {
            pages: None,
            workspace: workspace.canonicalize().unwrap(),
            workspace_access: WorkspaceAccess::Writable,
            temp: scratch.join("temp"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        };

        let checked = rules.outside_writable("the halter binary", &link);
        let expected = release.join("halter").canonicalize().unwrap();

        fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(checked.unwrap(), expected);
    }

    #[test]
    fn the_folders_between_run_from_the_outermost_in() {
        let between = rules().folders_between(Path::new("/work/shop/.git/hooks"));
        assert_eq!(between, [PathBuf::from("/work/shop/.git")]);
        let between = rules().folders_between(Path::new("/work/shop/a/b/c"));
        assert_eq!(
            between,
            [
                PathBuf::from("/work/shop/a"),
                PathBuf::from("/work/shop/a/b")
            ]
        );
    }

    #[test]
    fn a_path_directly_in_the_workspace_has_no_folders_between() {
        assert_eq!(
            rules().folders_between(Path::new("/work/shop/.halter")),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn a_path_outside_the_workspace_has_no_folders_between() {
        assert_eq!(
            rules().folders_between(Path::new("/elsewhere/x/y")),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn a_path_is_hidden_when_the_deepest_rule_around_it_hides_it() {
        let paths = session_paths();
        let workspace = paths.workspace.clone();
        let policy = PolicyPaths {
            hidden: vec![
                workspace.parent().unwrap().to_owned(),
                workspace.join("skills/pdf/.env"),
            ],
            ..PolicyPaths::default()
        };
        for access in [WorkspaceAccess::Writable, WorkspaceAccess::ReadOnly] {
            let rules = FileRules::for_session(&paths, &policy, access).unwrap();

            assert!(!rules.hides(&workspace.join("skills/pdf/SKILL.md")));
            assert!(rules.hides(&workspace.join("skills/pdf/.env")));
            assert!(rules.hides(&workspace.with_file_name("beside")));
            assert!(rules.hides(&paths.halter_home.join("policy.toml")));
            assert!(!rules.hides(&paths.outputs.join("1.txt")));
            assert!(!rules.hides(&paths.temp.join("notes.txt")));
            assert!(!rules.hides(Path::new("/no-such-place/file")));

            let policy = PolicyPaths {
                hidden: vec![workspace.clone()],
                ..PolicyPaths::default()
            };
            let rules = FileRules::for_session(&paths, &policy, access).unwrap();
            assert!(
                rules.hides(&workspace.join("notes.txt")),
                "a folder that is open and hidden is hidden"
            );
        }
    }

    #[test]
    fn a_place_that_several_paths_lead_through_is_looked_at_once() {
        let scratch =
            std::env::temp_dir().join(format!("halter-rules-seen-once-{}", std::process::id()));
        fs::create_dir_all(&scratch).unwrap();
        let scratch = scratch.canonicalize().unwrap();
        for folder in ["first", "second"] {
            fs::create_dir_all(scratch.join(folder)).unwrap();
        }
        let way = scratch.join("way");
        std::os::unix::fs::symlink("first", &way).unwrap();
        let rules = rules();
        // The link leads elsewhere by the time of the second path.
        let paths = ["a", "b"].into_iter().map(|name| {
            if name == "b" {
                fs::remove_file(&way).unwrap();
                std::os::unix::fs::symlink("second", &way).unwrap();
            }
            way.join(name)
        });

        let ways = rules.ways_outside_hidden(paths);
        assert_eq!(
            ways.ends,
            ["first/a", "first/b"].map(|end| scratch.join(end))
        );
        // A look of its own sees what is there now.
        assert_eq!(rules.real_outside_hidden(&way), scratch.join("second"));
        fs::remove_dir_all(scratch).unwrap();
    }
}
