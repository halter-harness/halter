//! Starts git on the store and the files of one workspace.

use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::checkpoint_store::StoreError;
use crate::checkpoint_store::letter_case::ignores_letter_case;
use crate::checkpoint_store::store_git::{StoreGit, why_it_failed};
use crate::checkpoint_store::user_repository::{exclude_file, repository_top};
use crate::sha256::hex;

/// The git of a store, ready to run on one workspace.
#[derive(Debug)]
pub struct WorkspaceGit {
    git: StoreGit,
    workspace: PathBuf,
    /// The folder whose ignore files count, with those below it: the top of the repository the
    /// workspace lies in, or the workspace itself.
    rules_top: PathBuf,
    exclude_file: Option<PathBuf>,
    ignore_case: bool,
}

impl WorkspaceGit {
    /// The `git` of a prepared store, for the files in `workspace`, an absolute path with no
    /// links in it.
    ///
    /// When the workspace is a folder inside a repository, the ignore files above it count, as
    /// they do for the user. When they ignore the workspace itself they are set aside, since
    /// every file would be left out.
    ///
    /// The workspace is looked at now, so make a new value for each snapshot.
    pub fn new(git: StoreGit, workspace: PathBuf) -> Result<WorkspaceGit, StoreError> {
        let mut rules_top = repository_top(&workspace).unwrap_or(&workspace);
        if rules_top != workspace && is_ignored_from(&git, rules_top, &workspace)? {
            rules_top = &workspace;
        }
        Ok(WorkspaceGit {
            git,
            exclude_file: exclude_file(rules_top),
            ignore_case: ignores_letter_case(&workspace),
            rules_top: rules_top.to_owned(),
            workspace,
        })
    }

    /// The store's own git.
    pub(crate) fn store_git(&self) -> &StoreGit {
        &self.git
    }

    /// The workspace.
    pub(crate) fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// Tells the ignore rules that hold in the workspace and lie outside it, or in its `.git`, from
    /// any others. It changes with one of their files, also when it says the same as before.
    pub(crate) fn outside_rules(&self) -> String {
        let above = self.workspace.ancestors().skip(1);
        let above = above.take_while(|folder| folder.starts_with(&self.rules_top));
        let files = above.map(|folder| folder.join(".gitignore"));
        let mut rules = Sha256::new();
        // With another repository around the workspace, or one less, other files hold rules.
        rules.update(format!("{:?}\n", repository_top(&self.workspace)));
        for file in files.chain(self.exclude_file.clone()) {
            let look = |found: io::Result<Metadata>| {
                let look = found.ok()?;
                let changed = [
                    look.mtime(),
                    look.mtime_nsec(),
                    look.ctime(),
                    look.ctime_nsec(),
                ];
                Some((look.dev(), look.ino(), look.len(), changed))
            };
            // The rules can lie behind a link, and then either can change alone.
            let looks = [look(file.symlink_metadata()), look(file.metadata())];
            rules.update(file.as_os_str().as_bytes());
            rules.update(format!(" {looks:?}\n"));
            // The times are only as fine as the disk keeps them.
            if file.is_file() {
                let held = fs::read(&file).unwrap_or_default();
                rules.update(format!("{}\n", held.len()));
                rules.update(held);
            }
        }
        hex(&rules.finalize())
    }

    /// Whether ignore files above the workspace count.
    pub(crate) fn has_rules_above(&self) -> bool {
        self.rules_top != self.workspace
    }

    /// Whether two names that differ only in letter case are one file here.
    pub(crate) fn ignores_letter_case(&self) -> bool {
        self.ignore_case
    }

    /// How a listing by the rules above the workspace names the workspace itself: with a `/` at
    /// its end, or nothing when there are none.
    pub(crate) fn folders_above(&self) -> Vec<u8> {
        match self.workspace.strip_prefix(&self.rules_top) {
            Ok(inside) if self.has_rules_above() => [inside.as_os_str().as_bytes(), b"/"].concat(),
            _ => Vec::new(),
        }
    }

    /// A git command that works on the store and the workspace, run from the workspace. It is
    /// shut off as [`StoreGit::command`] says. It knows no ignore file above the workspace.
    ///
    /// Never use it for `status`, `diff`, `diff-files` or `add`: for a repository inside the
    /// workspace those start a second git, which reads that repository's own settings and runs
    /// the programs they name.
    pub fn command(&self) -> io::Result<Command> {
        self.command_from(&self.workspace)
    }

    /// A git command that lists the workspace's files by every ignore rule that counts, run
    /// from the workspace. It takes no file for one the store already holds.
    pub(crate) fn listing_command(&self) -> io::Result<Command> {
        let mut command = self.command_from(&self.rules_top)?;
        // Git takes a missing index for an empty one, and no listing makes the file.
        command.env("GIT_INDEX_FILE", self.git.store().join("no-index"));
        Ok(command)
    }

    fn command_from(&self, work_tree: &Path) -> io::Result<Command> {
        let ignore_case = if self.ignore_case { "true" } else { "false" };
        let exclude_file = match &self.exclude_file {
            Some(file) => file.as_os_str(),
            None => OsStr::new("/dev/null"),
        };
        let mut command = self.git.command_with_settings(&[
            ("core.ignoreCase", OsStr::new(ignore_case)),
            ("core.excludesFile", exclude_file),
        ])?;
        command
            .env("GIT_WORK_TREE", work_tree)
            .current_dir(&self.workspace);
        Ok(command)
    }
}

/// Whether the ignore files from `top` down to `workspace`, which lies below it, ignore the
/// workspace as a whole.
fn is_ignored_from(git: &StoreGit, top: &Path, workspace: &Path) -> Result<bool, StoreError> {
    let failed = |reason: String| StoreError::Failed {
        problem: format!("reading the ignore files above the workspace failed: {reason}"),
    };
    let exclude_file = exclude_file(top).unwrap_or("/dev/null".into());
    let ended = git
        .command_with_settings(&[("core.excludesFile", exclude_file.as_os_str())])
        .and_then(|mut command| {
            command
                .args(["check-ignore", "--quiet", "--no-index", "--"])
                // Named from the top: git judges the folder it runs in by other rules. The
                // dot keeps a name that starts with a colon from being read as a pattern.
                .arg(Path::new(".").join(workspace.strip_prefix(top).unwrap_or(workspace)))
                .env("GIT_WORK_TREE", top)
                .current_dir(top)
                .output()
        })
        .map_err(|error| failed(error.to_string()))?;
    match ended.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(failed(why_it_failed(&ended))),
    }
}
