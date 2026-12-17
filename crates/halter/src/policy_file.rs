//! Reads the user's policy and the project's rules before a session starts or carries on.

use std::path::{Path, PathBuf};

use halter_core::policy::read_policy;

use crate::exit::Outcome;
use crate::halter_home::policy_path;

/// Reads the policy for `workspace`, so a policy file Halter cannot use stops the command before
/// the session writes anything.
pub(crate) fn check_policy(workspace: &Path) -> Result<(), Outcome> {
    // A workspace that cannot be resolved is refused by the session with its own message, so
    // the policy is read for the path as given.
    let workspace = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_owned());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    read_policy(policy_path().as_deref(), &workspace, home.as_deref())
        .map(drop)
        .map_err(|error| Outcome::CannotRun(error.to_string()))
}
