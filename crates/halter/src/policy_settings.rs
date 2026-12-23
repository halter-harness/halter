//! The settings page's side of the user's policy file: reading it, and changing one setting in it.

use std::path::{Path, PathBuf};

use halter_core::clock::Clock;
use halter_core::policy::{
    ChangeError, ChangeOutcome, Policy, PolicyChange, PolicyError, change_policy, read_policy,
};

use crate::halter_home::{home_folder, policy_path};
use crate::own_runtime::wait_here;
use crate::ui::with_home_as_tilde;

/// The user's policy file, as a session in one workspace reads it.
#[derive(Debug, Clone)]
pub(crate) struct PolicySettings {
    /// The file.
    pub(crate) file: PathBuf,
    workspace: PathBuf,
    home: Option<PathBuf>,
}

impl PolicySettings {
    /// The policy file for sessions in `workspace`, whose links are followed already, or none
    /// when Halter has no home folder.
    pub(crate) fn new(workspace: &Path) -> Option<PolicySettings> {
        Some(PolicySettings {
            file: policy_path()?,
            workspace: workspace.to_owned(),
            home: home_folder(),
        })
    }

    /// The policy as a new session would read it now.
    pub(crate) fn read(&self) -> Result<Policy, PolicyError> {
        read_policy(Some(&self.file), &self.workspace, self.home.as_deref())
    }

    /// Makes `change`, which the user chose while the page showed the policy `shown`, and waits
    /// until the disk has it.
    pub(crate) fn change(
        &self,
        shown: &Policy,
        change: &PolicyChange,
        clock: &impl Clock,
    ) -> Result<ChangeOutcome, ChangeError> {
        let home = self.home.as_deref();
        let changing = change_policy(&self.file, &self.workspace, home, shown, change, clock);
        wait_here(changing).map_err(|problem| ChangeError::NotWritten {
            path: self.file.clone(),
            error: std::io::Error::other(problem),
        })?
    }

    /// The file that the policy file leads to, when it is a link, with the home folder written
    /// as `~`.
    pub(crate) fn leads_to(&self) -> Option<String> {
        let is_link = std::fs::symlink_metadata(&self.file).is_ok_and(|file| file.is_symlink());
        let target = is_link.then(|| std::fs::canonicalize(&self.file).ok())?;
        target.map(|path| with_home_as_tilde(&path, self.home.as_deref()))
    }
}
