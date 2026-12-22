//! Starts git on the store and the files of one workspace.

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::Command;

use crate::checkpoint_store::letter_case::ignores_letter_case;
use crate::checkpoint_store::store_git::StoreGit;
use crate::checkpoint_store::user_repository::exclude_file;

/// The git of a store, ready to run on one workspace.
#[derive(Debug)]
pub struct WorkspaceGit {
    git: StoreGit,
    workspace: PathBuf,
    exclude_file: Option<PathBuf>,
    ignore_case: bool,
}

impl WorkspaceGit {
    /// The `git` of a prepared store, for the files in `workspace`, an absolute path.
    ///
    /// The workspace is looked at now for its own ignore file and for whether its disk ignores
    /// letter case, so make a new value for each snapshot.
    pub fn new(git: StoreGit, workspace: PathBuf) -> WorkspaceGit {
        WorkspaceGit {
            git,
            exclude_file: exclude_file(&workspace),
            ignore_case: ignores_letter_case(&workspace),
            workspace,
        }
    }

    /// A git command that works on the store and the workspace, run from the workspace. It is
    /// shut off as [`StoreGit::command`] says.
    pub fn command(&self) -> io::Result<Command> {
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
            .env("GIT_WORK_TREE", &self.workspace)
            .current_dir(&self.workspace);
        Ok(command)
    }
}
