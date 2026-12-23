//! A sandbox with an empty workspace of its own, for looking at an MCP server outside any session.

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use halter_core::extension_install::ExtensionInstall;
use halter_core::pinned_files::PinError;
use halter_core::policy::{LocalServer, Policy};
use halter_core::sandbox::file_rules::WorkspaceAccess;
use halter_core::sandbox::session_sandbox::SessionSandbox;
use halter_core::sandbox::stand_in::StandInLock;
use uuid::Uuid;

use crate::exit::Outcome;
use crate::halter_home::{halter_home, profile_path, sessions_dir};
use crate::os_sandbox::{
    SandboxPlaces, cache_folder, private_folder, remove_session_temp, session_sandbox,
};
use crate::policy_file::check_policy;

/// The sandbox, with the user's policy as it was read for it. Dropping it removes its folders.
pub(crate) struct ReviewSandbox {
    pub(crate) policy: Arc<Policy>,
    pub(crate) sandbox: SessionSandbox,
    // Dropped for what it removes.
    _folders: Folders,
}

/// The folders that exist only for one review.
struct Folders {
    workspace: PathBuf,
    sessions: PathBuf,
    /// What names the temporary folder, as a session's id does.
    id: String,
}

impl ReviewSandbox {
    /// Makes the sandbox, and does not try yet whether it holds. Fails when the policy file or a
    /// sandbox can't be used.
    pub(crate) fn new() -> Result<ReviewSandbox, Outcome> {
        let id = format!("review-{}", Uuid::new_v4());
        let sessions = sessions_dir(None).map_err(Outcome::CannotRun)?;
        let profile = profile_path(None).map_err(Outcome::CannotRun)?;
        let workspace = std::env::temp_dir().join(format!("halter-{id}"));
        let folders = Folders {
            workspace,
            sessions,
            id,
        };
        let cannot = |error| {
            let folder = folders.workspace.display();
            Outcome::CannotRun(format!("cannot make the folder {folder}: {error}"))
        };
        private_folder(&folders.workspace).map_err(cannot)?;
        // A Mac's temporary folder is reached through a link.
        let workspace = folders.workspace.canonicalize().map_err(cannot)?;
        let policy = check_policy(&workspace)?;
        let places = SandboxPlaces {
            workspace: &workspace,
            sessions_dir: &folders.sessions,
            session_id: &folders.id,
            profile: &profile,
            workspace_access: WorkspaceAccess::Writable,
        };
        Ok(ReviewSandbox {
            sandbox: session_sandbox(&places, &policy, &[])?,
            policy: Arc::new(policy),
            _folders: folders,
        })
    }

    /// Reads the files of `server` as a session does before it starts the server.
    pub(crate) fn install(&self, server: &LocalServer) -> Result<ExtensionInstall, PinError> {
        let search_path: OsString = std::env::var_os("PATH").unwrap_or_default();
        let search_path = self.sandbox.server_search_path(&search_path);
        ExtensionInstall::read(&server.command, &server.read, &search_path)
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        remove_session_temp(&self.sessions, &self.id);
        // A drop can't report an error, and an empty folder left behind harms nothing.
        if let Ok(workspace) = self.workspace.canonicalize()
            && let Ok(halter_home) = halter_home()
        {
            let _ = fs::remove_dir_all(cache_folder(&halter_home, &workspace));
            let _ = StandInLock::new(&halter_home, &workspace).remove();
        }
        let _ = fs::remove_dir_all(&self.workspace);
    }
}
