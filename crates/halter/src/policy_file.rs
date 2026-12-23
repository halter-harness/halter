//! Reads the user's policy and the project's rules before a session starts or carries on.

use std::path::Path;

use halter_core::policy::{Policy, read_policy};

use crate::exit::Outcome;
use crate::halter_home::{home_folder, policy_path};

/// Reads the policy for `workspace`, so a policy file Halter cannot use stops the command before
/// the session writes anything.
pub(crate) fn check_policy(workspace: &Path) -> Result<Policy, Outcome> {
    // A workspace that cannot be resolved is refused by the session with its own message, so
    // the policy is read for the path as given.
    let workspace = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_owned());
    read_policy(
        policy_path().as_deref(),
        &workspace,
        home_folder().as_deref(),
    )
    .map_err(|error| Outcome::CannotRun(error.to_string()))
}

/// The policy file's path, as a page names it.
pub(crate) fn policy_file() -> String {
    policy_path().map_or_else(
        || "the policy file".to_owned(),
        |path| path.display().to_string(),
    )
}
