//! What a sandboxed command may read and write, worked out once when a session starts.

use std::path::{Path, PathBuf};

use crate::policy::{Policy, PolicyRule};
use crate::sandbox::hidden_paths::built_in_hidden;

/// The paths inside a workspace that are always protected. A Git hook or a Git setting written
/// by a command would run outside the sandbox the next time the user runs Git, and `.halter`
/// holds the project's own rules.
const ALWAYS_PROTECTED: [&str; 3] = [".git/hooks", ".git/config", ".halter"];

/// The folders and files a session's rules are worked out from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPaths {
    /// Where the work happens.
    pub workspace: PathBuf,
    /// The session's temporary folder.
    pub temp: PathBuf,
    /// The folder Halter keeps for the project's package caches.
    pub cache: PathBuf,
    /// The user's home folder.
    pub home: PathBuf,
    /// Halter's home folder, which holds the policy, the profile and the sessions.
    pub halter_home: PathBuf,
    /// The session's own folder, which holds its record.
    pub session_folder: PathBuf,
    /// The session's saved outputs, which a command reads back.
    pub outputs: PathBuf,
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
}

/// The paths a session's sandbox treats differently from the rest of the machine, which a
/// command may read and not write.
///
/// Every path is absolute. The rules hold for every command of a session and for every edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRules {
    /// Where the work happens. Writable, apart from the protected paths in it.
    pub workspace: PathBuf,
    /// The session's temporary folder. Writable. On Linux it is also what commands see at
    /// `/tmp`.
    pub temp: PathBuf,
    /// Other writable folders, such as the project's cache folder and the policy's extras.
    pub writable: Vec<PathBuf>,
    /// Folders a command may read inside a hidden folder, such as the session's saved
    /// outputs inside Halter's home.
    pub readable: Vec<PathBuf>,
    /// Paths inside the workspace that stay read-only, such as `.git/hooks`. One that does not
    /// exist cannot be made.
    pub protected: Vec<PathBuf>,
    /// Paths a command can neither read nor write. A folder shows as empty and a file as an
    /// empty file. One that does not exist when the session starts is left alone.
    pub hidden: Vec<PathBuf>,
}

impl FileRules {
    /// The rules for a session: the built-in ones for `paths`, widened and tightened by the
    /// user's `policy`.
    ///
    /// Fails when Halter's home folder, the session's folder or the profile lies inside a
    /// writable folder, since a command could then write a record line or a policy.
    pub fn for_session(
        paths: &SessionPaths,
        policy: &PolicyPaths,
    ) -> Result<FileRules, FileRulesError> {
        let mut writable = vec![paths.cache.clone()];
        writable.extend(policy.writable.iter().cloned());
        let mut hidden = built_in_hidden(&paths.home);
        hidden.push(paths.halter_home.clone());
        // A sessions folder given on the command line can lie outside Halter's home.
        if !paths.session_folder.starts_with(&paths.halter_home) {
            hidden.push(paths.session_folder.clone());
        }
        hidden.extend(policy.hidden.iter().cloned());
        let rules = FileRules {
            workspace: paths.workspace.clone(),
            temp: paths.temp.clone(),
            writable,
            readable: vec![paths.outputs.clone()],
            protected: protected_paths(&paths.workspace, &policy.frozen),
            hidden,
        };
        rules.check_outside_writable("Halter's home folder", &paths.halter_home)?;
        rules.check_outside_writable("the session's folder", &paths.session_folder)?;
        rules.check_outside_writable("the profile", &paths.profile)?;
        Ok(rules)
    }

    /// Every writable folder: the workspace, the temporary folder and the others.
    pub fn all_writable(&self) -> impl Iterator<Item = &Path> {
        [self.workspace.as_path(), self.temp.as_path()]
            .into_iter()
            .chain(self.writable.iter().map(PathBuf::as_path))
    }

    fn check_outside_writable(
        &self,
        what: &'static str,
        path: &Path,
    ) -> Result<(), FileRulesError> {
        match self
            .all_writable()
            .find(|writable| path.starts_with(writable))
        {
            Some(writable) => Err(FileRulesError::InsideWritable {
                what,
                path: path.to_owned(),
                writable: writable.to_owned(),
            }),
            None => Ok(()),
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

/// The protected paths of a workspace: the built-in ones and the frozen ones.
///
/// When `.git` is a file, as in a worktree, it names the Git folder elsewhere, which lies
/// outside the writable folders; the file itself is protected so it cannot be pointed at
/// another folder.
fn protected_paths(workspace: &Path, frozen: &[PathBuf]) -> Vec<PathBuf> {
    let git = workspace.join(".git");
    let mut protected = if git.is_file() {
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

    fn rules() -> FileRules {
        FileRules {
            workspace: PathBuf::from("/work/shop"),
            temp: PathBuf::from("/tmp/session"),
            writable: Vec::new(),
            readable: Vec::new(),
            protected: Vec::new(),
            hidden: Vec::new(),
        }
    }

    fn session_paths() -> SessionPaths {
        SessionPaths {
            workspace: PathBuf::from("/work/shop"),
            temp: PathBuf::from("/home/someone/.halter/temp/s1"),
            cache: PathBuf::from("/home/someone/.halter/cache/shop"),
            home: PathBuf::from("/home/someone"),
            halter_home: PathBuf::from("/home/someone/.halter"),
            session_folder: PathBuf::from("/home/someone/.halter/sessions/s1"),
            outputs: PathBuf::from("/home/someone/.halter/sessions/s1/outputs"),
            profile: PathBuf::from("/home/someone/.halter/profile.toml"),
        }
    }

    #[test]
    fn a_session_hides_halter_s_home_and_reads_its_outputs() {
        let rules = FileRules::for_session(&session_paths(), &PolicyPaths::default()).unwrap();
        assert!(
            rules
                .hidden
                .contains(&PathBuf::from("/home/someone/.halter"))
        );
        assert!(rules.hidden.contains(&PathBuf::from("/home/someone/.ssh")));
        assert_eq!(
            rules.readable,
            [PathBuf::from("/home/someone/.halter/sessions/s1/outputs")]
        );
        assert_eq!(
            rules.writable,
            [PathBuf::from("/home/someone/.halter/cache/shop")]
        );
    }

    #[test]
    fn the_policy_gives_its_folders_and_its_frozen_paths() {
        use crate::policy::SourcedRule;
        let rule = |rule| SourcedRule {
            rule,
            from: PathBuf::from("/home/someone/.halter/policy.toml"),
        };
        let policy = Policy {
            writable: vec![PathBuf::from("/data")],
            hidden: vec![PathBuf::from("/home/someone/.secret")],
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
        assert_eq!(paths.hidden, [PathBuf::from("/home/someone/.secret")]);
        assert_eq!(paths.frozen, [PathBuf::from("Makefile")]);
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
        let rules = FileRules::for_session(&session_paths(), &policy).unwrap();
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
    fn halter_s_home_inside_a_writable_folder_is_refused() {
        let mut paths = session_paths();
        paths.workspace = PathBuf::from("/home/someone");
        let error = FileRules::for_session(&paths, &PolicyPaths::default()).unwrap_err();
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
        let error = FileRules::for_session(&paths, &policy).unwrap_err();
        assert!(matches!(
            error,
            FileRulesError::InsideWritable {
                what: "the profile",
                ..
            }
        ));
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
}
